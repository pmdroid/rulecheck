//! Static HCL body/attribute adapter. No Terraform evaluation.
use super::{Document, MAX_DEPTH, MAX_NODES, Node, Type, Value};
use hcl_edit::Span;
use hcl_edit::expr::{Expression, ObjectKey, UnaryOperator};
use hcl_edit::structure::{BlockLabel, Body, Structure};
use hcl_edit::template::{Element, Template};
use std::collections::HashMap;
/// What a body key holds, so an attribute and a block type of the same name
/// (or one block type with different label counts) is ambiguous.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Attribute,
    Blocks(usize),
}

struct Tree {
    nodes: Vec<Node>,
    lines: Vec<usize>,
    wide_columns: Vec<usize>,
    /// Key lookup per mapping node, so wide bodies stay linear.
    keys: HashMap<(usize, String), usize>,
}

type Res<T> = Result<T, (usize, String)>;

impl Tree {
    fn push(&mut self, value: Value, span: std::ops::Range<usize>, depth: usize) -> Res<usize> {
        let start = span.start;
        if self.nodes.len() >= MAX_NODES {
            return Err((
                start,
                format!("the HCL file has more than {MAX_NODES} nodes"),
            ));
        }
        if depth > MAX_DEPTH {
            return Err((
                start,
                format!("the HCL file nests deeper than {MAX_DEPTH} levels"),
            ));
        }
        let line = self.lines.partition_point(|&offset| offset <= start);
        let column = start
            - self.lines[line - 1]
            - (self.wide_columns.partition_point(|&offset| offset < start)
                - self
                    .wide_columns
                    .partition_point(|&offset| offset < self.lines[line - 1]))
            + 1;
        let last = self.nodes.len();
        self.nodes.push(Node {
            value,
            start,
            end: span.end,
            line,
            column,
            depth,
            last,
        });
        Ok(self.nodes.len() - 1)
    }

    fn insert(
        &mut self,
        map: usize,
        key: String,
        key_span: std::ops::Range<usize>,
        value: usize,
        depth: usize,
    ) -> Res<()> {
        if self.keys.insert((map, key.clone()), value).is_some() {
            return Err((key_span.start, format!("duplicate HCL key {key:?}")));
        }
        let key = self.push(Value::Scalar(key, Type::String), key_span, depth)?;
        let Value::Mapping(pairs) = &mut self.nodes[map].value else {
            unreachable!()
        };
        pairs.push((key, value));
        Ok(())
    }

    fn get(&self, map: usize, key: &str) -> Option<usize> {
        self.keys.get(&(map, key.to_string())).copied()
    }

    /// A body becomes a mapping. An attribute is a key. A block of type `t`
    /// with labels `a`, `b` is the item `t.a.b[i]`: one mapping level per
    /// label, then a sequence of bodies in source order, so a repeated block
    /// is another item rather than a duplicate key.
    fn body(&mut self, body: &Body, span: std::ops::Range<usize>, depth: usize) -> Res<usize> {
        let map = self.push(Value::Mapping(Vec::new()), span, depth)?;
        let mut slots: HashMap<String, Slot> = HashMap::new();
        for structure in body.iter() {
            match structure {
                Structure::Attribute(attr) => {
                    let key = attr.key.as_str().to_string();
                    let attr_span = attr.key.span().expect("parsed key span");
                    let at = attr_span.start;
                    if slots.insert(key.clone(), Slot::Attribute).is_some() {
                        return Err((at, format!("duplicate HCL key {key:?}")));
                    }
                    let value = self.expr(&attr.value, depth + 1)?;
                    self.insert(map, key, attr_span, value, depth + 1)?;
                }
                Structure::Block(block) => {
                    let kind = block.ident.as_str().to_string();
                    let kind_span = block.ident.span().expect("parsed block kind span");
                    let at = kind_span.start;
                    let block_span = block.span().expect("parsed block span");
                    let slot = Slot::Blocks(block.labels.len());
                    match slots.get(&kind) {
                        None => {
                            slots.insert(kind.clone(), slot);
                        }
                        Some(seen) if *seen == slot => {}
                        Some(Slot::Attribute) => {
                            return Err((
                                at,
                                format!("{kind:?} is both an attribute and a block type"),
                            ));
                        }
                        Some(_) => {
                            return Err((
                                at,
                                format!("{kind:?} blocks have different numbers of labels"),
                            ));
                        }
                    }
                    // Walk or create t, then one mapping per label, then the
                    // sequence of bodies.
                    let mut parent = map;
                    let mut key = kind;
                    let mut key_span = kind_span;
                    let mut level = depth + 1;
                    for label in &block.labels {
                        let next = match self.get(parent, &key) {
                            Some(next) => next,
                            None => {
                                let next =
                                    self.push(Value::Mapping(Vec::new()), key_span.clone(), level)?;
                                self.insert(parent, key.clone(), key_span, next, level)?;
                                next
                            }
                        };
                        let (text, label_span) = match label {
                            BlockLabel::Ident(id) => {
                                (id.as_str().to_string(), id.span().expect("parsed span"))
                            }
                            BlockLabel::String(s) => {
                                (s.value().to_string(), s.span().expect("parsed span"))
                            }
                        };
                        parent = next;
                        key = text;
                        key_span = label_span;
                        level += 1;
                    }
                    let items = match self.get(parent, &key) {
                        Some(items) => items,
                        None => {
                            let items =
                                self.push(Value::Sequence(Vec::new()), key_span.clone(), level)?;
                            self.insert(parent, key, key_span, items, level)?;
                            items
                        }
                    };
                    let item = self.body(&block.body, block_span, level + 1)?;
                    let Value::Sequence(list) = &mut self.nodes[items].value else {
                        unreachable!()
                    };
                    list.push(item);
                }
            }
        }
        Ok(map)
    }

    fn expr(&mut self, expr: &Expression, depth: usize) -> Res<usize> {
        let span = expr.span().expect("parsed expression span");
        let value = match expr {
            Expression::Null(_) => Value::Scalar("null".into(), Type::Null),
            Expression::Bool(b) => Value::Scalar(b.value().to_string(), Type::Boolean(*b.value())),
            Expression::Number(n) => Value::Scalar(n.value().to_string(), Type::Number),
            Expression::String(s) => Value::Scalar(s.value().to_string(), Type::HclString),
            Expression::StringTemplate(t) => match literal(t.iter()) {
                Some(text) => Value::Scalar(text, Type::HclString),
                None => Value::Opaque(template_kind(t.iter())),
            },
            Expression::HeredocTemplate(h) => {
                let mut template: Template = h.template.clone();
                if h.indent().is_some() {
                    // `<<-` strips the common leading whitespace.
                    let mut copy = (**h).clone();
                    copy.dedent();
                    template = copy.template;
                }
                match literal(template.iter()) {
                    Some(text) => Value::Scalar(text, Type::HclString),
                    None => Value::Opaque(template_kind(template.iter())),
                }
            }
            // `-1` is a unary operator on a number literal in HCL; keep it a
            // number, since numbers are never compared anyway.
            Expression::UnaryOp(op)
                if op.operator.value() == &UnaryOperator::Neg
                    && matches!(op.expr, Expression::Number(_)) =>
            {
                let Expression::Number(n) = &op.expr else {
                    unreachable!()
                };
                Value::Scalar(format!("-{}", n.value()), Type::Number)
            }
            Expression::Array(array) => {
                let seq = self.push(Value::Sequence(Vec::new()), span, depth)?;
                for item in array.iter() {
                    let item = self.expr(item, depth + 1)?;
                    let Value::Sequence(list) = &mut self.nodes[seq].value else {
                        unreachable!()
                    };
                    list.push(item);
                }
                return Ok(seq);
            }
            Expression::Object(object) => {
                // hcl-edit rejects identical parsed keys; insert also rejects
                // duplicates after decoding (e.g. owner and "owner").
                if object.iter().any(|(key, _)| literal_key(key).is_none()) {
                    Value::Opaque("object with a computed key")
                } else {
                    let map = self.push(Value::Mapping(Vec::new()), span, depth)?;
                    for (key, value) in object.iter() {
                        let name = literal_key(key).expect("keys checked above");
                        let key_span = key.span().expect("parsed object key span");
                        let value = self.expr(value.expr(), depth + 1)?;
                        self.insert(map, name, key_span, value, depth + 1)?;
                    }
                    return Ok(map);
                }
            }
            Expression::Parenthesis(_) => Value::Opaque("parenthesized expression"),
            Expression::Variable(_) => Value::Opaque("variable or keyword"),
            Expression::Conditional(_) => Value::Opaque("conditional"),
            Expression::FuncCall(_) => Value::Opaque("function call"),
            Expression::Traversal(_) => Value::Opaque("reference"),
            Expression::UnaryOp(_) | Expression::BinaryOp(_) => Value::Opaque("operation"),
            Expression::ForExpr(_) => Value::Opaque("for expression"),
        };
        self.push(value, span, depth)
    }
}

fn literal_key(key: &ObjectKey) -> Option<String> {
    match key {
        ObjectKey::Ident(name) => Some(name.as_str().into()),
        ObjectKey::Expression(Expression::String(text)) => Some(text.value().into()),
        ObjectKey::Expression(Expression::StringTemplate(template)) => literal(template.iter()),
        ObjectKey::Expression(_) => None,
    }
}

/// The text of a template made only of literal parts; `$${` and `%%{`
/// escapes are already decoded by the parser.
fn literal<'a>(mut elements: impl Iterator<Item = &'a Element>) -> Option<String> {
    let mut text = String::new();
    elements.try_for_each(|element| match element {
        Element::Literal(part) => {
            text.push_str(part.value());
            Some(())
        }
        _ => None,
    })?;
    Some(text)
}

fn template_kind<'a>(mut elements: impl Iterator<Item = &'a Element>) -> &'static str {
    if elements.any(|e| matches!(e, Element::Directive(_))) {
        "template directive"
    } else {
        "interpolated template"
    }
}

fn position(content: &str, offset: usize) -> (usize, usize) {
    let before = &content[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
    (line, column)
}

pub(super) fn parse(content: &str) -> super::Result<Vec<Document>> {
    let body = hcl_edit::parser::parse_body(content).map_err(|err| {
        let at = err.location();
        format!(
            "HCL parse error at {}:{}: {}",
            at.line(),
            at.column(),
            err.message()
        )
    })?;
    let mut tree = Tree {
        nodes: Vec::new(),
        keys: HashMap::new(),
        lines: std::iter::once(0)
            .chain(content.match_indices('\n').map(|(at, _)| at + 1))
            .collect(),
        wide_columns: content
            .bytes()
            .enumerate()
            .filter_map(|(at, byte)| ((byte & 0xc0) == 0x80).then_some(at))
            .collect(),
    };
    let root = tree
        .body(&body, 0..content.len(), 0)
        .map_err(|(at, message)| {
            let (line, column) = position(content, at);
            format!("{message} at {line}:{column}")
        })?;
    Ok(vec![Document {
        nodes: tree.nodes,
        root,
    }])
}
