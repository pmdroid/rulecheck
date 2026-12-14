//! Read only static declarations. No module resolution, transpilation or execution.
use crate::policy::{MAX_POLICY, Result};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::{HashMap, HashSet};

struct Reader<'a> {
    source: &'a str,
    path: &'a str,
    bindings: HashMap<String, std::ops::Range<usize>>,
    output: String,
    // JSON byte offset to source byte offset for typed deserialization errors.
    positions: Vec<(usize, usize)>,
}

impl Reader<'_> {
    fn error(&self, offset: usize, reason: impl std::fmt::Display) -> String {
        let before = &self.source[..self
            .source
            .floor_char_boundary(offset.min(self.source.len()))];
        let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
        let col = before.rsplit('\n').next().unwrap().encode_utf16().count() + 1;
        format!("{}:{line}:{col}: {reason}", self.path)
    }

    // Write in source order for byte-compatible policy hashes. A binding is a
    // slice of this buffer, so resolving one never recurses into its AST again.
    fn literal(&mut self, expr: &Expression, depth: usize) -> Result<()> {
        let start = expr.span().start as usize;
        if depth > 32 {
            return Err(self.error(start, "Literal nesting exceeds 32 levels"));
        }
        self.positions.push((self.output.len(), start));
        let invalid = || self.error(start, "Invalid Unicode string or template escape");
        match expr {
            Expression::StringLiteral(s) => {
                self.output
                    .push_str(&quote(s.value.as_str().ok_or_else(invalid)?));
            }
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
                let cooked = t.quasis[0].value.cooked.ok_or_else(invalid)?;
                self.output
                    .push_str(&quote(cooked.as_str().ok_or_else(invalid)?));
            }
            Expression::BooleanLiteral(b) => {
                self.output.push_str(if b.value { "true" } else { "false" })
            }
            Expression::NullLiteral(_) => self.output.push_str("null"),
            Expression::NumericLiteral(n) if n.value.is_finite() => {
                self.output.push_str(&n.value.to_string())
            }
            Expression::UnaryExpression(u)
                if u.operator.as_str() == "-"
                    && let Expression::NumericLiteral(n) = &u.argument
                    && n.value.is_finite() =>
            {
                self.output.push_str(&(-n.value).to_string())
            }
            Expression::Identifier(id) => {
                let range = self.bindings.get(id.name.as_str()).ok_or_else(|| {
                    self.error(
                        start,
                        "Unsupported value. Reference an earlier literal const.",
                    )
                })?;
                if self.output.len() + range.len() > MAX_POLICY {
                    return Err(self.error(start, "Expanded rule or set is too large"));
                }
                self.output.extend_from_within(range.clone());
            }
            Expression::ArrayExpression(array) => {
                self.output.push('[');
                for (i, item) in array.elements.iter().enumerate() {
                    let expr = item.as_expression().ok_or_else(|| {
                        self.error(
                            item.span().start as usize,
                            "Expected a literal array element",
                        )
                    })?;
                    if i != 0 {
                        self.output.push(',');
                    }
                    self.literal(expr, depth + 1)?;
                }
                self.output.push(']');
            }
            Expression::ObjectExpression(obj) => self.object(obj, depth)?,
            _ => {
                return Err(self.error(
                    start,
                    "Unsupported value. Use a plain literal or an earlier literal const.",
                ));
            }
        }
        if self.output.len() > MAX_POLICY {
            return Err(self.error(start, "Expanded rule or set is too large"));
        }
        Ok(())
    }

    fn object(&mut self, obj: &ObjectExpression, depth: usize) -> Result<()> {
        self.output.push('{');
        let mut seen = HashSet::new();
        for (i, prop) in obj.properties.iter().enumerate() {
            let start = prop.span().start as usize;
            let unsupported = || {
                self.error(
                    start,
                    "Unsupported object property. Write a plain key: value property.",
                )
            };
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                return Err(unsupported());
            };
            if p.computed || p.shorthand || p.method || p.kind != PropertyKind::Init {
                return Err(unsupported());
            }
            let key = match &p.key {
                PropertyKey::StaticIdentifier(id) => id.name.to_string(),
                PropertyKey::StringLiteral(s) => {
                    s.value.as_str().ok_or_else(unsupported)?.to_owned()
                }
                PropertyKey::NumericLiteral(n) => n.value.to_string(),
                _ => return Err(unsupported()),
            };
            if !seen.insert(key.clone()) {
                return Err(self.error(start, format!("Duplicate property {key}")));
            }
            if i != 0 {
                self.output.push(',');
            }
            self.positions.push((self.output.len(), start));
            self.output.push_str(&quote(&key));
            self.output.push(':');
            self.literal(&p.value, depth + 1)?;
        }
        self.output.push('}');
        Ok(())
    }
}

fn quote(s: &str) -> String {
    serde_json::to_string(s).expect("string serialization")
}

fn marker(statement: &Statement, helper: &str) -> bool {
    let Statement::ImportDeclaration(import) = statement else {
        return false;
    };
    let Some([ImportDeclarationSpecifier::ImportSpecifier(spec)]) =
        import.specifiers.as_ref().map(|v| v.as_slice())
    else {
        return false;
    };
    matches!(
        import.source.value.as_str(),
        Some("@pmdroid/rulecheck" | "@rulecheck/sdk")
    ) && import.phase.is_none()
        && import.with_clause.is_none()
        && import.import_kind == ImportOrExportKind::Value
        && spec.import_kind == ImportOrExportKind::Value
        && spec.local.name == helper
        && spec.imported.span() == spec.local.span
}

pub(super) fn parse(path: &str, source: &str, set: Option<&str>) -> Result<String> {
    let helper = if set.is_some() {
        "defineGlobSet"
    } else {
        "defineRule"
    };
    let mut reader = Reader {
        path,
        source,
        bindings: HashMap::new(),
        output: String::new(),
        positions: Vec::new(),
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    if let Some(err) = parsed.diagnostics.iter().next() {
        return Err(reader.error(err.labels.first().map_or(0, |l| l.offset() as usize), err));
    }
    let body = &parsed.program.body;
    if !parsed.program.directives.is_empty() || !body.first().is_some_and(|s| marker(s, helper)) {
        return Err(reader.error(0, format!("Expected the SDK marker import for {helper}")));
    }
    let Some((last, constants)) = body[1..].split_last() else {
        return Err(reader.error(source.len(), "Missing default export"));
    };
    for stmt in constants {
        let bad = || {
            reader.error(
                stmt.span().start as usize,
                "Unsupported statement. Use literal const declarations.",
            )
        };
        let Statement::VariableDeclaration(vars) = stmt else {
            return Err(bad());
        };
        if vars.kind != VariableDeclarationKind::Const || vars.declare {
            return Err(bad());
        }
        for decl in &vars.declarations {
            let bad = || reader.error(decl.span.start as usize, "Unsupported const declaration");
            let (BindingPattern::BindingIdentifier(id), Some(init)) = (&decl.id, &decl.init) else {
                return Err(bad());
            };
            if decl.type_annotation.is_some()
                || decl.definite
                || id.name == helper
                || reader.bindings.contains_key(id.name.as_str())
            {
                return Err(bad());
            }
            let start = reader.output.len();
            reader.literal(init, 0)?;
            reader
                .bindings
                .insert(id.name.to_string(), start..reader.output.len());
        }
    }
    let bad = || {
        reader.error(
            last.span().start as usize,
            format!("Expected export default {helper}({{...}})"),
        )
    };
    let Statement::ExportDefaultDeclaration(export) = last else {
        return Err(bad());
    };
    let ExportDefaultDeclarationKind::CallExpression(call) = &export.declaration else {
        return Err(bad());
    };
    if !matches!(&call.callee,Expression::Identifier(id) if id.name == helper)
        || call.optional
        || call.type_arguments.is_some()
        || call.arguments.len() != 1
    {
        return Err(bad());
    }
    let expr = call.arguments[0].as_expression().ok_or_else(bad)?;
    let base = reader.output.len();
    reader.literal(expr, 0)?;
    let mut json = reader.output.split_off(base);
    let pos = expr.span().start as usize;
    if !json.starts_with('{') {
        return Err(reader.error(pos, "Expected a literal object"));
    }
    let original_len = json.len();
    if let Some(name) = set {
        let comma = if json == "{}" { "" } else { "," };
        json.insert_str(1, &format!("\"name\":{}{comma}", quote(name)));
    }
    crate::policy::validate_source(&json, set.is_some()).map_err(|err| {
        let inserted = json.len() - original_len;
        let at = base + err.column().saturating_sub(1 + inserted);
        let location = reader
            .positions
            .iter()
            .rev()
            .find(|(offset, _)| *offset <= at)
            .map_or(pos, |(_, start)| *start);
        reader.error(
            location,
            err.to_string().split(" at line 1 column ").next().unwrap(),
        )
    })?;
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::parse;
    const IMPORT: &str = "import { defineRule } from '@pmdroid/rulecheck';\n";

    #[test]
    fn constants_and_cooked_strings_preserve_policy_bytes() {
        let body = r#"const name = "demo/\u0061", paths = ["src/**"];
const entry = {
  id: name, kind: 'forbidden-path', paths: paths,
  remediation: `Remove \u{1F4E6}`, fixtures: [{ path: "a", expect: null }],
};
export default defineRule(entry);"#;
        let encoded = parse("demo.rule.ts", &format!("{IMPORT}{body}"), None).unwrap();
        assert_eq!(
            encoded,
            r#"{"id":"demo/a","kind":"forbidden-path","paths":["src/**"],"remediation":"Remove 📦","fixtures":[{"path":"a","expect":null}]}"#
        );
    }

    #[test]
    fn rejects_deep_literals_and_large_expansions() {
        let nested = format!(
            "{IMPORT}const x = {}0{}; export default defineRule({{}});",
            "[".repeat(33),
            "]".repeat(33)
        );
        assert!(
            parse("deep.rule.ts", &nested, None)
                .unwrap_err()
                .contains("32 levels")
        );
        let mut source = format!("{IMPORT}const v0 = 'abc';");
        for i in 0..22 {
            source.push_str(&format!("const v{} = [v{i},v{i}];", i + 1));
        }
        source.push_str("export default defineRule(v22);");
        assert!(
            parse("large.rule.ts", &source, None)
                .unwrap_err()
                .contains("too large")
        );
    }

    #[test]
    fn shape_diagnostics_point_into_the_typescript_source() {
        let source = format!("{IMPORT}export default defineRule({{\n  id: false,\n}});");
        let error = parse("invalid.rule.ts", &source, None).unwrap_err();
        assert!(error.starts_with("invalid.rule.ts:3:7:"), "{error}");
    }
}
