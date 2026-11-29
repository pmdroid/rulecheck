//! PAS-2764 design spike: read HCL files with hcl-edit and map them onto the
//! node shapes that src/structured.rs already uses (mapping, sequence, typed
//! scalar), plus one new node kind for an expression Rulecheck won't evaluate.
//!
//! `hcl-spike map FILE...` prints each node as `path kind line:column value`,
//! or the error that would make a check exit 2.
//! `hcl-spike limits` parses generated inputs and prints sizes and timings.
//!
//! Nothing here evaluates an expression, renders a template or reads any file
//! other than the ones named.
use hcl_edit::expr::{Expression, ObjectKey, UnaryOperator};
use hcl_edit::structure::{BlockLabel, Body, Structure};
use hcl_edit::template::{Element, Template};
use hcl_edit::Span;
use std::collections::HashMap;
use std::time::Instant;

const MAX_NODES: usize = 200_000;
const MAX_DEPTH: usize = 128;

#[derive(Debug)]
enum Value {
    /// Text and a JSON-like type, as for strict JSON.
    Scalar(String, &'static str),
    Sequence(Vec<usize>),
    Mapping(Vec<(String, usize, usize)>),
    /// An expression that is not a literal; never compared.
    Unsupported(&'static str),
}

struct Node {
    value: Value,
    start: usize,
}

/// What a body key holds, so an attribute and a block type of the same name
/// (or one block type with different label counts) is ambiguous.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Attribute,
    Blocks(usize),
}

struct Tree {
    nodes: Vec<Node>,
    /// Key lookup per mapping node, so wide bodies stay linear.
    keys: HashMap<(usize, String), usize>,
}

type Res<T> = Result<T, (usize, String)>;

impl Tree {
    fn push(&mut self, value: Value, start: usize, depth: usize) -> Res<usize> {
        if self.nodes.len() >= MAX_NODES {
            return Err((start, format!("the HCL file has more than {MAX_NODES} nodes")));
        }
        if depth > MAX_DEPTH {
            return Err((start, format!("the HCL file nests deeper than {MAX_DEPTH} levels")));
        }
        self.nodes.push(Node { value, start });
        Ok(self.nodes.len() - 1)
    }

    fn insert(&mut self, map: usize, key: String, key_at: usize, value: usize) -> Res<()> {
        let Value::Mapping(pairs) = &mut self.nodes[map].value else {
            unreachable!()
        };
        if self.keys.insert((map, key.clone()), value).is_some() {
            return Err((key_at, format!("duplicate HCL key {key:?}")));
        }
        pairs.push((key, key_at, value));
        Ok(())
    }

    fn get(&self, map: usize, key: &str) -> Option<usize> {
        self.keys.get(&(map, key.to_string())).copied()
    }

    /// A body becomes a mapping. An attribute is a key. A block of type `t`
    /// with labels `a`, `b` is the item `t.a.b[i]`: one mapping level per
    /// label, then a sequence of bodies in source order, so a repeated block
    /// is another item rather than a duplicate key.
    fn body(&mut self, body: &Body, start: usize, depth: usize) -> Res<usize> {
        let map = self.push(Value::Mapping(Vec::new()), start, depth)?;
        let mut slots: HashMap<String, Slot> = HashMap::new();
        for structure in body.iter() {
            match structure {
                Structure::Attribute(attr) => {
                    let key = attr.key.as_str().to_string();
                    let at = attr.key.span().unwrap().start;
                    if slots.insert(key.clone(), Slot::Attribute).is_some() {
                        return Err((at, format!("duplicate HCL key {key:?}")));
                    }
                    let value = self.expr(&attr.value, depth + 1)?;
                    self.insert(map, key, at, value)?;
                }
                Structure::Block(block) => {
                    let kind = block.ident.as_str().to_string();
                    let at = block.ident.span().unwrap().start;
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
                    let mut key_at = at;
                    let mut level = depth + 1;
                    for label in &block.labels {
                        let next = match self.get(parent, &key) {
                            Some(next) => next,
                            None => {
                                let next = self.push(Value::Mapping(Vec::new()), key_at, level)?;
                                self.insert(parent, key.clone(), key_at, next)?;
                                next
                            }
                        };
                        let (text, label_at) = match label {
                            BlockLabel::Ident(id) => (id.as_str().to_string(), id.span().unwrap().start),
                            BlockLabel::String(s) => (s.value().to_string(), s.span().unwrap().start),
                        };
                        parent = next;
                        key = text;
                        key_at = label_at;
                        level += 1;
                    }
                    let items = match self.get(parent, &key) {
                        Some(items) => items,
                        None => {
                            let items = self.push(Value::Sequence(Vec::new()), at, level)?;
                            self.insert(parent, key, key_at, items)?;
                            items
                        }
                    };
                    let item = self.body(&block.body, at, level + 1)?;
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
        let start = expr.span().unwrap().start;
        let value = match expr {
            Expression::Null(_) => Value::Scalar("null".into(), "null"),
            Expression::Bool(b) => Value::Scalar(b.value().to_string(), "boolean"),
            Expression::Number(n) => Value::Scalar(n.value().to_string(), "number"),
            Expression::String(s) => Value::Scalar(s.value().to_string(), "string"),
            Expression::StringTemplate(t) => match literal(t.iter()) {
                Some(text) => Value::Scalar(text, "string"),
                None => Value::Unsupported(template_kind(t.iter())),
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
                    Some(text) => Value::Scalar(text, "string"),
                    None => Value::Unsupported(template_kind(template.iter())),
                }
            }
            // `-1` is a unary operator on a number literal in HCL; keep it a
            // number, since numbers are never compared anyway.
            Expression::UnaryOp(op)
                if op.operator.value() == &UnaryOperator::Neg
                    && matches!(op.expr, Expression::Number(_)) =>
            {
                let Expression::Number(n) = &op.expr else { unreachable!() };
                Value::Scalar(format!("-{}", n.value()), "number")
            }
            Expression::Array(array) => {
                let seq = self.push(Value::Sequence(Vec::new()), start, depth)?;
                for item in array.iter() {
                    let item = self.expr(item, depth + 1)?;
                    let Value::Sequence(list) = &mut self.nodes[seq].value else {
                        unreachable!()
                    };
                    list.push(item);
                }
                return Ok(seq);
            }
            // A computed key makes the whole object unsupported, so only a
            // rule whose path reaches it exits 2.
            Expression::Object(object)
                if object.iter().any(|(key, _)| object_key(key).is_none()) =>
            {
                Value::Unsupported("object with a computed key")
            }
            Expression::Object(object) => {
                let map = self.push(Value::Mapping(Vec::new()), start, depth)?;
                for (key, value) in object.iter() {
                    let at = key.span().unwrap().start;
                    let text = object_key(key).expect("checked above");
                    let value = self.expr(value.expr(), depth + 1)?;
                    self.insert(map, text, at, value)?;
                }
                return Ok(map);
            }
            Expression::Parenthesis(_) => Value::Unsupported("parenthesized expression"),
            Expression::Variable(_) => Value::Unsupported("variable or keyword"),
            Expression::Conditional(_) => Value::Unsupported("conditional"),
            Expression::FuncCall(_) => Value::Unsupported("function call"),
            Expression::Traversal(_) => Value::Unsupported("reference"),
            Expression::UnaryOp(_) | Expression::BinaryOp(_) => Value::Unsupported("operation"),
            Expression::ForExpr(_) => Value::Unsupported("for expression"),
        };
        self.push(value, start, depth)
    }
}

/// The text of an identifier or literal string object key.
fn object_key(key: &ObjectKey) -> Option<String> {
    match key {
        ObjectKey::Ident(id) => Some(id.as_str().to_string()),
        ObjectKey::Expression(Expression::String(s)) => Some(s.value().to_string()),
        ObjectKey::Expression(Expression::StringTemplate(t)) => literal(t.iter()),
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

fn map(content: &str) -> Result<Tree, String> {
    let body = hcl_edit::parser::parse_body(content).map_err(|err| {
        let at = err.location();
        format!("parse error at {}:{}: {}", at.line(), at.column(), err.message())
    })?;
    let mut tree = Tree { nodes: Vec::new(), keys: HashMap::new() };
    tree.body(&body, 0, 0).map_err(|(at, message)| {
        let (line, column) = position(content, at);
        format!("{message} at {line}:{column}")
    })?;
    Ok(tree)
}

fn print(tree: &Tree, content: &str, index: usize, path: String, out: &mut Vec<String>) {
    let node = &tree.nodes[index];
    let (line, column) = position(content, node.start);
    let shown = if path.is_empty() { "$".into() } else { path.clone() };
    match &node.value {
        Value::Scalar(text, kind) => out.push(format!("{shown} {kind} {line}:{column} {text:?}")),
        Value::Unsupported(what) => out.push(format!("{shown} unsupported {line}:{column} {what}")),
        Value::Sequence(items) => {
            out.push(format!("{shown} sequence {line}:{column} len={}", items.len()));
            for (i, item) in items.iter().enumerate() {
                print(tree, content, *item, format!("{path}[{i}]"), out);
            }
        }
        Value::Mapping(pairs) => {
            out.push(format!("{shown} mapping {line}:{column} keys={}", pairs.len()));
            for (key, _, value) in pairs {
                let step = if key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    format!(".{key}")
                } else {
                    format!("[{key:?}]")
                };
                print(tree, content, *value, format!("{path}{step}"), out);
            }
        }
    }
}

fn limits() {
    let deep = |levels: usize| format!("a = {}1{}\n", "[".repeat(levels), "]".repeat(levels));
    let deep_blocks = |levels: usize| format!("{}{}", "b {\n".repeat(levels), "}\n".repeat(levels));
    for levels in [63, 64, 65, 1_000, 100_000] {
        for (name, input) in [("list", deep(levels)), ("blocks", deep_blocks(levels))] {
            let started = Instant::now();
            let result = map(&input).map(|t| t.nodes.len());
            println!(
                "nesting {name} {levels}: {} in {:?}",
                match result {
                    Ok(n) => format!("ok, {n} nodes"),
                    Err(e) => e,
                },
                started.elapsed()
            );
        }
    }
    let chain = format!("a = {}\n", vec!["1"; 200].join(" + "));
    println!("operator chain 200: {}", map(&chain).err().unwrap_or_else(|| "ok".into()));
    for blocks in [1_000, 10_000, 40_000, 70_000] {
        let mut input = String::new();
        for i in 0..blocks {
            input.push_str(&format!(
                "resource \"storage_bucket\" \"b{i}\" {{\n  acl  = \"private\"\n  tags = {{ team = \"core\" }}\n}}\n"
            ));
        }
        let started = Instant::now();
        let parsed = hcl_edit::parser::parse_body(&input).is_ok();
        let parse_time = started.elapsed();
        let started = Instant::now();
        let result = map(&input).map(|t| t.nodes.len());
        println!(
            "{blocks} resource blocks: parse only {parsed} in {parse_time:?}; parse and map, {} KiB: {} in {:?}",
            input.len() / 1024,
            match result {
                Ok(n) => format!("ok, {n} nodes"),
                Err(e) => e,
            },
            started.elapsed()
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("limits") => limits(),
        Some("map") => {
            for file in &args[1..] {
                let content = std::fs::read_to_string(file).unwrap();
                println!("== {file}");
                match map(&content) {
                    Ok(tree) => {
                        let mut out = Vec::new();
                        print(&tree, &content, 0, String::new(), &mut out);
                        out.iter().for_each(|line| println!("{line}"));
                    }
                    Err(err) => println!("cannot be judged: {err}"),
                }
            }
        }
        _ => eprintln!("usage: hcl-spike map FILE... | hcl-spike limits"),
    }
}
