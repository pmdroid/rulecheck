//! Static HCL body/attribute adapter. No Terraform evaluation.
use super::{Document, MAX_DEPTH, MAX_NODES, Node, Type, Value};
use hcl_edit::Span;
use hcl_edit::expr::{Expression, ObjectKey};
use hcl_edit::structure::{Block, Body, Structure};
use hcl_edit::template::Element;
use std::collections::HashMap;

mod eval;

/// What a body key holds, so an attribute and a block type of the same name
/// (or one block type with different label counts) is ambiguous.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Attribute,
    Blocks(usize),
}

struct Tree<'a> {
    terraform: bool,
    locals: HashMap<String, &'a Expression>,
    // None marks a local currently being evaluated.
    resolved: HashMap<String, Option<usize>>,
    bindings: Vec<(String, usize)>,
    work: std::cell::Cell<usize>,
    encoded: std::collections::HashSet<usize>,
    at: usize,
    nodes: Vec<Node>,
    lines: Vec<usize>,
    wide_columns: Vec<usize>,
    /// Key lookup per mapping node, so wide bodies stay linear.
    keys: HashMap<(usize, String), usize>,
}

type Res<T> = Result<T, (usize, String)>;

impl Tree<'_> {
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
        match &value {
            Value::Scalar(text, _) => self.charge(text.len())?,
            Value::Sequence(items) => self.charge(items.len() * 8)?,
            Value::Mapping(entries) => self.charge(entries.len() * 16)?,
            _ => {}
        }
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
    fn body(
        &mut self,
        body: &Body,
        span: std::ops::Range<usize>,
        depth: usize,
        declares_locals: bool,
    ) -> Res<usize> {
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
                    let value = if declares_locals {
                        self.local(&key, depth + 1)?.expect("declared local")
                    } else {
                        self.expr(&attr.value, depth + 1)?
                    };
                    self.insert(map, key, attr_span, value, depth + 1)?;
                }
                Structure::Block(block) => {
                    let dynamic = self.terraform
                        && block.ident.as_str() == "dynamic"
                        && block.labels.len() == 1;
                    let (kind, kind_span, labels) = if dynamic {
                        let label = &block.labels[0];
                        (
                            label.as_str().to_owned(),
                            label.span().expect("block label"),
                            &block.labels[1..],
                        )
                    } else {
                        (
                            block.ident.as_str().to_owned(),
                            block.ident.span().expect("block kind"),
                            block.labels.as_slice(),
                        )
                    };
                    let generated = if dynamic {
                        match self.dynamic(block, &kind, depth + 2)? {
                            Some(items) if items.is_empty() => continue,
                            items => items,
                        }
                    } else {
                        Some(vec![self.body(
                            &block.body,
                            block.span().expect("block span"),
                            depth + labels.len() + 2,
                            depth == 0 && kind == "locals" && labels.is_empty(),
                        )?])
                    };
                    let at = kind_span.start;
                    let slot = Slot::Blocks(labels.len());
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
                    for label in labels {
                        let next = match self.get(parent, &key) {
                            Some(next) => next,
                            None => {
                                let next =
                                    self.push(Value::Mapping(Vec::new()), key_span.clone(), level)?;
                                self.insert(parent, key.clone(), key_span, next, level)?;
                                next
                            }
                        };
                        parent = next;
                        key = label.as_str().to_owned();
                        key_span = label.span().expect("parsed label span");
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
                    if let Some(generated) = generated {
                        if let Value::Sequence(list) = &mut self.nodes[items].value {
                            list.extend(generated);
                        }
                    } else {
                        self.nodes[items].value = Value::Opaque("dynamic block");
                    }
                }
            }
        }
        Ok(map)
    }

    /// An unlabelled Terraform dynamic block contributes zero or more
    /// bodies to the same sequence as its statically authored siblings.
    fn dynamic(&mut self, block: &Block, kind: &str, depth: usize) -> Res<Option<Vec<usize>>> {
        let body = &block.body;
        let mut content = body.get_blocks("content");
        let (Some(source), Some(inner), None) = (
            body.get_attribute("for_each"),
            content.next(),
            content.next(),
        ) else {
            return Ok(None);
        };
        if body.get_attribute("labels").is_some() || !inner.labels.is_empty() {
            return Ok(None);
        }
        let iterator = match body.get_attribute("iterator").map(|a| &a.value) {
            None => kind,
            Some(Expression::Variable(v)) => v.as_str(),
            _ => return Ok(None),
        };
        let source = self.expr(&source.value, depth)?;
        let Some(entries) = self.entries(source, depth)? else {
            return Ok(None);
        };
        let span = inner.span().expect("parsed content span");
        let mut generated = Vec::new();
        for (key, value) in entries {
            let binding = self.push(Value::Mapping(vec![]), span.clone(), depth)?;
            self.insert(binding, "key".into(), span.clone(), key, depth + 1)?;
            self.insert(binding, "value".into(), span.clone(), value, depth + 1)?;
            self.charge(iterator.len())?;
            self.bindings.push((iterator.into(), binding));
            generated.push(self.body(&inner.body, span.clone(), depth, false)?);
            self.bindings.pop();
        }
        Ok(Some(generated))
    }

    fn expr(&mut self, expr: &Expression, depth: usize) -> Res<usize> {
        let span = expr
            .span()
            .ok_or_else(|| (self.at, "missing HCL expression location".into()))?;
        self.at = span.start;
        if depth > MAX_DEPTH {
            return Err((
                span.start,
                format!("the HCL file nests deeper than {MAX_DEPTH} levels"),
            ));
        }
        self.charge(1)?;
        let value = match expr {
            Expression::Null(_) => Value::Scalar("null".into(), Type::Null),
            Expression::Bool(b) => eval::boolean(*b.value()),
            Expression::Number(n) if n.value().as_i64().is_some() => {
                Value::Scalar(n.value().to_string(), Type::Number)
            }
            Expression::Number(_) => Value::Opaque("number outside the integer range"),
            Expression::String(s) => Value::Scalar(s.value().to_string(), Type::HclString),
            // A lone interpolation passes through its type. For a literal
            // string retain the authored outer template as the finding span.
            Expression::StringTemplate(t)
                if t.len() == 1
                    && let Some(Element::Interpolation(i)) = t.get(0) =>
            {
                let id = self.expr(&i.expr, depth + 1)?;
                match &self.nodes[id].value {
                    Value::Scalar(s, Type::HclString | Type::String) => {
                        Value::Scalar(s.clone(), Type::HclString)
                    }
                    _ => return Ok(id),
                }
            }
            Expression::StringTemplate(t) => self.template(t, depth + 1)?,
            Expression::HeredocTemplate(h) => {
                if h.indent().is_some() {
                    let mut copy = (**h).clone();
                    copy.dedent();
                    self.template(&copy.template, depth + 1)?
                } else {
                    self.template(&h.template, depth + 1)?
                }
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
                let map = self.push(Value::Mapping(Vec::new()), span, depth)?;
                for (key, value) in object.iter() {
                    let name = match key {
                        ObjectKey::Ident(name) => name.as_str().to_owned(),
                        ObjectKey::Expression(e) => {
                            let k = self.expr(e, depth + 1)?;
                            let Some(name) = self.string(k) else {
                                // A computed key could replace any other entry.
                                self.nodes[map].value = Value::Opaque("object with a computed key");
                                return Ok(map);
                            };
                            name.to_owned()
                        }
                    };
                    let key_span = key.span().expect("parsed object key span");
                    let value = self.expr(value.expr(), depth + 1)?;
                    self.insert(map, name, key_span, value, depth + 1)?;
                }
                return Ok(map);
            }
            Expression::Parenthesis(p) => return self.expr(p.inner(), depth + 1),
            Expression::Variable(name) => {
                if let Some(id) = self.binding(name.as_str()) {
                    return Ok(id);
                }
                Value::Opaque("variable or keyword")
            }
            Expression::Conditional(c) => {
                let test = self.expr(&c.cond_expr, depth + 1)?;
                match self.boolean(test) {
                    Some(true) => return self.expr(&c.true_expr, depth + 1),
                    Some(false) => return self.expr(&c.false_expr, depth + 1),
                    None => Value::Opaque("conditional"),
                }
            }
            Expression::FuncCall(call) => return self.call(call, depth),
            Expression::Traversal(t) => return self.traverse(t, depth),
            Expression::UnaryOp(op) => self.unary(op, depth + 1)?,
            Expression::BinaryOp(op) => self.binary(op, depth + 1)?,
            Expression::ForExpr(f) => self.comprehension(f, depth + 1)?,
        };
        self.push(value, span, depth)
    }
}

/// Inspect the parsed regex so escapes, classes and inline flags cannot
/// be mistaken for literal text. Only accept whole-string anchors.
pub(super) enum LiteralPattern {
    Exact(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
}

impl LiteralPattern {
    pub(super) fn parse(pattern: &str) -> Option<Self> {
        use regex_syntax::hir::{HirKind, Look};
        let hir = regex_syntax::Parser::new().parse(pattern).ok()?;
        let mut terms = match hir.kind() {
            HirKind::Concat(terms) => terms.as_slice(),
            _ => std::slice::from_ref(&hir),
        };
        let start = matches!(terms.first()?.kind(), HirKind::Look(Look::Start));
        let end = matches!(terms.last()?.kind(), HirKind::Look(Look::End));
        if start {
            terms = &terms[1..];
        }
        if end {
            terms = &terms[..terms.len() - 1];
        }
        let text = match terms {
            [] => String::new(),
            [term] if let HirKind::Literal(bytes) = term.kind() => {
                std::str::from_utf8(&bytes.0).ok()?.to_owned()
            }
            _ => return None,
        };
        Some(match (start, end) {
            (true, true) => Self::Exact(text),
            (true, false) => Self::Prefix(text),
            (false, true) => Self::Suffix(text),
            (false, false) => Self::Contains(text),
        })
    }
}

/// Each gap between fragments can be any string, including the empty
/// string. Keep empty ends so that only the first and last are anchored.
pub(super) struct PartialString {
    parts: Vec<String>,
}

impl PartialString {
    /// Fixed fragments can disprove equality, but a possible expansion
    /// is never enough to prove equality.
    pub(super) fn equals(&self, want: &str) -> Option<bool> {
        let [prefix, middle @ .., suffix] = self.parts.as_slice() else {
            unreachable!("partial strings have at least one interpolation")
        };
        let Some(mut rest) = want
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            return Some(false);
        };
        // The earliest occurrence leaves maximum space for later parts.
        for part in middle {
            let Some((_, tail)) = rest.split_once(part) else {
                return Some(false);
            };
            rest = tail;
        }
        None
    }

    pub(super) fn matches(&self, pattern: &LiteralPattern) -> Option<bool> {
        match pattern {
            LiteralPattern::Exact(literal) => self.equals(literal),
            LiteralPattern::Prefix(literal) => {
                let prefix = &self.parts[0];
                if prefix.starts_with(literal) {
                    Some(true)
                } else {
                    (!literal.starts_with(prefix)).then_some(false)
                }
            }
            LiteralPattern::Suffix(literal) => {
                let suffix = self.parts.last().unwrap();
                if suffix.ends_with(literal) {
                    Some(true)
                } else {
                    (!literal.ends_with(suffix)).then_some(false)
                }
            }
            LiteralPattern::Contains(literal) => self
                .parts
                .iter()
                .any(|s| s.contains(literal))
                .then_some(true),
        }
    }
}

fn position(content: &str, offset: usize) -> (usize, usize) {
    let before = &content[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
    (line, column)
}

pub(super) fn parse(path: &str, content: &str) -> super::Result<Vec<Document>> {
    let body = hcl_edit::parser::parse_body(content).map_err(|err| {
        let at = err.location();
        format!(
            "HCL parse error at {}:{}: {}",
            at.line(),
            at.column(),
            err.message()
        )
    })?;
    let mut locals = HashMap::new();
    for block in body.get_blocks("locals").filter(|b| b.labels.is_empty()) {
        for attr in block.body.attributes() {
            if locals
                .insert(attr.key.as_str().to_owned(), &attr.value)
                .is_some()
            {
                let (line, column) =
                    position(content, attr.key.span().expect("local key span").start);
                return Err(format!(
                    "duplicate HCL local {:?} at {line}:{column}",
                    attr.key.as_str()
                ));
            }
        }
    }
    let mut tree = Tree {
        terraform: path.ends_with(".tf"),
        locals,
        resolved: HashMap::new(),
        bindings: Vec::new(),
        work: std::cell::Cell::new(0),
        at: 0,
        encoded: std::collections::HashSet::new(),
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
        .body(&body, 0..content.len(), 0, false)
        .map_err(|(at, message)| {
            let (line, column) = position(content, at);
            format!("{message} at {line}:{column}")
        })?;
    Ok(vec![Document {
        nodes: tree.nodes,
        root,
    }])
}

#[cfg(test)]
mod tests;
