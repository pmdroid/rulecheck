use std::cmp::Reverse;

use ruff_python_ast::Stmt;
use ruff_python_ast::statement_visitor::{StatementVisitor, walk_stmt};
use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use super::ExperimentalNode;

pub(super) const KINDS: &[&str] = &["comment", "function_definition", "module"];
pub(super) const FIELDS: &[&str] = &[];

struct Functions<'a> {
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
            self.nodes.push(ExperimentalNode {
                kind: "function_definition",
                start: usize::from(start),
                end: usize::from(definition.end()),
                parent: None,
                field: None,
            });
        }
        walk_stmt(self, stmt);
    }
}

pub(super) fn parse(path: &str, content: &str) -> Result<Vec<ExperimentalNode>, String> {
    if !path.ends_with(".py") && !path.ends_with(".pyi") {
        return Err("Ruff only parses .py and .pyi files".into());
    }
    let parsed = ruff_python_parser::parse_module(content)
        .map_err(|error| format!("Ruff Python parse error: {error}"))?;
    let tokens = parsed.tokens();
    let mut functions = Functions {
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
    nodes.sort_unstable_by_key(|node| (node.start, Reverse(node.end), node.kind));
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
        if node.kind == "function_definition" {
            enclosing.push(out.len());
        }
        out.push(node);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_real_comments_and_their_nearest_function() {
        let source = "# outer\n@decorator('é def none')\nasync def outer():\n    # before\n    def inner():\n        # inside\n        return f\"literal # text {1}\"\n    return inner\n# outside\n";
        let nodes = parse("a.py", source).unwrap();
        let spans: Vec<_> = nodes
            .iter()
            .map(|node| (node.kind, &source[node.start..node.end], node.parent))
            .collect();
        assert_eq!(spans[0], ("module", source, None));
        assert_eq!(spans[1], ("comment", "# outer", Some(0)));
        assert!(spans[2].1.starts_with("async def outer():\n"));
        assert_eq!(spans[2].2, Some(0));
        assert_eq!(spans[3], ("comment", "# before", Some(2)));
        assert!(spans[4].1.starts_with("def inner():\n"));
        assert_eq!(spans[4].2, Some(2));
        assert_eq!(spans[5], ("comment", "# inside", Some(4)));
        assert_eq!(spans[6], ("comment", "# outside", Some(0)));
        assert_eq!(spans.len(), 7);
    }

    #[test]
    fn accepts_modern_python_and_rejects_invalid_source() {
        assert!(parse("a.pyi", "def a[T](value: T): ...\n").is_ok());
        assert!(parse("a.py", "def a():\n    return t\"{1}\"\n").is_ok());
        assert!(
            parse("a.py", "def a(\n")
                .err()
                .unwrap()
                .contains("Ruff Python parse error")
        );
        assert!(parse("a.txt", "").is_err());
    }
}
