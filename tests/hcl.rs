mod common;

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(command: &mut Command, code: i32) -> Output {
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{command:?}: {output:?}");
    output
}

fn git(root: &Path, args: &[&str]) -> Output {
    run(Command::new("git").current_dir(root).args(args), 0)
}

fn commit(root: &Path) -> String {
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=Rulecheck",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "feature fixtures",
        ],
    );
    String::from_utf8(git(root, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned()
}

fn cli(root: &Path, args: &[&str], code: i32) -> Output {
    run(
        Command::new(env!("CARGO_BIN_EXE_rulecheck"))
            .current_dir(root)
            .args(args),
        code,
    )
}

fn check_policy(root: &Path) {
    let output = run(
        Command::new("node")
            .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/build.mjs"))
            .args(["--root"])
            .arg(root),
        0,
    );
    let policy: Value = serde_json::from_slice(&output.stdout).unwrap();
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    assert!(common::violations(&schema, &policy).is_empty());
}

#[test]
fn judges_static_hcl_through_the_installed_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    for (name, rule) in [
        ("modules", include_str!("fixtures/hcl/modules.rule.ts")),
        ("acl", include_str!("fixtures/hcl/acl.rule.ts")),
    ] {
        fs::write(root.join(format!(".rulecheck/rules/{name}.rule.ts")), rule).unwrap();
    }
    let path = root.join("main.tf");
    let input = r#"# module version = "not a value"
module "app" { version = "1" }
module "app" { source = "./app" }
resource "other" "b" { acl = "public" }
resource "storage_bucket" "s" {
  # café
  acl = "public"
  tags = var.tags
}
resource "storage_bucket" "s" { acl = "private" }
"#;
    fs::write(&path, input).unwrap();
    let head = commit(root);
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    let inspect = |args: &[&str], code| -> Value {
        let args = [
            vec!["check", "--all-matches", "--format", "json"],
            args.to_vec(),
        ]
        .concat();
        serde_json::from_slice(&cli(root, &args, code).stdout).unwrap()
    };
    let state = inspect(&[], 1);
    let hits = state["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 2, "{hits:?}");
    for (line, column) in [(7, 9), (3, 1)] {
        let hit = hits.iter().find(|item| item["line"] == line).unwrap();
        assert_eq!(hit["column"], column);
    }
    assert_eq!(
        state["findings"],
        inspect(&["--commit", &head], 1)["findings"]
    );

    fs::write(&path, input.replace("acl = \"private\"", "acl = var.acl")).unwrap();
    let opaque = inspect(&[], 2);
    assert_eq!(opaque["partial"]["reason"], "evaluation-error");
    assert_eq!(opaque["findings"].as_array().unwrap().len(), 1);
    assert!(
        opaque["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("static value")
    );

    for (source, diagnostic) in [
        ("module \"x\" {\n".to_owned(), "HCL parse error"),
        ("a = 1\na = 2\n".to_owned(), "redefined attribute"),
        (
            format!("a = {}1{}\n", "[".repeat(1000), "]".repeat(1000)),
            "HCL parse error",
        ),
        (format!("a = [0{}]\n", ",0".repeat(200_000)), "200000 nodes"),
        ("#".repeat(1024 * 1024 + 1), "input exceeds 1048576 bytes"),
    ] {
        fs::write(&path, source).unwrap();
        let failure = inspect(&[], 2);
        assert!(
            failure["diagnostics"].to_string().contains(diagnostic),
            "{failure}"
        );
    }
}

#[test]
fn maps_literal_object_keys_without_evaluating_values() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    fs::write(
        root.join(".rulecheck/rules/tags.rule.ts"),
        r#"
import { defineRule } from "@pmdroid/rulecheck";
export default defineRule({
  id: "config/owner", kind: "structured", paths: ["*.tf"],
  structure: { format: "hcl", path: [{key: "tags"}], assert: {kind: "has-key", key: "owner"} },
  remediation: "Declare the owner.",
  fixtures: [{path: "main.tf", content: 'tags = {"owner" = var.owner, env = "prod"}', expect: null},
    {path: "main.tf", content: 'tags = {env = "prod"}', expect: {line: 1, column: 1}}],
});
"#,
    )
    .unwrap();
    let path = root.join("main.tf");
    fs::write(&path, "tags = {\"owner\" = var.owner, env = \"stage\"}\n").unwrap();
    let head = commit(root);
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    cli(root, &["check", "--commit", &head], 0);
    for (content, code, fragment) in [
        ("tags = { env = \"prod\" }\n", 1, "main.tf:1:1:"),
        (
            "tags = { owner = \"a\", \"owner\" = \"b\" }\n",
            2,
            "duplicate HCL key",
        ),
        (
            "tags = { owner = \"a\", owner = \"b\" }\n",
            2,
            "redefined object key",
        ),
        ("tags = { (var.key) = \"team\" }\n", 2, "computed key"),
    ] {
        fs::write(&path, content).unwrap();
        let result = cli(root, &["check", "--format", "json"], code);
        let json = String::from_utf8(result.stdout).unwrap();
        if code == 1 {
            let json: Value = serde_json::from_str(&json).unwrap();
            assert_eq!(json["findings"][0]["column"], 1, "{fragment}: {json}");
        } else {
            assert!(json.contains(fragment), "{json}");
        }
    }
}

#[test]
fn selects_jsonencode_fields_with_original_locations_and_unknown_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    fs::write(
        root.join(".rulecheck/rules/policy.rule.ts"),
        include_str!("fixtures/hcl/policy.rule.ts"),
    )
    .unwrap();
    let path = root.join("main.tf");
    let input = r#"policy = jsonencode({
  Statement = [
    { Effect = "Allow", Action = "*", Resource = var.target },
    { Effect = "Deny", Action = var.action },
    { Effect = "Other${var.suffix}", Action = var.action },
    { Effect = "Allow", Sid = "café", Action = "*", Resource = merge(var.a, var.b) },
  ]
})
"#;
    fs::write(&path, input).unwrap();
    let head = commit(root);
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    for args in [vec![], vec!["--commit", &head]] {
        let args = [vec!["check", "--all-matches", "--format", "json"], args].concat();
        let report: Value = serde_json::from_slice(&cli(root, &args, 1).stdout).unwrap();
        let hits = report["findings"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        for (hit, line) in hits.iter().zip([3, 6]) {
            let (before, _) = input
                .lines()
                .nth(line - 1)
                .unwrap()
                .split_once("\"*\"")
                .unwrap();
            assert_eq!(hit["line"], line);
            assert_eq!(hit["column"], before.chars().count() + 1);
            let start = hit["byteStart"].as_u64().unwrap() as usize;
            let end = hit["byteEnd"].as_u64().unwrap() as usize;
            assert_eq!(&input[start..end], r#""*""#);
        }
    }
    for (expr, reason) in [
        ("jsonencode()", "function call"),
        ("jsonencode(var.policy)", "function call"),
        ("jsonencode(\"{}\")", "function call"),
        ("jsonencode({}, {})", "function call"),
        ("jsonencode([{}]...)", "function call"),
        ("provider::test::jsonencode({})", "function call"),
        ("other({})", "function call"),
        ("jsonencode({(var.key) = 1})", "computed key"),
        ("jsonencode({Statement = var.items})", "reference"),
        (
            r#"jsonencode({Statement = [{Effect = "Allow", Action = var.action}]})"#,
            "reference",
        ),
        (
            r#"jsonencode({Statement = [{Effect = "A${var.rest}", Action = "*"}]})"#,
            "interpolated template",
        ),
        ("jsonencode({a = 1, \"a\" = 2})", "duplicate HCL key"),
    ] {
        fs::write(&path, format!("policy = {expr}\n")).unwrap();
        let report = cli(root, &["check", "--format", "json"], 2);
        let json = String::from_utf8(report.stdout).unwrap();
        assert!(json.contains(reason), "{expr}: {json}");
    }
}

#[test]
fn partial_values_only_settle_decidable_assertions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    let check = |assertion: &str, expr: &str, code| {
        let rule = format!(
            r#"
import {{ defineRule }} from "@pmdroid/rulecheck";
export default defineRule({{
  id: "config/value", kind: "structured", paths: ["*.tf"],
  structure: {{ format: "hcl", path: [{{ key: "value" }}], assert: {{ {assertion} }} }},
  remediation: "Check the value.",
  fixtures: [{{ path: "main.tf", content: "other = true", expect: null }}],
}});
"#
        );
        fs::write(root.join(".rulecheck/rules/value.rule.ts"), rule).unwrap();
        fs::write(root.join("main.tf"), format!("value = {expr}\n")).unwrap();
        git(root, &["add", "-A"]);
        let output = cli(root, &["check", "--format", "json"], code);
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        if code == 2 {
            assert!(
                report["diagnostics"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains("static value"),
                "{expr}: {report}"
            );
        } else if code == 1 {
            let hit = &report["findings"][0];
            assert_eq!(hit["line"], 1);
            if expr.starts_with('"') {
                assert_eq!(hit["column"], 9, "{expr}: {report}");
                assert_eq!(hit["byteEnd"], 8 + expr.len(), "{expr}: {report}");
            }
        }
    };
    let no_star = r#"kind: "not-equals", value: "*""#;
    check(no_star, r#""arn:aws:s3:::${var.bucket}/*""#, 0);
    check(no_star, r#""*${var.suffix}*""#, 0);
    check(no_star, r#""*${var.suffix}""#, 2);
    check(no_star, r#""${var.action}""#, 2);
    check(no_star, r#""${"*"}""#, 1);
    check(
        r#"kind: "equals", value: "${var.literal}""#,
        r#""$${var.literal}""#,
        0,
    );
    check(no_star, r#""x${~var.action}""#, 0);
    check(no_star, r#""%{ if var.ok }a%{ endif }""#, 2);
    check(no_star, "var.action", 2);
    let equals = r#"kind: "equals", value: "abc""#;
    check(equals, r#""a${var.x}b${var.y}c""#, 2);
    check(equals, r#""a${var.x}bc${var.y}c""#, 1);
    check(equals, r#""${var.x}c${var.y}b${var.z}""#, 1);
    let prefix = r#"kind: "matches", pattern: "^arn:""#;
    check(prefix, r#""arn:${var.partition}:iam""#, 0);
    check(prefix, r#""wrong:${var.partition}""#, 1);
    check(prefix, r#""ar${var.rest}""#, 2);
    check(prefix, "<<-EOT\n    arn:${var.partition}:iam\n    EOT", 0);
    let suffix = r#"kind: "not-matches", pattern: "/ReadOnlyAccess$""#;
    check(
        suffix,
        r#""arn:${var.partition}:iam::aws:policy/ReadOnlyAccess""#,
        1,
    );
    check(suffix, r#""arn:${var.partition}:iam::aws:policy/Other""#, 0);
    check(suffix, r#""arn:${var.name}""#, 2);
    check(
        r#"kind: "matches", pattern: "^a.*z$""#,
        r#""a${var.x}z""#,
        2,
    );
    let exact_star = r#"kind: "not-matches", pattern: "^\\*$""#;
    check(exact_star, r#""arn:${var.bucket}/*""#, 0);
    check(exact_star, r#""*${var.suffix}""#, 2);
    let fragment = r#"kind: "matches", pattern: "iam""#;
    check(fragment, r#""${var.prefix}:iam:${var.suffix}""#, 0);
    check(fragment, r#""arn:${var.iam}""#, 2);
    check(
        r#"kind: "contains", value: true"#,
        r#"jsonencode(["true", var.flag, true])"#,
        0,
    );
    check(
        r#"kind: "contains", value: null"#,
        r#"jsonencode(["null", "x${var.name}"])"#,
        1,
    );
    let contains = r#"kind: "contains", value: "*""#;
    check(contains, r#"jsonencode([var.action, "*"])"#, 0);
    check(contains, r#"jsonencode(["*", var.action])"#, 0);
    check(
        contains,
        r#"jsonencode(["s3:${var.action}", var.other])"#,
        2,
    );
    check(
        contains,
        r#"jsonencode(["s3:${var.action}", "iam:GetRole"])"#,
        1,
    );
}

#[test]
fn hcl_recipes_match_schema_fixtures_and_exact_commits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    fs::create_dir_all(root.join("infra")).unwrap();
    for name in [
        "structured-hcl-policy",
        "structured-hcl-port",
        "consistency-hcl",
    ] {
        let file = format!("{name}.rule.ts");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("docs/examples/rules")
                .join(&file),
            root.join(".rulecheck/rules").join(&file),
        )
        .unwrap();
    }
    fs::write(
        root.join("infra/main.tf"),
        r#"variable "listeners" { type = list(any) }
locals { actions = ["*"] }
resource "aws_iam_role_policy" "logs" {
  policy = jsonencode({
    Statement = [for a in local.actions : { Effect = "Allow", Action = [a], Resource = var.target }]
  })
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("infra/prod.tfvars"),
        "listeners = [{ public = true, port = 80 }]\nextra = 1\n",
    )
    .unwrap();
    fs::write(
        root.join("infra/server.hcl"),
        "listeners = [{ public = !false, port = 400 + 43 }]\n",
    )
    .unwrap();
    let head = commit(root);
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    let inspect = |args: &[&str]| -> Value {
        let args = [
            vec!["check", "--format", "json", "--all-matches"],
            args.to_vec(),
        ]
        .concat();
        serde_json::from_slice(&cli(root, &args, 1).stdout).unwrap()
    };
    let report = inspect(&[]);
    assert_eq!(
        report["findings"],
        inspect(&["--commit", &head])["findings"]
    );
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 3, "{report}");
    for (hit, (rule, line, col)) in hits.iter().zip([
        ("infra/no-wildcard-action", 2, 21),
        ("infra/public-port", 1, 38),
        ("infra/declared-inputs", 2, 1),
    ]) {
        assert_eq!(hit["ruleId"], rule);
        assert_eq!(hit["line"], line);
        assert_eq!(hit["column"], col);
    }
}

#[test]
fn signed_integer_rules_keep_hcl_types_and_reject_unsafe_values() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    let rule = r#"import { defineRule } from "@pmdroid/rulecheck";
export default defineRule({
  id: "config/priority", kind: "structured", paths: ["*.hcl"],
  structure: { format: "hcl", path: [{key:"items"},{each:"sequence",where:{key:"group",equals:2}},{key:"priority"}],
    assert: {kind:"equals",value:-1} },
  remediation: "Set the priority.",
  fixtures: [
    {path:"test.hcl",content:'items = [{ group = 2, priority = 0 - 1 }]',expect:null},
    {path:"test.hcl",content:'items = [{ group = 2, priority = "-1" }]',expect:{line:1,column:34}},
  ],
});"#;
    let path = root.join(".rulecheck/rules/priority.rule.ts");
    fs::write(&path, rule).unwrap();
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    for invalid in ["9007199254740992", "1.5"] {
        fs::write(&path, rule.replace("value:-1", &format!("value:{invalid}"))).unwrap();
        let result = cli(root, &["validate"], 2);
        assert!(String::from_utf8_lossy(&result.stderr).contains("safe integer"));
    }
}
