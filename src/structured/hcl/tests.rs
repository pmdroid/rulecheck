use crate::structured::Structure;
use serde_json::{Value, json};

fn check<'a>(
    file: &str,
    body: &'a str,
    path: Value,
    assertion: Value,
) -> Result<Vec<&'a str>, String> {
    let rule: Structure = serde_json::from_value(json!({
        "format": "hcl", "path":path, "assert":assertion
    }))
    .unwrap();
    Ok(rule
        .compile()?
        .find_all(file, body, 100)?
        .into_iter()
        .map(|h| &body[h.span.start..h.span.end])
        .collect())
}

fn equals(expr: &str, want: Value) {
    let input = format!("value = {expr}\n");
    let result = check(
        "main.tf",
        &input,
        json!([{"key":"value"}]),
        json!({"kind":"equals","value":want}),
    );
    assert_eq!(result, Ok(vec![]), "{input}");
}

#[test]
fn expressions_keep_types_precedence_and_short_circuit_results() {
    for expr in [
        "1 + 2 * 3 == 7",
        "(1 + 2) * 3 == 9",
        "10 - 2 - 3 == 5",
        "-2 < 0 && 8 / 2 == 4",
        "10 % 3 != 2",
        "!false",
        "true || var.test",
        "!(var.test && false)",
        "true ? true : var.test",
        r#""true" != true"#,
        "null == null",
        "length([var.a, var.b]) >= 2",
        "contains([var.item, true], true)",
        r#"startswith("abc","a") && endswith("abc","c") && strcontains("abc","b")"#,
    ] {
        equals(expr, json!(true));
    }
    equals("lookup({a = false}, \"a\", true)", json!(false));
    equals("lookup({}, \"k\", null)", json!(null));
}

#[test]
fn walks_resolved_collections_and_computed_keys() {
    for (expr, want) in [
        (r#"({(lower("KEY")) = "ok"})["key"]"#, "ok"),
        (r#"merge({key = "first"}, {key = "second"}).key"#, "second"),
        (r#"concat(["a"], ["b"])[1]"#, "b"),
        (r#"keys({b=1,a=2})[0]"#, "a"),
        (r#"values({b="second",a="first"})[0]"#, "first"),
        (r#"join("-",flatten([["a"],["b","c"]]))"#, "a-b-c"),
        (r#"split(",", "a,b")[1]"#, "b"),
        (r#"reverse(["a","b"])[0]"#, "b"),
        (
            r#"join("",sort(distinct(compact(["b","",null,"a","a"]))))"#,
            "ab",
        ),
        (
            r#"trimprefix(trimsuffix(upper(trimspace(" xabcx ")), "X"), "X")"#,
            "ABC",
        ),
        (r#"tostring(1+2)"#, "3"),
        (r#"([{id="a"},{id="b"}][*].id)[0]"#, "a"),
        (r#"[{id="a"},{id="b"}].*.id[1]"#, "b"),
        (
            r#"join(",", [for i, name in ["a","b","c"]: "${i}-${name}" if i != 1])"#,
            "0-a,2-c",
        ),
        (r#"{for k, v in {a="x",b="y"}: upper(k) => v}.B"#, "y"),
        (r#"{for name in ["a","b"]: "all" => name...}.all[1]"#, "b"),
        (
            r#"join(",",flatten([for x in ["outer"]: [for x in ["inner"]: x]]))"#,
            "inner",
        ),
    ] {
        equals(expr, json!(want));
    }
}

#[test]
fn renders_known_templates_and_keeps_nested_unknown_parts() {
    equals(r#""${true}""#, json!(true));
    equals(r#""${1+2}""#, json!(3));
    equals(r#""${[1,2]}"[0]"#, json!(1));
    equals(r#""${upper("abc")}-${3*2}""#, json!("ABC-6"));
    equals(r#""%{ if 1 < 2 }yes%{ else }no%{ endif }""#, json!("yes"));
    equals(
        r#""%{ for k,v in {b="y",a="x"} }${k}=${v};%{ endfor }""#,
        json!("a=x;b=y;"),
    );
    equals(r#""a   ${~" b "~}    c""#, json!("a b c"));
    equals(
        r#""a %{~ if false ~} no %{~ else ~} yes %{~ endif ~} b""#,
        json!("ayesb"),
    );
    equals(r#""%{ for v in [1,2] ~} ${v} %{~ endfor }""#, json!("12"));
    let input = r#"locals { arn = "arn:${var.partition}:iam" }
value = "${local.arn}:policy/${var.name}"
"#;
    assert_eq!(
        check(
            "main.tf",
            input,
            json!([{"key":"value"}]),
            json!({"kind":"matches","pattern":"^arn:"})
        ),
        Ok(vec![])
    );
}

#[test]
fn preserves_source_spans_through_forward_references_and_jsonencode() {
    let source = r#"policy = jsonencode(local.doc)
locals {
  doc = { Statement = [for item in local.rules : merge(item, {Resource = var.arn})] }
  rules = [{ Action = "*" }, { Action = "safe" }]
}
"#;
    let path = json!([{"key":"policy"},{"key":"Statement"},{"each":"sequence"},{"key":"Action"}]);
    let assertion = json!({"kind":"not-equals","value":"*"});
    assert_eq!(
        check("main.tf", source, path, assertion),
        Ok(vec![r#""*""#])
    );
}

#[test]
fn dynamic_blocks_preserve_order_and_iterator_scope() {
    let source = r#"dynamic "rule" {
  for_each = ["first","second"]
  iterator = item
  content { name = item.value }
}
rule { name = "third" }
dynamic "rule" {
  for_each = { x = "fourth" }
  content { name = rule.value }
}
"#;
    let path = json!([{"key":"rule"},{"each":"sequence"},{"key":"name"}]);
    let assertion = json!({"kind":"equals","value":"none"});
    assert_eq!(
        check("main.tf", source, path.clone(), assertion.clone()),
        Ok(vec![
            r#""first""#,
            r#""second""#,
            r#""third""#,
            r#""fourth""#
        ])
    );
    let unknown = source.replace(r#"["first","second"]"#, "var.rules");
    assert!(
        check("main.tf", &unknown, path, assertion)
            .unwrap_err()
            .contains("dynamic block")
    );
    let empty = "dynamic \"rule\" {\n for_each = []\n content { name = \"x\" }\n}\n";
    assert_eq!(
        check(
            "main.tf",
            empty,
            json!([{"key":"rule"}]),
            json!({"kind":"absent"})
        ),
        Ok(vec![])
    );
}

#[test]
fn ambiguous_or_unsupported_values_cannot_silently_pass() {
    for expr in [
        "var.enabled ? true : false",
        "var.flag",
        "module.foo.enabled",
        "file(\"/etc/hosts\")",
        "timestamp()",
        "1/0",
        "1/2",
        "9223372036854775807 + 1",
        "[true][3]",
        "local.missing",
        "local.loop",
        "local.captured",
        "[for x in [true]: local.captured][0]",
        "[for x in [1]: x if var.keep]",
        "jsonencode([1])[0]",
        "length(jsonencode([1]))",
        "merge({},var.tags)",
    ] {
        let input = format!("locals {{\n loop = local.loop\n captured = x\n}}\nvalue = {expr}\n");
        let result = check(
            "main.tf",
            &input,
            json!([{"key":"value"}]),
            json!({"kind":"equals","value":true}),
        );
        assert!(result.unwrap_err().contains("static value"), "{input}");
    }
}

#[test]
fn repeated_local_expansion_is_bounded() {
    let mut input = "locals {\nx0 = \"0123456789\"\n".to_owned();
    for n in 1..35 {
        let prev = n - 1;
        input.push_str(&format!(
            "x{n} = \"${{local.x{prev}}}${{local.x{prev}}}\"\n"
        ));
    }
    input.push_str("}\nvalue = local.x34\n");
    assert!(
        check(
            "main.tf",
            &input,
            json!([{"key":"value"}]),
            json!({"kind":"present"})
        )
        .unwrap_err()
        .contains("evaluation limit")
    );
}

#[test]
fn extracts_only_complete_strings_and_supports_integer_filters() {
    use crate::structured::ExtractSource;
    let source: ExtractSource = serde_json::from_value(json!({
        "path":[{"key":"items"},{"each":"sequence","where":{"key":"rank","equals":1}},{"key":"name"}],
        "take":"value"
    })).unwrap();
    let extractor = source.compile_hcl().unwrap();
    let text = r#"items = [{rank = 1, name = lower("API")}, {rank = "1", name = var.unknown}]"#;
    let result = extractor.extract("service.hcl", text).unwrap();
    assert_eq!(result.len(), 1);
    let (name, span) = &result[0];
    assert_eq!(name, "api");
    assert_eq!(&text[span.start..span.end], r#"lower("API")"#);
    for value in [
        "var.name",
        r#""api-${var.name}""#,
        "true",
        "null",
        "123",
        r#"" api ""#,
    ] {
        let text = format!("items = [{{rank = 1, name = {value}}}]");
        assert!(extractor.extract("service.hcl", &text).is_err(), "{text}");
    }
    assert!(extractor.extract("service.json", text).is_err());
}

#[test]
fn unknown_dynamic_block_presence_and_duplicate_locals_are_errors() {
    let block = "dynamic \"rule\" {\n for_each = var.entries\n content { name = rule.key }\n}\n";
    for (path, assertion) in [
        (json!([{"key":"rule"}]), json!({"kind":"present"})),
        (json!([]), json!({"kind":"has-key","key":"rule"})),
        (json!([]), json!({"kind":"exact-keys","keys":["rule"]})),
    ] {
        assert!(
            check("main.tf", block, path, assertion)
                .unwrap_err()
                .contains("dynamic block")
        );
    }
    let text = "locals { name = 1 }\nlocals { name = 2 }\n";
    assert!(
        check(
            "main.tf",
            text,
            json!([{"key":"locals"}]),
            json!({"kind":"present"})
        )
        .unwrap_err()
        .contains("duplicate HCL local")
    );
}
