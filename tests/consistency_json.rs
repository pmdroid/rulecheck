//! Consistency scopes that extract from strict JSON (`from: "json"`): key
//! membership in a JSON mapping, the cross-format value policy (values compare
//! as text, JSON booleans, null and numbers are never turned into text),
//! escaped and duplicate keys, malformed input, limits, and the same result in
//! a working-tree check and an exact-commit check.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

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

/// Checks the exit code and returns (stdout, stderr).
fn run(output: Output, code: i32) -> (String, String) {
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    (stdout, common::without_rule_status(&stderr))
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
            "--allow-empty",
            "-qm",
            "JSON consistency fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    for (path, content) in files {
        write(repo.path(), path, content);
    }
    repo
}

fn policy(rule: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({ "version": 1, "rules": [rule] })).unwrap()
}

fn schema() -> Value {
    serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap()
}

/// Runs the human and JSON checks in both modes and asserts they agree.
/// Returns the human stdout and stderr and the JSON findings.
fn both_modes(root: &Path, policy: &[u8], code: i32) -> (String, String, Value) {
    let sha = commit(root);
    let tree = run(cli(&["check"], policy, root), code);
    let exact = run(cli(&["check", "--commit", &sha], policy, root), code);
    assert_eq!(tree, exact, "working tree and commit differ");
    let json_tree = run(cli(&["check", "--format", "json"], policy, root), code).0;
    let json_exact = run(
        cli(
            &["check", "--format", "json", "--commit", &sha],
            policy,
            root,
        ),
        code,
    )
    .0;
    let mut tree_doc: Value = serde_json::from_str(&json_tree).unwrap();
    let exact_doc: Value = serde_json::from_str(&json_exact).unwrap();
    let schema: Value = serde_json::from_str(include_str!("../schema/result-v1.json")).unwrap();
    assert_eq!(common::violations(&schema, &tree_doc), Vec::<String>::new());
    assert_eq!(tree_doc["findings"], exact_doc["findings"]);
    assert_eq!(tree_doc["diagnostics"], exact_doc["diagnostics"]);
    (tree.0, tree.1, tree_doc["findings"].take())
}

/// Every service definition must have a key under `services` in the JSON
/// registry; extra registry keys are allowed.
fn services() -> Value {
    json!({
        "id": "services/registered",
        "kind": "consistency",
        "paths": ["services/*/service.yml", "config/*.json", "config/*.jsonc"],
        "consistency": {
            "form": "subset",
            "left": {
                "name": "defined",
                "paths": ["services/*/service.yml"],
                "extract": { "from": "path", "pattern": "^services/([^/]+)/service\\.yml$" }
            },
            "right": {
                "name": "registry",
                "paths": ["config/services.json"],
                "extract": { "from": "json", "path": [{ "key": "services" }, { "each": "mapping" }], "take": "key" }
            }
        },
        "remediation": "Register the service in config/services.json.",
        "fixtures": [
            {
                "files": [
                    { "path": "services/a/service.yml" },
                    { "path": "config/services.json", "content": "{\"services\": {\"a\": {}, \"extra\": {}}}" }
                ],
                "expectFindings": []
            },
            {
                "files": [
                    { "path": "services/a/service.yml" },
                    { "path": "config/services.json", "content": "{\"services\": {}}" }
                ],
                "expectFindings": [{ "path": "services/a/service.yml", "line": 1, "column": 1 }]
            }
        ]
    })
}

/// A placeholder fixture for rules that `check` runs but `test` never does.
fn placeholder() -> Value {
    json!([{ "files": [{ "path": "x.json", "content": "{}" }], "expectFindings": [] }])
}

fn with_right(extract: Value) -> Value {
    let mut rule = services();
    rule["consistency"]["right"]["extract"] = extract;
    rule["fixtures"] = placeholder();
    rule
}

const MISSING_B: &str = "services/b/service.yml:1:1: [services/registered] \"b\" is in defined but not in registry. Register the service in config/services.json.\n";

#[test]
fn json_extracts_match_the_schema_and_pass_strict_fixtures() {
    let schema = schema();
    let mut by_value = services();
    by_value["consistency"]["right"]["extract"] = json!({
        "from": "json",
        "path": [{ "key": "services" }, { "each": "sequence", "where": { "key": "enabled", "equals": true } }, { "key": "name" }],
        "take": "value"
    });
    by_value["fixtures"] = json!([{
        "files": [
            { "path": "services/a/service.yml" },
            { "path": "config/services.json", "content": "{\"services\": [{\"name\": \"a\", \"enabled\": true}]}" }
        ],
        "expectFindings": []
    }, {
        // The string "true" is not the boolean true, so the entry is dropped.
        "files": [
            { "path": "services/a/service.yml" },
            { "path": "config/services.json", "content": "{\"services\": [{\"name\": \"a\", \"enabled\": \"true\"}]}" }
        ],
        "expectFindings": [{ "path": "services/a/service.yml", "line": 1, "column": 1 }]
    }]);
    let mut same = services();
    same["consistency"]["form"] = json!("same-values");
    same["fixtures"] = json!([{
        "files": [
            { "path": "services/a/service.yml" },
            { "path": "config/services.json", "content": "{\"services\": {\"a\": {}}}" }
        ],
        "expectFindings": []
    }, {
        // same-values also reports the extra key, at the key.
        "files": [
            { "path": "services/a/service.yml" },
            { "path": "config/services.json", "content": "{\"services\": {\"a\": {}, \"b\": {}}}" }
        ],
        "expectFindings": [{ "path": "config/services.json", "line": 1, "column": 24 }]
    }]);
    // path-exists takes JSON string values as references.
    let exists = json!({
        "id": "pkg/exports-exist",
        "kind": "consistency",
        "paths": ["pkg/**"],
        "consistency": {
            "form": "path-exists",
            "source": {
                "name": "exports",
                "paths": ["pkg/package.json"],
                "extract": { "from": "json", "path": [{ "key": "exports" }, { "each": "mapping" }], "take": "value" }
            },
            "base": "file"
        },
        "remediation": "Point every export at a file.",
        "fixtures": [{
            "files": [
                { "path": "pkg/package.json", "content": "{\"exports\": {\"./a\": \"./src/a.js\", \"./b\": \"./src/b.js\"}}" },
                { "path": "pkg/src/a.js" }
            ],
            "expectFindings": [{ "path": "pkg/package.json", "line": 1, "column": 42 }]
        }]
    });
    for rule in [services(), by_value, same, exists] {
        let bytes = policy(&rule);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
        let root = Path::new(ROOT);
        assert_eq!(run(cli(&["validate"], &bytes, root), 0).0, "");
        let fixtures = rule["fixtures"].as_array().unwrap().len();
        let stdout = run(cli(&["test", "--strict-fixtures"], &bytes, root), 0).0;
        assert!(
            stdout.starts_with(&format!("{fixtures} fixtures passed\n")),
            "{stdout}"
        );
    }
}

#[test]
fn invalid_json_extracts_are_refused_by_schema_and_loader() {
    let schema = schema();
    let cases: Vec<(Value, &str, bool)> = vec![
        (
            json!({ "from": "json", "path": [{ "key": "services" }, { "index": 0 }], "take": "key" }),
            "needs a path that ends in a key, an each: \"mapping\" or a descendant segment",
            false,
        ),
        (
            json!({ "from": "json", "path": [{ "key": "services" }], "take": "keys" }),
            "unknown variant `keys`",
            true,
        ),
        (
            json!({ "from": "json", "path": [{ "key": "services" }], "take": "key", "pattern": "x" }),
            "unknown field `pattern`",
            true,
        ),
        (
            json!({ "from": "json", "path": [{ "key": "services" }] }),
            "missing field `take`",
            true,
        ),
        (
            json!({ "from": "jsonc", "path": [{ "key": "services" }], "take": "key" }),
            "unknown variant `jsonc`",
            true,
        ),
        (
            json!({ "from": "json", "path": [{ "each": "sequence", "where": { "key": "k", "equals": 1 } }], "take": "value" }),
            "a string, or with format: \"json\" a boolean or null",
            true,
        ),
    ];
    for (extract, message, shape) in cases {
        let bytes = policy(&with_right(extract.clone()));
        let stderr = run(cli(&["validate"], &bytes, Path::new(ROOT)), 2).1;
        assert!(stderr.contains(message), "{extract}: {stderr}");
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            common::violations(&schema, &value).is_empty(),
            !shape,
            "{extract}"
        );
    }
    // A YAML extract still refuses typed where values; a JSON extract takes them.
    for (from, ok) in [("yaml", false), ("json", true)] {
        let bytes = policy(&with_right(json!({
            "from": from,
            "path": [{ "each": "sequence", "where": { "key": "k", "equals": false } }],
            "take": "value"
        })));
        let code = if ok { 0 } else { 2 };
        let stderr = run(cli(&["validate"], &bytes, Path::new(ROOT)), code).1;
        if !ok {
            assert!(stderr.contains("needs format: \"json\""), "{stderr}");
        }
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(common::violations(&schema, &value).is_empty(), ok, "{from}");
    }
}

#[test]
fn every_definition_needs_a_registry_key_and_extra_keys_pass() {
    let repo = repo(&[
        ("services/a/service.yml", "owner: a-team\n"),
        ("services/b/service.yml", "owner: b-team\n"),
        ("services/c/service.yml", "owner: c-team\n"),
        // c is escaped, a null value still registers a, and b is only nested
        // under another object, so it is not a registry key.
        (
            "config/services.json",
            "{\n  \"services\": {\n    \"a\": null,\n    \"\\u0063\": {},\n    \"retired\": {}\n  },\n  \"other\": { \"b\": {} }\n}\n",
        ),
        ("docs/services/z/service.yml", ""),
    ]);
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(&services()), 1);
    assert_eq!(stdout, MISSING_B);
    assert_eq!(stderr, "");
    assert_eq!(findings.as_array().unwrap().len(), 1);
    assert_eq!(findings[0]["path"], json!("services/b/service.yml"));
    assert_eq!(
        findings[0]["message"],
        json!("\"b\" is in defined but not in registry.")
    );
    assert_eq!(findings[0]["line"], json!(1));
    assert_eq!(findings[0]["column"], json!(1));

    // Registering b clears it; the extra key still passes.
    write(
        repo.path(),
        "config/services.json",
        "{\"services\": {\"a\": {}, \"b\": {}, \"c\": {}, \"retired\": {}}}\n",
    );
    let (stdout, ..) = both_modes(repo.path(), &policy(&services()), 0);
    assert_eq!(stdout, "");

    // A registry whose path selects nothing holds no values, so every
    // definition is missing; a missing key is not a value.
    write(repo.path(), "config/services.json", "{\"other\": {}}\n");
    let (stdout, ..) = both_modes(repo.path(), &policy(&services()), 1);
    assert_eq!(stdout.lines().count(), 3, "{stdout}");
}

#[test]
fn json_values_are_reported_at_their_decoded_node() {
    // The registry is the left side: each registered name needs a definition.
    let mut rule = services();
    let registry = rule["consistency"]["right"].take();
    rule["consistency"]["right"] = rule["consistency"]["left"].take();
    rule["consistency"]["left"] = registry;
    rule["fixtures"] = placeholder();
    let content =
        "{\n  \"services\": {\n    \"a\": {},\n    \"gh\\u006fst\": {},\n    \"ünï\": {}\n  }\n}\n";
    let repo = repo(&[
        ("services/a/service.yml", ""),
        ("config/services.json", content),
    ]);
    let (stdout, _, findings) = both_modes(repo.path(), &policy(&rule), 1);
    assert_eq!(
        stdout,
        "config/services.json:4:5: [services/registered] \"ghost\" is in registry but not in defined. Register the service in config/services.json.\n\
config/services.json:5:5: [services/registered] \"ünï\" is in registry but not in defined. Register the service in config/services.json.\n"
    );
    // The span is the key's source text, escapes and quotes included.
    let start = findings[0]["byteStart"].as_u64().unwrap() as usize;
    let end = findings[0]["byteEnd"].as_u64().unwrap() as usize;
    assert_eq!(&content[start..end], "\"gh\\u006fst\"");
}

#[test]
fn json_values_are_text_and_never_coerced() {
    // A JSON string value compares with a YAML scalar's text: YAML has no
    // types in Rulecheck, so YAML `true` is the text "true".
    let rule = json!({
        "id": "flags/listed",
        "kind": "consistency",
        "paths": ["flags.yml", "flags.json"],
        "consistency": {
            "form": "same-values",
            "left": { "name": "yaml", "paths": ["flags.yml"], "extract": { "from": "yaml", "path": [{ "each": "sequence" }], "take": "value" } },
            "right": { "name": "json", "paths": ["flags.json"], "extract": { "from": "json", "path": [{ "each": "sequence" }], "take": "value" } }
        },
        "remediation": "Keep the flag lists in step.",
        "fixtures": placeholder()
    });
    let repo = repo(&[
        ("flags.yml", "- \"true\"\n- 'beta'\n"),
        ("flags.json", "[\"true\", \"beta\"]\n"),
    ]);
    let (stdout, ..) = both_modes(repo.path(), &policy(&rule), 0);
    assert_eq!(stdout, "");

    // A JSON boolean, null or number is never turned into text, even where
    // the other side has the same text: the file cannot be judged.
    for (content, kind, column) in [
        ("[true, \"beta\"]", "a boolean", 2),
        ("[\"beta\", null]", "null", 10),
        ("[\"beta\", 1.0]", "a number", 10),
    ] {
        write(repo.path(), "flags.json", content);
        let (stdout, stderr, findings) = both_modes(repo.path(), &policy(&rule), 2);
        assert_eq!(stdout, "");
        assert_eq!(findings, json!([]));
        assert!(
            stderr.contains(&format!(
                "flags.json: scope \"json\": the extract path selects {kind} at 1:{column} where a JSON string value is taken"
            )),
            "{stderr}"
        );
    }

    // JSON values are not trimmed: an empty or padded string cannot be
    // judged instead of silently matching a trimmed value.
    for (content, shown) in [
        ("[\"true\", \" beta\"]", " beta"),
        ("[\"true\", \"beta\", \"\"]", ""),
    ] {
        write(repo.path(), "flags.json", content);
        let stderr = both_modes(repo.path(), &policy(&rule), 2).1;
        assert!(
            stderr.contains(&format!("selects the JSON string \"{shown}\" at 1:")),
            "{stderr}"
        );
        assert!(
            stderr.contains("empty or has surrounding whitespace"),
            "{stderr}"
        );
    }

    // A missing key selects nothing, which is not null: only a present key
    // with a string value counts.
    let mut names = rule.clone();
    names["consistency"]["right"]["extract"] = json!({ "from": "json", "path": [{ "each": "sequence" }, { "key": "name" }], "take": "value" });
    write(repo.path(), "flags.yml", "- beta\n");
    write(
        repo.path(),
        "flags.json",
        "[{\"name\": \"beta\"}, {\"title\": \"x\"}]",
    );
    let (stdout, ..) = both_modes(repo.path(), &policy(&names), 0);
    assert_eq!(stdout, "");
    write(
        repo.path(),
        "flags.json",
        "[{\"name\": \"beta\"}, {\"name\": null}]",
    );
    let stderr = both_modes(repo.path(), &policy(&names), 2).1;
    assert!(stderr.contains("selects null at 1:29"), "{stderr}");
}

#[test]
fn malformed_or_unextractable_json_cannot_be_judged_in_either_mode() {
    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "config/services.json",
            "{\"services\": {\"a\": {},}}",
            "config/services.json: scope \"registry\": cannot parse as JSON near 1:23",
        ),
        // JSONC is out of scope: comments are malformed JSON.
        (
            "config/services.json",
            "// registry\n{\"services\": {\"a\": {}}}",
            "cannot parse as JSON near 1:1",
        ),
        (
            "config/services.json",
            "\u{feff}{\"services\": {\"a\": {}}}",
            "cannot parse as JSON",
        ),
        (
            "config/services.json",
            "{\"services\": {\"a\": {}}} {}",
            "cannot parse as JSON",
        ),
        (
            "config/services.json",
            "{\"services\": {\"a\": {}, \"\\ud800\": {}}}",
            "unpaired surrogate",
        ),
        // Duplicate keys, also after decoding escapes, anywhere in the file.
        (
            "config/services.json",
            "{\"services\": {\"a\": {}, \"\\u0061\": {}}}",
            "duplicate JSON key \"a\" at 1:24",
        ),
        (
            "config/services.json",
            "{\"services\": {\"a\": {}}, \"x\": {\"k\": 1, \"k\": 2}}",
            "duplicate JSON key \"k\"",
        ),
        // A taken key that would be trimmed.
        (
            "config/services.json",
            "{\"services\": {\"a\": {}, \"a \": {}}}",
            "selects the JSON string \"a \" at 1:24",
        ),
    ];
    for (path, content, message) in cases {
        let repo = repo(&[
            ("services/a/service.yml", ""),
            ("config/services.json", "{\"services\": {\"a\": {}}}"),
            (path, content),
        ]);
        let (stdout, stderr, findings) = both_modes(repo.path(), &policy(&services()), 2);
        assert_eq!(stdout, "");
        assert_eq!(findings, json!([]));
        assert!(
            stderr.starts_with("rulecheck: [services/registered] "),
            "{stderr}"
        );
        assert!(stderr.contains(message), "{stderr}");
    }

    // A value taken from a mapping is not a scalar.
    let rule =
        with_right(json!({ "from": "json", "path": [{ "key": "services" }], "take": "value" }));
    let repo = repo(&[
        ("services/a/service.yml", ""),
        ("config/services.json", "{\n  \"services\": {\"a\": {}}\n}"),
    ]);
    let stderr = both_modes(repo.path(), &policy(&rule), 2).1;
    assert!(
        stderr.contains("the extract path selects a mapping at 2:15 where a scalar value is taken"),
        "{stderr}"
    );

    // A JSON extract reads only .json files, so a .jsonc file cannot be judged.
    let mut jsonc = services();
    jsonc["consistency"]["right"]["paths"] = json!(["config/services.jsonc"]);
    jsonc["fixtures"] = placeholder();
    let repo = self::repo(&[
        ("services/a/service.yml", ""),
        ("config/services.jsonc", "{\"services\": {\"a\": {}}}"),
    ]);
    let stderr = both_modes(repo.path(), &policy(&jsonc), 2).1;
    assert!(
        stderr.contains("json extracts apply to .json files"),
        "{stderr}"
    );

    // A fixture with a malformed registry fails instead of passing.
    let mut broken = services();
    broken["fixtures"][0]["files"][1]["content"] = json!("{\"services\": {\"a\": {},}}");
    let (stdout, stderr) = run(cli(&["test"], &policy(&broken), Path::new(ROOT)), 1);
    assert!(
        format!("{stdout}{stderr}").contains("cannot parse as JSON"),
        "{stdout}{stderr}"
    );
}

#[test]
fn json_scopes_are_bounded() {
    // More than 10000 distinct keys.
    let keys: Vec<String> = (0..10_001).map(|n| format!("\"s{n}\": {{}}")).collect();
    let many = format!("{{\"services\": {{{}}}}}", keys.join(","));
    let repo = repo(&[
        ("services/a/service.yml", ""),
        ("config/services.json", &many),
    ]);
    let stderr = both_modes(repo.path(), &policy(&services()), 2).1;
    assert!(stderr.starts_with(
        "rulecheck: [services/registered] scope \"registry\" extracted more than 10000 distinct \
values; narrow its paths or tighten the extract regex\n"
    ), "{stderr}");
    // A key longer than 1024 bytes.
    let long = format!("{{\"services\": {{\"{}\": {{}}}}}}", "x".repeat(1025));
    write(repo.path(), "config/services.json", &long);
    let stderr = both_modes(repo.path(), &policy(&services()), 2).1;
    assert!(stderr.contains("longer than 1024 bytes"), "{stderr}");
    // Nesting deeper than the structured limit.
    let deep = format!(
        "{{\"services\": {{\"a\": {}{}}}}}",
        "[".repeat(200),
        "]".repeat(200)
    );
    write(repo.path(), "config/services.json", &deep);
    let stderr = both_modes(repo.path(), &policy(&services()), 2).1;
    assert!(stderr.contains("nests deeper than 128 levels"), "{stderr}");
}
