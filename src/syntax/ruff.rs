use std::cmp::Reverse;

use ruff_python_ast::Stmt;
use ruff_python_ast::statement_visitor::{StatementVisitor, walk_stmt};
use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use super::ExperimentalNode;

pub(super) const KINDS: &[&str] = &[
    "__comment_context",
    "__string_context",
    "block",
    "comment",
    "function_definition",
    "module",
];
pub(super) const FIELDS: &[&str] = &["body"];

struct Functions<'a> {
    content: &'a str,
    tokens: &'a Tokens,
    nodes: Vec<ExperimentalNode>,
}

impl<'a> StatementVisitor<'a> for Functions<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::FunctionDef(definition) = stmt {
            // Ruff includes decorators in the AST range. Use its own lexer
            // to locate the declaration's async/def token, rather than
            // searching the source for text that can also occur in a decorator.
            let after_decorators = definition
                .decorator_list
                .last()
                .map_or(definition.start(), Ranged::end);
            let start = self
                .tokens
                .after(after_decorators)
                .iter()
                .take_while(|token| token.start() < definition.name.start())
                .find(|token| matches!(token.kind(), TokenKind::Async | TokenKind::Def))
                .map_or(definition.start(), Ranged::start);
            let start = usize::from(start);
            let end = trailing_comment_end(
                self.content,
                start,
                usize::from(definition.end()),
                self.tokens.after(definition.end()),
            );
            self.nodes.push(ExperimentalNode {
                kind: "function_definition",
                start,
                end,
                parent: None,
                field: None,
            });
            if let Some(first) = definition.body.first() {
                self.nodes.push(ExperimentalNode {
                    kind: "block",
                    start: usize::from(first.start()),
                    end,
                    parent: None,
                    field: Some("body"),
                });
            }
        }
        walk_stmt(self, stmt);
    }
}

fn indentation(prefix: &str) -> Option<usize> {
    prefix.bytes().try_fold(0, |width, byte| {
        Some(match byte {
            b' ' => width + 1,
            b'\t' => (width / 8 + 1) * 8,
            12 => 0,
            _ => return None,
        })
    })
}

// Ruff drops trivia at the end of a declaration. Tree-sitter included
// trailing same-line notes and comment-only lines indented into the body.
fn trailing_comment_end(
    content: &str,
    start: usize,
    ast_end: usize,
    tail: &[ruff_python_ast::token::Token],
) -> usize {
    let line_prefix = |at: usize| {
        let line = content[..at].rfind('\n').map_or(0, |last| last + 1);
        &content[line..at]
    };
    let def_indent = indentation(line_prefix(start)).unwrap_or(0);
    let mut end = ast_end;
    for token in tail {
        match token.kind() {
            TokenKind::Comment => {
                let at = usize::from(token.start());
                let prefix = line_prefix(at);
                if at - prefix.len() <= ast_end
                    || indentation(prefix).is_some_and(|width| width > def_indent)
                {
                    end = usize::from(token.end());
                } else {
                    break;
                }
            }
            TokenKind::Newline | TokenKind::NonLogicalNewline | TokenKind::Dedent => {}
            _ => break,
        }
    }
    end
}

fn context_nodes(tokens: &Tokens) -> Vec<ExperimentalNode> {
    fn context(kind: &'static str, start: usize, end: usize) -> ExperimentalNode {
        ExperimentalNode {
            kind,
            start,
            end,
            parent: None,
            field: None,
        }
    }
    struct StringChunk {
        start: usize,
        braces: usize,
    }
    let mut out = Vec::new();
    let mut strings = Vec::<StringChunk>::new();
    for token in tokens.iter() {
        let start = usize::from(token.start());
        let end = usize::from(token.end());
        match token.kind() {
            TokenKind::Comment => out.push(context("__comment_context", start, end)),
            TokenKind::String => out.push(context("__string_context", start, end)),
            TokenKind::FStringStart | TokenKind::TStringStart => {
                strings.push(StringChunk { start, braces: 0 });
            }
            TokenKind::FStringEnd | TokenKind::TStringEnd => {
                if let Some(chunk) = strings.pop() {
                    out.push(context("__string_context", chunk.start, end));
                }
            }
            TokenKind::Lbrace => {
                if let Some(chunk) = strings.last_mut() {
                    if chunk.braces == 0 {
                        out.push(context("__string_context", chunk.start, start));
                    }
                    chunk.braces += 1;
                }
            }
            TokenKind::Rbrace => {
                if let Some(chunk) = strings.last_mut() {
                    chunk.braces = chunk.braces.saturating_sub(1);
                    if chunk.braces == 0 {
                        chunk.start = end;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub(super) fn parse(path: &str, content: &str) -> Result<Vec<ExperimentalNode>, String> {
    if !path.ends_with(".py") && !path.ends_with(".pyi") {
        return Err("Ruff only parses .py and .pyi files".into());
    }
    let parsed = ruff_python_parser::parse_module(content).map_err(|error| {
        let (line, column) = super::line_column(content, usize::from(error.location.start()));
        format!("cannot parse as Python near {line}:{column}; {error}")
    })?;
    let tokens = parsed.tokens();
    let mut functions = Functions {
        content,
        tokens,
        nodes: Vec::new(),
    };
    functions.visit_body(&parsed.syntax().body);
    let mut nodes = functions.nodes;
    nodes.extend(
        tokens
            .iter()
            .filter(|token| token.kind() == TokenKind::Comment)
            .map(|token| ExperimentalNode {
                kind: "comment",
                start: usize::from(token.start()),
                end: usize::from(token.end()),
                parent: None,
                field: None,
            }),
    );
    // Attach each node to its nearest enclosing emitted scope. A native
    // AST statement visit cannot attach comments because they are trivia.
    nodes.sort_by_key(|node| (node.start, Reverse(node.end), node.kind));
    let mut out = Vec::with_capacity(nodes.len() + 1);
    out.push(ExperimentalNode {
        kind: "module",
        start: 0,
        end: content.len(),
        parent: None,
        field: None,
    });
    let mut enclosing = vec![0];
    for mut node in nodes {
        while enclosing.len() > 1 && out[*enclosing.last().unwrap()].end < node.end {
            enclosing.pop();
        }
        node.parent = enclosing.last().copied();
        if matches!(node.kind, "function_definition" | "block") {
            enclosing.push(out.len());
        }
        out.push(node);
    }
    out.extend(context_nodes(tokens));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_real_comments_and_their_nearest_function_or_body() {
        let source = "# outer\n@decorator('é def none')\nasync def outer():\n    # before\n    def inner(): # on header\n        # inside\n        return f\"literal # text {1}\" # trailing\n        # suite tail\n    return inner\n# outside\n";
        let nodes = parse("a.py", source).unwrap();
        let spans: Vec<_> = nodes
            .iter()
            .filter(|node| node.kind == "comment")
            .map(|node| {
                (
                    &source[node.start..node.end],
                    nodes[node.parent.unwrap()].kind,
                )
            })
            .collect();
        assert_eq!(
            spans,
            [
                ("# outer", "module"),
                ("# before", "function_definition"),
                ("# on header", "function_definition"),
                ("# inside", "function_definition"),
                ("# trailing", "block"),
                ("# suite tail", "block"),
                ("# outside", "module"),
            ]
        );
        assert!(source[nodes[2].start..nodes[2].end].starts_with("async def outer():\n"));
    }

    #[test]
    fn skips_string_chunks_but_not_interpolation_code() {
        let source =
            "f\"front {f'inner {eval(x)} tail'} {'eval(a)'} {x!r:>{eval(y)}} {{escaped}} end\"\n";
        let spans = parse("a.py", source)
            .unwrap()
            .into_iter()
            .filter(|node| node.kind == "__string_context")
            .map(|node| &source[node.start..node.end])
            .collect::<Vec<_>>();
        assert_eq!(
            spans,
            [
                "f\"front ",
                "f'inner ",
                " tail'",
                " ",
                "'eval(a)'",
                " ",
                " {{escaped}} end\""
            ]
        );
    }

    #[test]
    fn accepts_modern_python_and_rejects_invalid_source() {
        assert!(parse("a.pyi", "def a[T](value: T): ...\n").is_ok());
        assert!(parse("a.py", "def a():\n    return t\"{1}\"\n").is_ok());
        assert!(
            parse("a.py", "def a(\n")
                .err()
                .unwrap()
                .contains("cannot parse as Python near")
        );
        assert!(parse("a.txt", "").is_err());
    }
}
