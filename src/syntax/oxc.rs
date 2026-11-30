use super::ExperimentalNode;
use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{FunctionType, ObjectProperty, PropertyKind},
};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use std::cmp::Reverse;

pub(super) const KINDS: &[&str] = &[
    "program",
    "comment",
    "function_declaration",
    "function_expression",
    "generator_function_declaration",
    "generator_function",
    "method_definition",
    "function_signature",
    "arrow_function",
    "statement_block",
    "import_statement",
    "import_expression",
    "import_type",
    "import_require_clause",
    "export_statement",
    "call_expression",
    "debugger_statement",
    "non_null_expression",
    "identifier",
    "template_string",
    "string",
    "__field_value",
    "__comment_context",
    "__string_context",
    "__jsx_entity",
];
pub(super) const FIELDS: &[&str] = &["body", "source", "name", "function"];

pub(super) fn parse(path: &str, content: &str) -> Result<Vec<ExperimentalNode>, String> {
    let ty = SourceType::from_path(path)
        .map_err(|err| format!("cannot select Oxc source type for {path}: {err}"))?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, content, ty).parse();
    if let Some(error) = parsed.diagnostics.iter().next() {
        let mut at = error
            .labels
            .first()
            .map(|label| label.offset() as usize)
            .unwrap_or(0)
            .min(content.len());
        while !content.is_char_boundary(at) {
            at -= 1;
        }
        // If a semicolon immediately interrupts an opening parenthesis, the
        // incomplete group begins at that parenthesis.
        if content.as_bytes().get(at) == Some(&b';') && content[..at].trim_end().ends_with('(') {
            at = content[..at].trim_end().len() - 1;
        }
        return Err(parse_error(path, content, at));
    }
    if parsed.fatal_error {
        return Err(parse_error(path, content, 0));
    }
    let mut projection = Projection {
        content,
        ..Projection::default()
    };
    projection.visit_program(&parsed.program);
    projection.add_comments(parsed.program.comments.iter().map(|comment| comment.span));
    Ok(projection.nodes)
}

fn parse_error(path: &str, content: &str, at: usize) -> String {
    let before = &content[..at];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(1, |text| text.len() + 1);
    let dialect = if path.ends_with(".tsx") {
        "TSX"
    } else {
        "TypeScript"
    };
    format!("cannot parse as {dialect} near {line}:{col}; fix the syntax or narrow the path scope")
}

#[derive(Default)]
struct Projection<'a> {
    content: &'a str,
    nodes: Vec<ExperimentalNode>,
    // Omitted AST wrappers cannot accidentally promote their fields.
    walk: Vec<(AstKind<'a>, Option<usize>)>,
    mapped: Vec<usize>,
}

impl Projection<'_> {
    fn push(
        &mut self,
        kind: &'static str,
        range: Span,
        parent: Option<usize>,
        field: Option<&'static str>,
    ) -> usize {
        let index = self.nodes.len();
        self.nodes.push(ExperimentalNode {
            kind,
            start: range.start as usize,
            end: range.end as usize,
            parent,
            field,
        });
        index
    }

    fn add_comments(&mut self, comments: impl Iterator<Item = Span>) {
        let mut comments: Vec<_> = comments.collect();
        comments.sort_unstable_by_key(|c| (c.start, c.end));
        let mut order: Vec<usize> = (0..self.nodes.len())
            .filter(|&i| {
                !self.nodes[i].kind.starts_with("__") || self.nodes[i].field == Some("body")
            })
            .collect();
        order.sort_unstable_by_key(|&i| (self.nodes[i].start, Reverse(self.nodes[i].end), i));
        let mut order = order.into_iter().peekable();
        let mut containers = Vec::<usize>::new();
        for comment in comments {
            let start = comment.start as usize;
            let end = comment.end as usize;
            while let Some(&i) = order.peek() {
                if self.nodes[i].start > start {
                    break;
                }
                order.next();
                while containers
                    .last()
                    .is_some_and(|&last| self.nodes[last].end <= self.nodes[i].start)
                {
                    containers.pop();
                }
                if self.nodes[i].end > start {
                    containers.push(i);
                }
            }
            while containers
                .last()
                .is_some_and(|&last| self.nodes[last].end < end)
            {
                containers.pop();
            }
            self.push("comment", comment, containers.last().copied(), None);
            self.push("__comment_context", comment, None, None);
        }
    }

    fn template_ranges(&mut self, span: Span, quasis: impl ExactSizeIterator<Item = Span>) {
        // Quasi spans exclude backticks, closing brace, and opener. The full
        // interpolation (including its delimiters) is outside literal context.
        let len = quasis.len();
        for (i, text) in quasis.enumerate() {
            let start = if i == 0 { span.start } else { text.start };
            let end = if i + 1 == len { span.end } else { text.end };
            if start < end {
                self.push("__string_context", Span::new(start, end), None, None);
            }
        }
    }

    fn jsx_entities(&mut self, span: Span) {
        let raw = &self.content.as_bytes()[span.start as usize..span.end as usize];
        let mut at = 0;
        while let Some(offset) = raw[at..].iter().position(|&b| b == b'&') {
            let first = at + offset;
            let mut cursor = first + 1;
            let valid = match raw.get(cursor) {
                Some(b'#') => {
                    cursor += 1;
                    let hex = matches!(raw.get(cursor), Some(b'x' | b'X'));
                    cursor += usize::from(hex);
                    let start = cursor;
                    while raw.get(cursor).is_some_and(|b| {
                        if hex {
                            b.is_ascii_hexdigit()
                        } else {
                            b.is_ascii_digit()
                        }
                    }) {
                        cursor += 1;
                    }
                    cursor > start
                }
                Some(b) if b.is_ascii_alphabetic() => {
                    while raw.get(cursor).is_some_and(u8::is_ascii_alphanumeric) {
                        cursor += 1;
                    }
                    true
                }
                _ => false,
            };
            if valid && raw.get(cursor) == Some(&b';') {
                self.push(
                    "__jsx_entity",
                    Span::new(span.start + first as u32, span.start + cursor as u32 + 1),
                    None,
                    None,
                );
            }
            at = cursor;
        }
    }
}

impl<'a> Visit<'a> for Projection<'a> {
    fn enter_node(&mut self, node: AstKind<'a>) {
        let direct = self.walk.last().map(|entry| entry.0);
        let in_method = direct.is_some_and(method);
        let is_arrow_body = matches!(direct, Some(AstKind::ArrowFunctionExpression(arrow)) if arrow.body.span() == node.span());
        let kind = match node {
            AstKind::Program(_) => Some("program"),
            node if method(node) => Some("method_definition"),
            AstKind::Function(_) if in_method => None,
            AstKind::Function(f) => match f.r#type {
                FunctionType::TSDeclareFunction => Some("function_signature"),
                FunctionType::FunctionDeclaration if f.generator => {
                    Some("generator_function_declaration")
                }
                FunctionType::FunctionDeclaration => Some("function_declaration"),
                FunctionType::FunctionExpression if f.generator => Some("generator_function"),
                FunctionType::FunctionExpression | FunctionType::TSEmptyBodyFunctionExpression => {
                    Some("function_expression")
                }
            },
            AstKind::ArrowFunctionExpression(_) => Some("arrow_function"),
            AstKind::FunctionBody(_) | AstKind::BlockStatement(_) => Some("statement_block"),
            AstKind::ImportDeclaration(_) | AstKind::TSImportEqualsDeclaration(_) => {
                Some("import_statement")
            }
            AstKind::ImportExpression(_) => Some("import_expression"),
            AstKind::TSImportType(_) => Some("import_type"),
            AstKind::TSExternalModuleReference(_) => Some("import_require_clause"),
            AstKind::ExportDeclaration(_)
            | AstKind::ExportNamedDeclaration(_)
            | AstKind::ExportFromDeclaration(_)
            | AstKind::ExportAllDeclaration(_)
            | AstKind::ExportDefaultDeclaration(_) => Some("export_statement"),
            AstKind::CallExpression(_) | AstKind::TaggedTemplateExpression(_) => {
                Some("call_expression")
            }
            AstKind::DebuggerStatement(_) => Some("debugger_statement"),
            AstKind::TSNonNullExpression(_) => Some("non_null_expression"),
            AstKind::BindingIdentifier(_)
            | AstKind::IdentifierReference(_)
            | AstKind::IdentifierName(_) => Some("identifier"),
            AstKind::TemplateLiteral(_) | AstKind::TSTemplateLiteralType(_) => {
                Some("template_string")
            }
            AstKind::StringLiteral(_) => Some("string"),
            _ => None,
        };
        let kind = kind.or(is_arrow_body.then_some("__field_value"));
        let index = kind.map(|kind| {
            let parent = self.mapped.last().copied();
            let direct = self
                .walk
                .last()
                .and_then(|&(node, index)| index.map(|_| node));
            let field = match (direct, node) {
                _ if is_arrow_body => Some("body"),
                (
                    Some(AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)),
                    AstKind::FunctionBody(_),
                ) => Some("body"),
                (Some(AstKind::Function(f)), AstKind::BindingIdentifier(id))
                    if f.id.as_ref().is_some_and(|name| name.span == id.span) =>
                {
                    Some("name")
                }
                (Some(AstKind::ImportDeclaration(n)), AstKind::StringLiteral(v))
                    if n.source.span == v.span =>
                {
                    Some("source")
                }
                (Some(AstKind::ImportExpression(n)), AstKind::StringLiteral(v))
                    if n.source.span() == v.span =>
                {
                    Some("source")
                }
                (Some(AstKind::TSImportType(n)), AstKind::StringLiteral(v))
                    if n.source.span == v.span =>
                {
                    Some("source")
                }
                (Some(AstKind::TSExternalModuleReference(n)), AstKind::StringLiteral(v))
                    if n.expression.span == v.span =>
                {
                    Some("source")
                }
                (Some(AstKind::ExportFromDeclaration(n)), AstKind::StringLiteral(v))
                    if n.source.span == v.span =>
                {
                    Some("source")
                }
                (Some(AstKind::ExportAllDeclaration(n)), AstKind::StringLiteral(v))
                    if n.source.span == v.span =>
                {
                    Some("source")
                }
                (None, AstKind::FunctionBody(_))
                    if self
                        .walk
                        .iter()
                        .rev()
                        .nth(1)
                        .is_some_and(|entry| method(entry.0)) =>
                {
                    Some("body")
                }
                _ => None,
            };
            let index = self.push(kind, node.span(), parent, field);
            self.mapped.push(index);
            index
        });
        match node {
            AstKind::CallExpression(call) => {
                self.push("__field_value", call.callee.span(), index, Some("function"));
            }
            AstKind::TaggedTemplateExpression(tag) => {
                self.push("__field_value", tag.tag.span(), index, Some("function"));
            }
            AstKind::StringLiteral(value) => {
                self.push("__string_context", value.span, None, None);
                if matches!(direct, Some(AstKind::JSXAttribute(_))) {
                    self.jsx_entities(value.span);
                }
            }
            AstKind::TemplateLiteral(value) => {
                self.template_ranges(value.span, value.quasis.iter().map(|q| q.span))
            }
            AstKind::TSTemplateLiteralType(value) => {
                self.template_ranges(value.span, value.quasis.iter().map(|q| q.span))
            }
            _ => {}
        }
        self.walk.push((node, index));
    }

    fn leave_node(&mut self, _: AstKind<'a>) {
        if self.walk.pop().and_then(|(_, index)| index).is_some() {
            self.mapped.pop();
        }
    }
}

fn method(node: AstKind<'_>) -> bool {
    matches!(node, AstKind::MethodDefinition(_))
        || matches!(node, AstKind::ObjectProperty(prop) if object_method(prop))
}
fn object_method(prop: &ObjectProperty<'_>) -> bool {
    prop.method || prop.kind != PropertyKind::Init
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concise_jsx_arrow_owns_its_comments_and_nodes() {
        let source = "export const View = (p: { t?: string }) => (\n  <p>\n    {/* note */}\n    {p.t!}\n  </p>\n);\n";
        let nodes = parse("fixture.tsx", source).unwrap();
        let body = nodes.iter().position(|n| n.field == Some("body")).unwrap();
        let parent = nodes[body].parent.unwrap();
        assert_eq!(nodes[parent].kind, "arrow_function");
        let comment = nodes.iter().find(|n| n.kind == "comment").unwrap();
        let assertion = nodes
            .iter()
            .find(|n| n.kind == "non_null_expression")
            .unwrap();
        assert_eq!(
            (comment.start, comment.end, comment.parent),
            (56, 66, Some(body))
        );
        assert_eq!(
            (assertion.start, assertion.end, assertion.parent),
            (73, 77, Some(body))
        );
    }

    #[test]
    fn context_literal_boundaries_omit_the_entire_interpolation() {
        let source = r#"const t = `eval(${/* eval(comment) */ eval("eval(string)")})`;
const jsx = <div data-url="é &amp; &#x26; &thing"/>;
"#;
        let nodes = parse("fixture.tsx", source).unwrap();
        let text = |kind| {
            nodes
                .iter()
                .filter(|n| n.kind == kind)
                .map(|n| &source[n.start..n.end])
                .collect::<Vec<_>>()
        };
        assert_eq!(
            text("__string_context"),
            [
                "`eval(",
                ")`",
                r#""eval(string)""#,
                r#""é &amp; &#x26; &thing""#,
            ]
        );
        assert_eq!(text("__comment_context"), ["/* eval(comment) */"]);
        assert_eq!(text("__jsx_entity"), ["&amp;", "&#x26;"]);
    }

    #[test]
    fn only_direct_string_sources_are_import_references() {
        let source = r#"
import { x } from "./a.ts";
export { x } from "./b.ts";
import Legacy = require("./c.ts");
const c = load<typeof import("./d.ts")>();
const d = import("./e.ts");
const e = import(("./not.ts"));
const f = import(name,"./also-not.ts");
"#;
        let nodes = parse("fixture.ts", source).unwrap();
        let imports: Vec<_> = nodes
            .iter()
            .filter(|n| n.field == Some("source"))
            .map(|n| (nodes[n.parent.unwrap()].kind, &source[n.start..n.end]))
            .collect();
        assert_eq!(
            imports,
            [
                ("import_statement", "\"./a.ts\""),
                ("export_statement", "\"./b.ts\""),
                ("import_require_clause", "\"./c.ts\""),
                ("import_type", "\"./d.ts\""),
                ("import_expression", "\"./e.ts\""),
            ]
        );
    }
}
