use super::ExperimentalNode;
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::FunctionType};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use std::cmp::Reverse;

pub(super) const KINDS: &[&str] = &[
    "program",
    "comment",
    "function_declaration",
    "function_expression",
    "arrow_function",
    "statement_block",
    "import_statement",
    "import_expression",
    "export_statement",
    "call_expression",
    "string",
];
pub(super) const FIELDS: &[&str] = &["body", "source"];

pub(super) fn parse(path: &str, content: &str) -> Result<Vec<ExperimentalNode>, String> {
    let source_type = SourceType::from_path(path)
        .map_err(|error| format!("cannot select Oxc source type for {path}: {error}"))?;
    let allocator = Allocator::default();
    let result = Parser::new(&allocator, content, source_type).parse();
    if let Some(error) = result.diagnostics.iter().next() {
        return Err(format!("Oxc could not parse {path}: {error}"));
    }
    if result.fatal_error {
        return Err(format!("Oxc could not parse {path}"));
    }
    let mut projection = Projection::default();
    projection.visit_program(&result.program);
    projection.add_comments(result.program.comments.iter().map(|comment| comment.span));
    Ok(projection.nodes)
}

#[derive(Default)]
struct Projection<'a> {
    nodes: Vec<ExperimentalNode>,
    // Keep omitted AST nodes on the stack too, so a promoted node cannot
    // accidentally inherit a field from a more distant ancestor.
    stack: Vec<(AstKind<'a>, Option<usize>)>,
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
        comments.sort_unstable_by_key(|comment| (comment.start, comment.end));
        // Oxc comments are separate trivia. Associate each with the narrowest
        // projected lexical container in a single sweep over source ranges.
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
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
                while let Some(&last) = containers.last() {
                    if self.nodes[last].end > self.nodes[i].start {
                        break;
                    }
                    containers.pop();
                }
                if self.nodes[i].end > start {
                    containers.push(i);
                }
            }
            while let Some(&last) = containers.last() {
                if self.nodes[last].end >= end {
                    break;
                }
                containers.pop();
            }
            self.push("comment", comment, containers.last().copied(), None);
        }
    }
}

impl<'a> Visit<'a> for Projection<'a> {
    fn enter_node(&mut self, node: AstKind<'a>) {
        let kind = match node {
            AstKind::Program(_) => Some("program"),
            AstKind::Function(function) => match function.r#type {
                FunctionType::FunctionDeclaration | FunctionType::TSDeclareFunction => {
                    Some("function_declaration")
                }
                FunctionType::FunctionExpression | FunctionType::TSEmptyBodyFunctionExpression => {
                    Some("function_expression")
                }
            },
            AstKind::ArrowFunctionExpression(_) => Some("arrow_function"),
            AstKind::FunctionBody(_) | AstKind::BlockStatement(_) => Some("statement_block"),
            AstKind::ImportDeclaration(_) => Some("import_statement"),
            AstKind::ImportExpression(_) => Some("import_expression"),
            AstKind::ExportDeclaration(_)
            | AstKind::ExportNamedDeclaration(_)
            | AstKind::ExportFromDeclaration(_)
            | AstKind::ExportAllDeclaration(_)
            | AstKind::ExportDefaultDeclaration(_) => Some("export_statement"),
            AstKind::CallExpression(_) => Some("call_expression"),
            AstKind::StringLiteral(_) => Some("string"),
            _ => None,
        };
        let index =
            kind.map(|kind| {
                let parent = self.mapped.last().copied();
                let field =
                    self.stack
                        .last()
                        .and_then(|&(direct, direct_index)| direct_index.map(|_| direct))
                        .and_then(|direct| match (direct, node) {
                            (
                                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_),
                                AstKind::FunctionBody(_),
                            ) => Some("body"),
                            (AstKind::ImportDeclaration(parent), AstKind::StringLiteral(value))
                                if parent.source.span == value.span =>
                            {
                                Some("source")
                            }
                            (AstKind::ImportExpression(parent), AstKind::StringLiteral(value))
                                if parent.source.span() == value.span =>
                            {
                                Some("source")
                            }
                            (
                                AstKind::ExportFromDeclaration(parent),
                                AstKind::StringLiteral(value),
                            ) if parent.source.span == value.span => Some("source"),
                            (
                                AstKind::ExportAllDeclaration(parent),
                                AstKind::StringLiteral(value),
                            ) if parent.source.span == value.span => Some("source"),
                            _ => None,
                        });
                let index = self.push(kind, node.span(), parent, field);
                self.mapped.push(index);
                index
            });
        self.stack.push((node, index));
    }

    fn leave_node(&mut self, _: AstKind<'a>) {
        if self.stack.pop().and_then(|(_, index)| index).is_some() {
            self.mapped.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_comments_stay_with_their_own_body() {
        let source =
            "// header\nfunction f() { /* café */ function inner() { // nested\n } }\n// tail\n";
        let nodes = parse("fixture.ts", source).unwrap();
        let texts: Vec<_> = nodes
            .iter()
            .filter(|node| node.kind == "comment")
            .map(|node| {
                let body = node.parent.map(|parent| &nodes[parent]);
                if body.is_some_and(|body| body.field == Some("body")) {
                    let function = &nodes[body.unwrap().parent.unwrap()];
                    (&source[node.start..node.end], Some(function.start))
                } else {
                    (&source[node.start..node.end], None)
                }
            })
            .collect();
        assert_eq!(
            texts,
            [
                ("// header", None),
                ("/* café */", source.find("function f")),
                ("// nested", source.find("function inner")),
                ("// tail", None),
            ],
        );
    }

    #[test]
    fn import_source_is_not_an_arbitrary_string() {
        let source = r#"
        import { x } from "./a.ts";
        export { x } from "./b.ts";
        export * from "./c.ts";
        const x = "./not-an-import.ts";
        const r = import("./d.ts");
        "#;
        let nodes = parse("fixture.mts", source).unwrap();
        let imports: Vec<_> = nodes
            .iter()
            .filter(|node| node.field == Some("source"))
            .map(|node| {
                (
                    nodes[node.parent.unwrap()].kind,
                    &source[node.start..node.end],
                )
            })
            .collect();
        assert_eq!(
            imports,
            [
                ("import_statement", "\"./a.ts\""),
                ("export_statement", "\"./b.ts\""),
                ("export_statement", "\"./c.ts\""),
                ("import_expression", "\"./d.ts\""),
            ],
        );
    }

    #[test]
    fn diagnostics_do_not_become_a_successful_partial_ast() {
        assert!(
            parse("fixture.ts", "const x = ;")
                .unwrap_err()
                .contains("Oxc")
        );
    }
}
