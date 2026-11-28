//! Pins the `not-matches` structured assertion over YAML and JSON: it reads
//! only the selected scalar (never comments or other fields), reports one
//! finding per failing scalar at the first match when the source holds the
//! decoded text verbatim and at the whole scalar otherwise, keeps YAML text
//! and JSON typed-scalar semantics and missing-path behavior, reports the
//! wrong kind, and rejects an invalid pattern before reading any file.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const PLACEHOLDER: &str =
    include_str!("../docs/examples/rules/structured-yaml-placeholder.rule.ts");

fn cli(args: &[&str], policy: &[u8], root: &Path) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rulecheck-evaluator"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run rulecheck");
    child.stdin.take().unwrap().write_all(policy).unwrap();
    child.wait_with_output().unwrap()
}

fn run(output: Output, code: i32) -> String {
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    if code == 2 { stderr } else { stdout }
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit(root: &Path) -> String {
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=Rulecheck Test",
            "-c",
            "user.email=rulecheck@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "not-matches fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    repo
}

fn policy(rules: &[Value]) -> Vec<u8> {
    json!({ "version": 1, "rules": rules })
        .to_string()
        .into_bytes()
}

fn rule(id: &str, format: &str, path: &str, segments: Value, assert: Value) -> Value {
    let fixture = if format == "json" { "a.json" } else { "a.yml" };
    json!({
        "id": id, "kind": "structured", "paths": [path],
        "structure": { "format": format, "path": segments, "assert": assert },
        "remediation": "Replace the placeholder.",
        "fixtures": [{ "path": fixture, "content": "{}\n", "expectAll": [] }]
    })
}

fn forbid(id: &str, format: &str, path: &str, segments: Value) -> Value {
    rule(
        id,
        format,
        path,
        segments,
        json!({ "kind": "not-matches", "pattern": "CHANGE_ME" }),
    )
}

/// Checks in the working tree and at the commit with `--all-matches` and
/// returns each finding as `path:line:column id <exact source range>`.
fn located(root: &Path, policy: &[u8], code: i32) -> Vec<String> {
    let sha = commit(root);
    let args = ["--all-matches", "--format", "json"];
    let working = run(cli(&[&["check"], &args[..]].concat(), policy, root), code);
    let committed = run(
        cli(
            &[&["check", "--commit", &sha], &args[..]].concat(),
            policy,
            root,
        ),
        code,
    );
    let mut parsed: Vec<Value> = [&working, &committed]
        .iter()
        .map(|output| {
            let mut value: Value = serde_json::from_str(output).unwrap();
            value.as_object_mut().unwrap().remove("source");
            value
        })
        .collect();
    assert_eq!(parsed[0], parsed[1]);
    let result = parsed.remove(0);
    result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            let path = finding["path"].as_str().unwrap();
            let text = fs::read_to_string(root.join(path)).unwrap();
            let start = finding["byteStart"].as_u64().unwrap() as usize;
            let end = finding["byteEnd"].as_u64().unwrap() as usize;
            format!(
                "{path}:{}:{} {} {:?}",
                finding["line"],
                finding["column"],
                finding["ruleId"].as_str().unwrap(),
                &text[start..end]
            )
        })
        .collect()
}

#[test]
fn cookbook_rule_passes_its_fixtures_and_matches_the_schema() {
    let repo = repo();
    let root = repo.path();
    write(
        root,
        ".rulecheck/rules/structured-yaml-placeholder.rule.ts",
        PLACEHOLDER,
    );
    let output = Command::new("node")
        .arg(Path::new(ROOT).join("tools/build.mjs"))
        .arg("--root")
        .arg(root)
        .output()
        .expect("run build; install Node.js and run npm ci");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let built = output.stdout;
    assert_eq!(
        run(cli(&["test", "--strict-fixtures"], &built, root), 0),
        "8 fixtures passed\nevery selected rule has a positive fixture\n"
    );
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let value: Value = serde_json::from_slice(&built).unwrap();
    assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
    assert_eq!(
        value["rules"][0]["structure"]["assert"],
        json!({ "kind": "not-matches", "pattern": "\\bCHANGE_ME\\b" })
    );
}

/// Only the selected values are read; each failing one is one finding at
/// the first match when the source holds it verbatim.
#[test]
fn yaml_values_report_the_first_provable_match() {
    let bytes = policy(&[forbid(
        "y/placeholder",
        "yaml",
        "c.yml",
        json!([{ "key": "services" }, { "each": "mapping" }, { "key": "url" }]),
    )]);
    let repo = repo();
    let root = repo.path();
    write(
        root,
        "c.yml",
        "\
# url: CHANGE_ME
services:
  plain:
    url: http://CHANGE_ME/x?CHANGE_ME # CHANGE_ME
    notes: CHANGE_ME
  clean:
    url: http://app/x # CHANGE_ME
    other: {url: CHANGE_ME}
  double:
    url: \"a\\tb/CHANGE_ME\"
  double-before:
    url: \"CHANGE_ME\\tb\"
  single:
    url: 'it''s CHANGE_ME'
  literal:
    url: |
      first line
        indented CHANGE_ME
  strip:
    url: |-
      CHANGE_ME
  indicated:
    url: |2
       leading CHANGE_ME
  folded:
    url: >
      first
      CHANGE_ME
  multiline:
    url: first
      CHANGE_ME
  multiline-first:
    url: CHANGE_ME
      later
  tagged:
    url: !!str CHANGE_ME
  mapping:
    url: {host: app}
  sequence:
    url: [app]
  missing:
    host: CHANGE_ME
",
    );
    assert_eq!(
        located(root, &bytes, 1),
        [
            // The first match only, not the second or the comment.
            "c.yml:4:17 y/placeholder \"CHANGE_ME\"",
            // An escape before the token: YAML escapes aren't mapped, so the
            // whole scalar. One before it is still provable.
            "c.yml:10:10 y/placeholder \"\\\"a\\\\tb/CHANGE_ME\\\"\"",
            "c.yml:12:11 y/placeholder \"CHANGE_ME\"",
            // '' decodes to one quote and keeps later text mapped.
            "c.yml:14:17 y/placeholder \"CHANGE_ME\"",
            // A literal block maps line by line, keeping extra indentation.
            "c.yml:18:18 y/placeholder \"CHANGE_ME\"",
            "c.yml:21:7 y/placeholder \"CHANGE_ME\"",
            // An explicit indentation indicator keeps more spaces.
            "c.yml:24:16 y/placeholder \"CHANGE_ME\"",
            // Folding changes the text: the whole scalar. Its range runs to
            // the next key's indentation.
            "c.yml:26:10 y/placeholder \">\\n      first\\n      CHANGE_ME\\n  \"",
            "c.yml:30:10 y/placeholder \"first\\n      CHANGE_ME\"",
            // Folding after the match leaves it provable.
            "c.yml:33:10 y/placeholder \"CHANGE_ME\"",
            // The tag isn't part of the text, so the whole scalar.
            "c.yml:36:10 y/placeholder \"!!str CHANGE_ME\"",
            // A mapping or a sequence is the wrong kind.
            "c.yml:38:10 y/placeholder \"{host: app\"",
            "c.yml:40:10 y/placeholder \"[app\"",
        ]
    );

    // Each document is checked; a clean file and a missing path pass.
    write(
        root,
        "c.yml",
        "services:\n  a:\n    url: http://app\n---\nother: CHANGE_ME\n",
    );
    assert_eq!(located(root, &bytes, 0), Vec::<String>::new());
}

/// JSON keeps types: only strings have text to match, the match maps across
/// escapes that come before it, and an escaped token is the whole string.
#[test]
fn json_values_keep_types_and_map_across_escapes() {
    let bytes = policy(&[forbid(
        "j/placeholder",
        "json",
        "c.json",
        json!([{ "key": "env" }, { "each": "mapping" }]),
    )]);
    let repo = repo();
    let root = repo.path();
    write(
        root,
        "c.json",
        r#"{
  "comment": "CHANGE_ME",
  "env": {
    "plain": "x CHANGE_ME CHANGE_ME",
    "escaped": "a\\b\"\u00e9\ud83d\ude00 ünï CHANGE_ME",
    "token": "\u0043HANGE_ME",
    "split": "CHANGE\u005fME",
    "number": 5,
    "boolean": true,
    "null": null,
    "object": { "v": "CHANGE_ME" },
    "array": ["CHANGE_ME"],
    "clean": "ok"
  }
}
"#,
    );
    assert_eq!(
        located(root, &bytes, 1),
        [
            "c.json:4:17 j/placeholder \"CHANGE_ME\"",
            "c.json:5:46 j/placeholder \"CHANGE_ME\"",
            "c.json:6:14 j/placeholder \"\\\"\\\\u0043HANGE_ME\\\"\"",
            // Both ends of this match are verbatim, so it is located even
            // though an escape lies between them.
            "c.json:7:15 j/placeholder \"CHANGE\\\\u005fME\"",
            "c.json:11:15 j/placeholder \"{ \\\"v\\\": \\\"CHANGE_ME\\\" }\"",
            "c.json:12:14 j/placeholder \"[\\\"CHANGE_ME\\\"]\"",
        ]
    );
}

/// A missing path reports nothing; a present rule on the same path is how a
/// rule requires the value.
#[test]
fn a_missing_value_needs_a_present_rule() {
    let segments = json!([{ "key": "database" }, { "key": "url" }]);
    let bytes = policy(&[
        forbid("p/forbid", "yaml", "c.yml", segments.clone()),
        rule(
            "p/required",
            "yaml",
            "c.yml",
            segments,
            json!({ "kind": "present" }),
        ),
    ]);
    let repo = repo();
    let root = repo.path();
    write(root, "c.yml", "database:\n  host: CHANGE_ME\n");
    assert_eq!(
        located(root, &bytes, 1),
        ["c.yml:2:3 p/required \"host: CHANGE_ME\""]
    );
    write(root, "c.yml", "database:\n  url: CHANGE_ME\n");
    assert_eq!(
        located(root, &bytes, 1),
        ["c.yml:2:8 p/forbid \"CHANGE_ME\""]
    );
}

/// The pattern compiles once when the policy loads: an invalid one exits 2
/// before any file is read, even one that can't be parsed.
#[test]
fn invalid_patterns_and_shapes_are_rejected_at_load() {
    let repo = repo();
    let root = repo.path();
    write(root, "c.yml", "a: [unclosed\n");
    commit(root);
    let segments = json!([{ "key": "a" }]);
    let invalid = rule(
        "x/bad",
        "yaml",
        "c.yml",
        segments.clone(),
        json!({ "kind": "not-matches", "pattern": "a[" }),
    );
    let invalid = policy(&[invalid]);
    for command in ["validate", "test", "check"] {
        let error = run(cli(&[command], &invalid, root), 2);
        assert!(
            error.contains("structure assert pattern \"a[\" is not a valid Rust regex"),
            "{error}"
        );
        assert!(!error.contains("cannot parse"), "{error}");
    }

    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    for assert in [
        json!({ "kind": "not-matches" }),
        json!({ "kind": "not-matches", "pattern": "" }),
        json!({ "kind": "not-matches", "pattern": "x", "value": "x" }),
        json!({ "kind": "not-matches", "pattern": 1 }),
    ] {
        let bad = policy(&[rule(
            "x/bad",
            "json",
            "c.json",
            segments.clone(),
            assert.clone(),
        )]);
        let value: Value = serde_json::from_slice(&bad).unwrap();
        assert!(
            !common::violations(&schema, &value).is_empty(),
            "the schema accepts {assert}"
        );
        run(cli(&["validate"], &bad, root), 2);
    }
}

/// The builder knows the new kind and its field.
#[test]
fn builder_checks_not_matches_fields() {
    let cases = [
        (
            r#"assert: { kind: "not-matches", pattern: "\\bCHANGE_ME\\b" }"#,
            r#"assert: { kind: "not-matches", value: "CHANGE_ME" }"#,
            "Unknown property value in the structure assert",
        ),
        (
            r#"assert: { kind: "not-matches", pattern: "\\bCHANGE_ME\\b" }"#,
            r#"assert: { kind: "not-match", pattern: "x" }"#,
            "\"matches\", \"not-matches\", \"exact-keys\"",
        ),
    ];
    for (from, to, message) in cases {
        assert!(PLACEHOLDER.contains(from), "{from}");
        let repo = repo();
        let root = repo.path();
        write(
            root,
            ".rulecheck/rules/r.rule.ts",
            &PLACEHOLDER.replace(from, to),
        );
        let output = Command::new("node")
            .arg(Path::new(ROOT).join("tools/build.mjs"))
            .arg("--root")
            .arg(root)
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(message), "{stderr}");
    }
}
