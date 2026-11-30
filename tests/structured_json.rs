//! Pins `structure.format: "json"`: the concrete check it unblocks (every
//! workspace package declares `"private": true` as a boolean), typed scalar
//! comparison that keeps missing, null, strings and booleans apart, decoded
//! keys and strings, exact locations that agree between working-tree and
//! exact-commit checks, and the inputs that cannot be judged (malformed JSON,
//! duplicate keys after decoding, other extensions, limits and the budget).
//! YAML comparison stays untyped: a boolean or null rule value is rejected.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const PRIVATE: &str = include_str!("../docs/examples/rules/structured-json.rule.ts");
const DECLARED: &str = include_str!("../docs/examples/rules/structured-json-present.rule.ts");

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
            "structured json fixture",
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

/// Builds `.rulecheck/rules` sources with the shipped builder.
fn built(root: &Path, rules: &[(&str, &str)]) -> Vec<u8> {
    for (name, source) in rules {
        write(root, &format!(".rulecheck/rules/{name}"), source);
    }
    let output = build(root);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    output.stdout
}

fn build(root: &Path) -> Output {
    Command::new("node")
        .arg(Path::new(ROOT).join("tools/build.mjs"))
        .arg("--root")
        .arg(root)
        .output()
        .expect("run build; install Node.js and run npm ci")
}

fn policy(rules: &[Value]) -> Vec<u8> {
    json!({ "version": 1, "rules": rules })
        .to_string()
        .into_bytes()
}

/// A JSON rule over `**/*.json` with one passing empty-object fixture.
fn rule(id: &str, path: Value, assert: Value) -> Value {
    json!({
        "id": id, "kind": "structured", "paths": ["**/*.json"],
        "structure": { "format": "json", "path": path, "assert": assert },
        "remediation": "Fix the manifest.",
        "fixtures": [{ "path": "a.json", "content": "{}\n", "expectAll": [] }]
    })
}

/// `(ruleId, path, line, column, byteStart, byteEnd)` for every finding.
fn findings(result: &str) -> Vec<(String, String, u64, u64, u64, u64)> {
    let result: Value = serde_json::from_str(result).unwrap();
    result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            (
                finding["ruleId"].as_str().unwrap().to_owned(),
                finding["path"].as_str().unwrap().to_owned(),
                finding["line"].as_u64().unwrap(),
                finding["column"].as_u64().unwrap(),
                finding["byteStart"].as_u64().unwrap(),
                finding["byteEnd"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// Runs `check` in the working tree and at `sha` with the same arguments
/// and asserts that both report the same exit code and output.
fn both_modes(root: &Path, policy: &[u8], sha: &str, extra: &[&str], code: i32) -> String {
    let mut tree = vec!["check"];
    tree.extend_from_slice(extra);
    let mut exact = vec!["check", "--commit", sha];
    exact.extend_from_slice(extra);
    let working = run(cli(&tree, policy, root), code);
    let committed = run(cli(&exact, policy, root), code);
    let comparable = |output: &str| match serde_json::from_str::<Value>(output) {
        Ok(mut value) => {
            value.as_object_mut().unwrap().remove("source");
            value.to_string()
        }
        Err(_) => output.to_owned(),
    };
    assert_eq!(comparable(&working), comparable(&committed));
    working
}

/// `line:column` of each finding in a one-file repository holding `content`.
fn located(rule: Value, content: &str) -> Vec<String> {
    let repo = repo();
    let root = repo.path();
    write(root, "pkg/package.json", content);
    let sha = commit(root);
    let bytes = policy(&[rule]);
    let output = cli(
        &["check", "--all-matches", "--format", "json"],
        &bytes,
        root,
    );
    let code = output.status.code().unwrap();
    assert!(code == 0 || code == 1, "{output:?}");
    let result = String::from_utf8(output.stdout).unwrap();
    both_modes(
        root,
        &bytes,
        &sha,
        &["--all-matches", "--format", "json"],
        code,
    );
    findings(&result)
        .into_iter()
        .map(|(_, _, line, column, ..)| format!("{line}:{column}"))
        .collect()
}

#[test]
fn cookbook_rules_pass_their_fixtures_and_match_the_schema() {
    let repo = repo();
    let policy = built(
        repo.path(),
        &[
            ("structured-json.rule.ts", PRIVATE),
            ("structured-json-present.rule.ts", DECLARED),
        ],
    );
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let value: Value = serde_json::from_slice(&policy).unwrap();
    assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
    assert_eq!(value["rules"][0]["structure"]["format"], "json");
    let output = run(cli(&["test"], &policy, repo.path()), 0);
    assert_eq!(output, "11 fixtures passed\n");
}

/// The concrete check: a package passes only with `"private": true`. The
/// string `"true"`, `false` and `null` fail the value rule and a missing
/// key fails the companion `present` rule, with the same locations and
/// byte ranges in the working tree and at the commit.
#[test]
fn private_packages_check_reports_the_same_findings_in_both_modes() {
    let repo = repo();
    let root = repo.path();
    let policy = built(
        root,
        &[
            ("structured-json.rule.ts", PRIVATE),
            ("structured-json-present.rule.ts", DECLARED),
        ],
    );
    write(
        root,
        "packages/ok/package.json",
        "{\n  \"name\": \"@acme/ok\",\n  \"private\": true\n}\n",
    );
    write(
        root,
        "packages/string/package.json",
        "{ \"name\": \"@acme/string\", \"private\": \"true\" }\n",
    );
    write(root, "packages/false/package.json", "{\"private\":false}\n");
    write(root, "packages/null/package.json", "{\"private\":null}\n");
    write(
        root,
        "packages/missing/package.json",
        "{\"name\":\"@acme/missing\"}\n",
    );
    // Out of scope: not a workspace package manifest.
    write(root, "package.json", "{\"private\":\"no\"}\n");
    write(root, "packages/ok/data.json", "{\"private\":\"no\"}\n");
    let sha = commit(root);

    let text = both_modes(root, &policy, &sha, &[], 1);
    assert_eq!(
        text,
        "packages/false/package.json:1:12: [packages/private-true] Set \"private\": true, a boolean, in the package manifest.\n\
         packages/missing/package.json:1:1: [packages/private-declared] Add \"private\": true to the package manifest.\n\
         packages/null/package.json:1:12: [packages/private-true] Set \"private\": true, a boolean, in the package manifest.\n\
         packages/string/package.json:1:38: [packages/private-true] Set \"private\": true, a boolean, in the package manifest.\n"
    );
    let result = both_modes(root, &policy, &sha, &["--format", "json"], 1);
    assert_eq!(
        findings(&result),
        [
            (
                "packages/private-true",
                "packages/false/package.json",
                1,
                12,
                11,
                16
            ),
            (
                "packages/private-declared",
                "packages/missing/package.json",
                1,
                1,
                0,
                24
            ),
            (
                "packages/private-true",
                "packages/null/package.json",
                1,
                12,
                11,
                15
            ),
            (
                "packages/private-true",
                "packages/string/package.json",
                1,
                38,
                37,
                43
            ),
        ]
        .map(|(rule, path, line, column, start, end)| (
            rule.to_owned(),
            path.to_owned(),
            line,
            column,
            start,
            end
        ))
    );

    // Fixing the manifests makes the check clean.
    for name in ["string", "false", "null", "missing"] {
        write(
            root,
            &format!("packages/{name}/package.json"),
            "{\"private\":true}\n",
        );
    }
    let sha = commit(root);
    assert_eq!(both_modes(root, &policy, &sha, &[], 0), "");
}

/// Missing, null, strings and booleans stay distinct in every assertion.
#[test]
fn json_scalars_compare_by_type() {
    let path = json!([{ "key": "v" }]);
    let cases: &[(Value, &str, &[&str])] = &[
        // equals: only the same type and value.
        (
            json!({ "kind": "equals", "value": null }),
            r#"{"v":null}"#,
            &[],
        ),
        (
            json!({ "kind": "equals", "value": null }),
            r#"{"v":"null"}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "equals", "value": "null" }),
            r#"{"v":null}"#,
            &["1:6"],
        ),
        (json!({ "kind": "equals", "value": null }), r#"{}"#, &[]),
        (
            json!({ "kind": "equals", "value": false }),
            r#"{"v":false}"#,
            &[],
        ),
        (
            json!({ "kind": "equals", "value": false }),
            r#"{"v":"false"}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "equals", "value": false }),
            r#"{"v":null}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "equals", "value": false }),
            r#"{"v":true}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "equals", "value": "true" }),
            r#"{"v":"true"}"#,
            &[],
        ),
        (
            json!({ "kind": "equals", "value": "true" }),
            r#"{"v":true}"#,
            &["1:6"],
        ),
        (json!({ "kind": "equals", "value": "" }), r#"{"v":""}"#, &[]),
        (
            json!({ "kind": "equals", "value": "" }),
            r#"{"v":null}"#,
            &["1:6"],
        ),
        // No numeric coercion: a number equals no rule value.
        (
            json!({ "kind": "equals", "value": "1" }),
            r#"{"v":1}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "not-equals", "value": "1" }),
            r#"{"v":1}"#,
            &[],
        ),
        // not-equals: reports only the same type and value.
        (
            json!({ "kind": "not-equals", "value": true }),
            r#"{"v":true}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "not-equals", "value": true }),
            r#"{"v":"true"}"#,
            &[],
        ),
        (
            json!({ "kind": "not-equals", "value": null }),
            r#"{"v":null}"#,
            &["1:6"],
        ),
        (json!({ "kind": "not-equals", "value": null }), r#"{}"#, &[]),
        // present and absent see a null value as a key that is there.
        (json!({ "kind": "present" }), r#"{"v":null}"#, &[]),
        (json!({ "kind": "present" }), r#"{"w":1}"#, &["1:1"]),
        (json!({ "kind": "absent" }), r#"{"v":null}"#, &["1:2"]),
        (json!({ "kind": "absent" }), r#"{}"#, &[]),
        // matches tests strings only.
        (
            json!({ "kind": "matches", "pattern": "^true$" }),
            r#"{"v":"true"}"#,
            &[],
        ),
        (
            json!({ "kind": "matches", "pattern": "^true$" }),
            r#"{"v":true}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "matches", "pattern": "^1$" }),
            r#"{"v":1}"#,
            &["1:6"],
        ),
        (
            json!({ "kind": "matches", "pattern": "null" }),
            r#"{"v":null}"#,
            &["1:6"],
        ),
        // contains compares items by type too.
        (
            json!({ "kind": "contains", "value": true }),
            r#"{"v":["true",1,true]}"#,
            &[],
        ),
        (
            json!({ "kind": "contains", "value": true }),
            r#"{"v":["true"]}"#,
            &["1:2"],
        ),
        (
            json!({ "kind": "contains", "value": "true" }),
            r#"{"v":[true]}"#,
            &["1:2"],
        ),
        (
            json!({ "kind": "contains", "value": null }),
            r#"{"v":[null]}"#,
            &[],
        ),
    ];
    for (assert, content, expected) in cases {
        let rule = rule("a/typed", path.clone(), assert.clone());
        assert_eq!(&located(rule, content), expected, "{assert} on {content}");
    }

    // A typed where filter keeps only entries of that type.
    let filtered = |equals: Value| {
        rule(
            "a/where",
            json!([{ "key": "deps" }, { "each": "sequence", "where": { "key": "dev", "equals": equals } }]),
            json!({ "kind": "has-key", "key": "version" }),
        )
    };
    let deps = "{\"deps\":[\n{\"dev\":true},\n{\"dev\":\"true\"},\n{\"dev\":null},\n{}\n]}";
    assert_eq!(located(filtered(json!(true)), deps), ["2:1"]);
    assert_eq!(located(filtered(json!("true")), deps), ["3:1"]);
    assert_eq!(located(filtered(json!(null)), deps), ["4:1"]);
    let matching = rule(
        "a/where",
        json!([{ "key": "deps" }, { "each": "sequence", "where": { "key": "dev", "matches": "true" } }]),
        json!({ "kind": "has-key", "key": "version" }),
    );
    assert_eq!(located(matching, deps), ["3:1"]);

    // Keys are strings, and `<<` is an ordinary JSON key.
    let keys = rule(
        "a/keys",
        json!([]),
        json!({ "kind": "exact-keys", "keys": ["<<", "1"] }),
    );
    assert_eq!(
        located(keys.clone(), r#"{"<<":{},"1":2}"#),
        Vec::<String>::new()
    );
    assert_eq!(located(keys, r#"{"<<":{},"2":1}"#), ["1:1", "1:10"]);
}

/// Keys and strings compare after decoding escapes, and locations count
/// lines and Unicode scalars while byte ranges count bytes, quotes included.
#[test]
fn escaped_keys_and_unicode_are_decoded_and_located() {
    let cases: &[(Value, Value, &str, &[&str])] = &[
        (
            json!([{ "key": "ab" }]),
            json!({ "kind": "equals", "value": "ü/😀\"" }),
            "{\"a\\u0062\": \"\\u00fc\\/\\ud83d\\ude00\\\"\"}",
            &[],
        ),
        (
            json!([{ "key": "naïve" }]),
            json!({ "kind": "absent" }),
            "{\"ünï\": 1,\n \"na\\u00efve\": 2}",
            &["2:2"],
        ),
        (
            json!([{ "key": "😀" }]),
            json!({ "kind": "equals", "value": "x" }),
            "{\"émoji\": \"é\", \"😀\": \"y\"}",
            &["1:21"],
        ),
        (
            json!([{ "key": "a" }, { "each": "sequence" }]),
            json!({ "kind": "matches", "pattern": "^[a-z]+$" }),
            "{\"a\": [\"ok\",\r\n  \"Ünicode\", \"\\u0041\"]}",
            &["2:3", "2:14"],
        ),
    ];
    for (path, assert, content, expected) in cases {
        let rule = rule("a/decoded", path.clone(), assert.clone());
        assert_eq!(&located(rule, content), expected, "{assert} on {content}");
    }

    // Byte ranges: the string node spans its quotes, and a container spans
    // its brackets.
    let repo = repo();
    let root = repo.path();
    write(root, "pkg/package.json", "{\"é\": {\"k\": \"ü\"}}");
    let sha = commit(root);
    let bytes = policy(&[
        rule(
            "a/value",
            json!([{ "key": "é" }, { "key": "k" }]),
            json!({ "kind": "equals", "value": "x" }),
        ),
        rule(
            "b/object",
            json!([{ "key": "é" }]),
            json!({ "kind": "equals", "value": "x" }),
        ),
    ]);
    let result = both_modes(root, &bytes, &sha, &["--format", "json"], 1);
    assert_eq!(
        findings(&result),
        [("b/object", 1, 7, 7, 18), ("a/value", 1, 13, 13, 17)].map(
            |(rule, line, column, start, end)| (
                rule.to_owned(),
                "pkg/package.json".to_owned(),
                line,
                column,
                start,
                end
            )
        )
    );
}

/// A file that is not strict JSON, or has a duplicate key after decoding,
/// cannot be judged in either mode and names its position.
#[test]
fn unjudgeable_json_fails_closed() {
    let deep = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let many = format!("[{}0]", "0,".repeat(200_000));
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "dup.json",
            "{\"a\":1,\n \"a\":2}".into(),
            "duplicate JSON key \"a\" at 2:2",
        ),
        (
            "escaped-dup.json",
            "{\"ab\":1, \"a\\u0062\":2}".into(),
            "duplicate JSON key \"ab\" at 1:10",
        ),
        (
            "nested-dup.json",
            "{\"x\": [{\"ü\":1, \"\\u00fc\":2}]}".into(),
            "duplicate JSON key \"ü\" at 1:16",
        ),
        (
            "trailing-comma.json",
            "{\"a\":1,}".into(),
            "cannot parse as JSON near 1:8: key must be a string",
        ),
        (
            "comment.json",
            "{\"a\":1} // c\n".into(),
            "cannot parse as JSON near 1:9: trailing characters",
        ),
        (
            "block-comment.json",
            "/* c */ {}".into(),
            "cannot parse as JSON near 1:1: expected value",
        ),
        (
            "bom.json",
            "\u{feff}{}".into(),
            "cannot parse as JSON near 1:1: expected value",
        ),
        (
            "empty.json",
            "".into(),
            "cannot parse as JSON near 1:1: EOF while parsing a value",
        ),
        (
            "blank.json",
            "  \n".into(),
            "cannot parse as JSON near 2:1: EOF while parsing a value",
        ),
        (
            "single-quote.json",
            "{'a':1}".into(),
            "cannot parse as JSON near 1:2: key must be a string",
        ),
        (
            "unquoted.json",
            "{a:1}".into(),
            "cannot parse as JSON near 1:2: key must be a string",
        ),
        (
            "leading-zero.json",
            "[01]".into(),
            "cannot parse as JSON near 1:3: invalid number",
        ),
        (
            "nan.json",
            "[NaN]".into(),
            "cannot parse as JSON near 1:2: expected value",
        ),
        (
            "two-values.json",
            "{}\n{}\n".into(),
            "cannot parse as JSON near 2:1: trailing characters",
        ),
        (
            "unterminated.json",
            "{\"a\": \"x".into(),
            "cannot parse as JSON near 1:8: EOF while parsing a string",
        ),
        (
            "control.json",
            "[\"a\tb\"]".into(),
            "cannot parse as JSON near 1:3: control character",
        ),
        (
            "bad-escape.json",
            "[\"\\x\"]".into(),
            "cannot parse as JSON near 1:4: invalid escape",
        ),
        (
            "multibyte.json",
            "{\"é\": tru}".into(),
            "cannot parse as JSON near 1:10: expected ident",
        ),
        (
            "surrogate.json",
            "{\"a\": [1, \"\\ud800\"]}".into(),
            "cannot decode the JSON string at 1:11:",
        ),
        (
            "deep.json",
            deep(129),
            "the JSON file nests deeper than 128 levels",
        ),
        (
            "many.json",
            many,
            "the JSON file has more than 200000 nodes",
        ),
        (
            "config.jsonc",
            "{}".into(),
            "structured json rules apply to .json files",
        ),
        (
            "config.JSON",
            "{}".into(),
            "structured json rules apply to .json files",
        ),
        (
            "config.yml",
            "a: 1\n".into(),
            "structured json rules apply to .json files",
        ),
    ];
    for (path, content, message) in cases {
        let mut rule = rule(
            "a/json",
            json!([{ "key": "a" }]),
            json!({ "kind": "present" }),
        );
        rule["paths"] = json!([path]);
        let bytes = policy(&[rule]);
        let repo = repo();
        let root = repo.path();
        write(root, path, &content);
        let sha = commit(root);
        let error = both_modes(root, &bytes, &sha, &[], 2);
        assert!(
            error.contains(&format!("[a/json] {path}: ")) && error.contains(message),
            "{path}: {error}"
        );
    }

    // 128 levels are within the limit.
    let mut rule = rule(
        "a/json",
        json!([{ "index": 0 }]),
        json!({ "kind": "present" }),
    );
    rule["paths"] = json!(["ok.json"]);
    let repo = repo();
    let root = repo.path();
    write(root, "ok.json", &deep(128));
    let sha = commit(root);
    both_modes(root, &policy(&[rule]), &sha, &[], 0);
}

/// A file over the per-file limit and a scan over the text budget are not
/// clean results.
#[test]
fn file_limit_and_text_budget_fail_closed() {
    let padded = |size: usize| {
        let mut content = String::from("{\"private\": true, \"pad\": \"");
        content.push_str(&"x".repeat(size - content.len() - 3));
        content.push_str("\"}\n");
        assert_eq!(content.len(), size);
        content
    };
    let repo = repo();
    let root = repo.path();
    let policy = built(root, &[("structured-json.rule.ts", PRIVATE)]);
    write(root, "packages/a/package.json", &padded(600 * 1024));
    write(root, "packages/b/package.json", &padded(600 * 1024));
    let sha = commit(root);
    // Each file fits the default budget and is clean.
    both_modes(root, &policy, &sha, &[], 0);
    let stopped = both_modes(root, &policy, &sha, &["--text-budget", "1"], 2);
    assert!(
        stopped.contains("[packages/private-true] not evaluated on every file in scope")
            && stopped.contains("rulecheck: scan stopped at packages/b/package.json"),
        "{stopped}"
    );

    write(root, "packages/c/package.json", &padded(1024 * 1024 + 1));
    let sha = commit(root);
    // The two modes name their source differently but both refuse the file.
    for args in [vec!["check"], vec!["check", "--commit", &sha]] {
        let error = run(cli(&args, &policy, root), 2);
        assert!(
            error.contains("[packages/private-true] packages/c/package.json: cannot read")
                && error.contains("input exceeds 1048576 bytes"),
            "{error}"
        );
    }
}

/// A minified 1 MiB file and a deeply nested one are judged in one pass.
#[test]
fn large_and_nested_files_are_judged_in_bounded_time() {
    let mut big = String::from("{\"packages\":[");
    let mut count = 0;
    while big.len() < 1000 * 1024 {
        if count > 0 {
            big.push(',');
        }
        let private = if count % 2 == 0 { "true" } else { "\"true\"" };
        big.push_str(&format!(
            "{{\"name\":\"pkg-{count}\",\"private\":{private},\"deps\":[\"a\",\"b\"]}}"
        ));
        count += 1;
    }
    big.push_str("]}");
    let nested = format!(
        "{}{}",
        "{\"k\":".repeat(127),
        "{}".to_owned() + &"}".repeat(127)
    );
    let mut each = rule(
        "a/private",
        json!([{ "key": "packages" }, { "each": "sequence" }, { "key": "private" }]),
        json!({ "kind": "equals", "value": true }),
    );
    each["paths"] = json!(["big.json"]);
    let mut deep = rule(
        "b/deep",
        json!([{ "key": "k" }]),
        json!({ "kind": "present" }),
    );
    deep["paths"] = json!(["nested.json"]);
    let repo = repo();
    let root = repo.path();
    write(root, "big.json", &big);
    write(root, "nested.json", &nested);
    let sha = commit(root);
    let started = Instant::now();
    let all = both_modes(root, &policy(&[each, deep]), &sha, &["--all-matches"], 1);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(all.lines().count(), count / 2);
}

/// Typed values belong to JSON: the schema, loader and builder reject them
/// for YAML, whose scalars stay untyped text, and reject other value types.
#[test]
fn typed_values_are_json_only() {
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let yaml = |assert: Value, path: Value| {
        json!({
            "id": "a/yaml", "kind": "structured", "paths": ["**/*.yml"],
            "structure": { "format": "yaml", "path": path, "assert": assert },
            "remediation": "Fix it.",
            "fixtures": [{ "path": "a.yml", "content": "{}\n", "expectAll": [] }]
        })
    };
    let key = json!([{ "key": "v" }]);
    let rejected = [
        (
            yaml(json!({ "kind": "equals", "value": true }), key.clone()),
            "structure assert value true needs format: \"json\"; YAML scalars compare by text, so write \"true\"",
        ),
        (
            yaml(json!({ "kind": "contains", "value": null }), key.clone()),
            "structure assert value null needs format: \"json\"",
        ),
        (
            yaml(
                json!({ "kind": "present" }),
                json!([{ "each": "sequence", "where": { "key": "k", "equals": false } }]),
            ),
            "structure path where equals false needs format: \"json\"",
        ),
        (
            rule(
                "a/json",
                key.clone(),
                json!({ "kind": "equals", "value": 1 }),
            ),
            "structure assert value must be a string, or with format: \"json\" a boolean or null",
        ),
        (
            rule(
                "a/json",
                key.clone(),
                json!({ "kind": "not-equals", "value": ["x"] }),
            ),
            "must be a string, or with format: \"json\" a boolean or null",
        ),
        (
            rule(
                "a/json",
                key.clone(),
                json!({ "kind": "has-key", "key": true }),
            ),
            "invalid type",
        ),
    ];
    for (rule, message) in rejected {
        let bytes = policy(std::slice::from_ref(&rule));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_ne!(
            common::violations(&schema, &value),
            Vec::<String>::new(),
            "schema accepts {rule}"
        );
        let error = run(cli(&["validate"], &bytes, Path::new(ROOT)), 2);
        assert!(error.contains(message), "{rule}: {error}");
    }

    // Control characters are a loader check, as for YAML values.
    let control = rule(
        "a/json",
        key.clone(),
        json!({ "kind": "equals", "value": "a\u{1}" }),
    );
    let error = run(cli(&["validate"], &policy(&[control]), Path::new(ROOT)), 2);
    assert!(
        error.contains("at most 1024 bytes without control characters"),
        "{error}"
    );

    // A YAML extract keeps string-only where filters.
    let extract = json!({
        "id": "a/extract", "kind": "consistency", "paths": ["**"],
        "consistency": {
            "form": "subset",
            "left": { "name": "l", "paths": ["a/*.yml"], "extract": {
                "from": "yaml", "take": "value",
                "path": [{ "each": "sequence", "where": { "key": "k", "equals": true } }]
            } },
            "right": { "name": "r", "paths": ["b/*.yml"], "extract": "x(y)" }
        },
        "remediation": "Fix it.",
        "fixtures": []
    });
    let consistency = |extract: &Value| {
        let value: Value = serde_json::from_slice(&policy(std::slice::from_ref(extract))).unwrap();
        common::violations(&schema, &value)
            .into_iter()
            .filter(|error| error.starts_with("$.rules[0].consistency"))
            .collect::<Vec<_>>()
    };
    assert_ne!(consistency(&extract), Vec::<String>::new());
    let mut text = extract.clone();
    text["consistency"]["left"]["extract"]["path"][0]["where"]["equals"] = json!("true");
    assert_eq!(consistency(&text), Vec::<String>::new());
    let bytes = policy(&[extract]);
    let error = run(cli(&["validate"], &bytes, Path::new(ROOT)), 2);
    assert!(error.contains("where equals true needs format"), "{error}");

    // Typed JSON values and the same string values for YAML are accepted.
    let accepted = [
        rule(
            "a/json",
            key.clone(),
            json!({ "kind": "equals", "value": true }),
        ),
        rule(
            "b/json",
            key.clone(),
            json!({ "kind": "not-equals", "value": null }),
        ),
        rule(
            "c/json",
            key.clone(),
            json!({ "kind": "contains", "value": false }),
        ),
        rule(
            "d/json",
            json!([{ "each": "sequence", "where": { "key": "k", "equals": null } }]),
            json!({ "kind": "present" }),
        ),
        yaml(json!({ "kind": "equals", "value": "true" }), key.clone()),
    ];
    let bytes = policy(&accepted);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
    run(cli(&["validate"], &bytes, Path::new(ROOT)), 0);
}

/// The builder points at a typed value that YAML cannot take.
#[test]
fn builder_reports_json_mistakes_at_their_source() {
    let cases = [
        (
            "format: \"json\"",
            "format: \"toml\"",
            "structure format must be \"yaml\", \"json\" or \"hcl\"",
        ),
        (
            "format: \"json\"",
            "format: \"yaml\"",
            "structure assert value must be a string",
        ),
        (
            "value: true",
            "value: 1",
            "structure assert value must be a string, boolean or null",
        ),
    ];
    for (from, to, message) in cases {
        let repo = repo();
        let root = repo.path();
        let source = PRIVATE.replacen(from, to, 1);
        assert_ne!(source, PRIVATE, "{from}");
        write(root, ".rulecheck/rules/private.rule.ts", &source);
        let output = build(root);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(message), "{to}: {stderr}");
        assert!(
            stderr.contains(".rulecheck/rules/private.rule.ts:"),
            "{stderr}"
        );
    }

    // A typed where filter is accepted for JSON and rejected for YAML.
    let filter = PRIVATE.replacen(
        "path: [{ key: \"private\" }],",
        "path: [{ each: \"mapping\", where: { key: \"k\", equals: null } }],",
        1,
    );
    assert_ne!(filter, PRIVATE);
    let repo = repo();
    write(repo.path(), ".rulecheck/rules/private.rule.ts", &filter);
    assert_eq!(build(repo.path()).status.code(), Some(0));
    let yaml = filter
        .replacen("format: \"json\"", "format: \"yaml\"", 1)
        .replacen("value: true", "value: \"true\"", 1);
    write(repo.path(), ".rulecheck/rules/private.rule.ts", &yaml);
    let output = build(repo.path());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("structure path 1 where equals must be a string"),
        "{stderr}"
    );
}

#[test]
fn malformed_files_preserve_independent_findings_without_using_baselines() {
    let repo = repo();
    let root = repo.path();
    let config = rule(
        "config/require-enabled",
        json!([{ "key": "enabled" }]),
        json!({ "kind": "equals", "value": true }),
    );
    let policy = policy(&[config]);
    write(root, "a.json", "{\"enabled\":false}\n");
    write(root, "b.json", "{\"enabled\":true}\n");
    write(root, "z.json", "{\"enabled\":false}\n");
    let base = commit(root);

    let rendered = cli(&["baseline"], &policy, root);
    assert!(rendered.status.success(), "{rendered:?}");
    // Record the baseline before introducing the unjudgeable file.
    write(root, "b.json", "{\"enabled\":\n");
    write(root, "z.json", "{\"enabled\":false,\"note\":1}\n");
    let sha = commit(root);
    fs::write(root.join("baseline.json"), &rendered.stdout).unwrap();

    let schema: Value = serde_json::from_str(include_str!("../schema/result-v1.json")).unwrap();
    let changed = cli(
        &[
            "check",
            "--commit",
            &sha,
            "--changed-since",
            &base,
            "--format",
            "json",
        ],
        &policy,
        root,
    );
    assert_eq!(changed.status.code(), Some(2), "{changed:?}");
    let filtered: Value = serde_json::from_slice(&changed.stdout).unwrap();
    assert!(common::violations(&schema, &filtered).is_empty());
    assert_eq!(filtered["source"]["changedSince"], base);
    assert_eq!(filtered["partial"]["reason"], "evaluation-error");
    let findings = filtered["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["path"], "z.json");

    for mode in [vec![], vec!["--commit", sha.as_str()]] {
        let args = [vec!["check", "--format", "json"], mode.clone()].concat();
        let result = cli(&args, &policy, root);
        assert_eq!(result.status.code(), Some(2), "{result:?}");
        let json: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(json["outcome"], "error");
        assert_eq!(json["partial"]["reason"], "evaluation-error");
        assert_eq!(
            json["partial"]["unevaluatedRuleIds"],
            json!(["config/require-enabled"])
        );
        assert_eq!(json["findings"][0]["path"], "a.json");
        assert_eq!(json["findings"][1]["path"], "z.json");
        assert_eq!(json["findings"].as_array().unwrap().len(), 2);
        assert_eq!(json["diagnostics"][0]["ruleId"], "config/require-enabled");
        assert!(
            json["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains("b.json")
        );
        assert!(common::violations(&schema, &json).is_empty());

        let human = cli(&[vec!["check"], mode].concat(), &policy, root);
        assert_eq!(human.status.code(), Some(2), "{human:?}");
        let human = String::from_utf8(human.stdout).unwrap();
        assert!(human.contains("a.json:") && human.contains("z.json:"));
    }

    let checked = cli(
        &["check", "--baseline", "baseline.json", "--format", "json"],
        &policy,
        root,
    );
    assert_eq!(checked.status.code(), Some(2));
    let checked: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert!(checked.get("baseline").is_none());
    assert_eq!(checked["findings"].as_array().unwrap().len(), 2);

    let write = cli(
        &["baseline", "--baseline", "baseline.json", "--write"],
        &policy,
        root,
    );
    assert_eq!(write.status.code(), Some(2));
    assert!(write.stdout.is_empty());
    assert_eq!(
        fs::read(root.join("baseline.json")).unwrap(),
        rendered.stdout
    );
}

#[test]
fn key_template_compares_nested_values_and_cannot_silently_skip_when_required() {
    let repo = repo();
    let root = repo.path();
    let source = r#"
import { defineRule } from "@pmdroid/rulecheck";
export default defineRule({
  id: "pkg/export-types", kind: "structured", paths: ["**/*.json"],
  structure: {
    format: "json", path: [{ key: "exports" }, { each: "mapping" }],
    assert: { kind: "equals-key-template", keyPattern: "^\\./(?P<name>[a-z]+)$",
      valueTemplate: "./dist/{name}/index.d.ts", valuePath: [{key: "types"}], requireMatch: true }
  },
  remediation: "Use the matching export's types.",
  fixtures: [{ path: "a.json", content: '{"exports":{"./search":{"types":"./dist/search/index.d.ts"}}}', expect: null }],
});
"#;
    let compiled = built(root, &[("nested.rule.ts", source)]);
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let value: Value = serde_json::from_slice(&compiled).unwrap();
    assert!(common::violations(&schema, &value).is_empty());
    assert!(run(cli(&["test"], &compiled, root), 0).contains("1 fixtures passed"));
    write(root, "a.json", "{}");
    git(root, &["add", "a.json"]);
    for (contents, code, marker) in [
        (
            r#"{"exports":{"./search":{"types":"./dist/search/index.d.ts"}}}"#,
            0,
            "",
        ),
        (
            r#"{"exports":{"./search":{"types":"./dist/other/index.d.ts"}}}"#,
            1,
            "\"./dist/other/index.d.ts\"",
        ),
        (r#"{"exports":{"./search":{"types":null}}}"#, 1, "null"),
        (
            r#"{"exports":{"./search":{"default":"./dist/search/index.js"}}}"#,
            1,
            r#"{"default":"./dist/search/index.js"}"#,
        ),
        (
            r#"{"exports":{"package":{"types":"./index.d.ts"}}}"#,
            1,
            r#"{"types":"./index.d.ts"}"#,
        ),
    ] {
        write(root, "a.json", contents);
        let out = run(cli(&["check", "--format", "json"], &compiled, root), code);
        let violations = findings(&out);
        assert_eq!(violations.len(), code as usize, "{out}");
        if let Some((_, _, _, _, start, end)) = violations.first() {
            assert_eq!(&contents[*start as usize..*end as usize], marker);
        }
        if contents.contains("package") {
            assert!(out.contains("No selected key matched keyPattern."));
        }
    }
}
