//! Pins the `descendant` structure path segment over YAML and JSON: a
//! direct key selects what `key` selects, deeper keys and keys in sequences
//! are found too, unrelated keys and values are not, every match comes once
//! and in source order (including a match inside a match), no match behaves
//! as for a fixed path, and cyclic aliases, merge keys and the parse limits
//! fail closed in the working tree and at an exact commit alike.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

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

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A repository holding `files`, committed, and the commit's SHA.
fn checkout(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    for (path, content) in files {
        write(root, path, content);
    }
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
            "descendant fixture",
        ],
    );
    let sha = git(root, &["rev-parse", "HEAD"]);
    (repo, sha)
}

fn policy(rules: &[Value]) -> Vec<u8> {
    json!({ "version": 1, "rules": rules })
        .to_string()
        .into_bytes()
}

/// A structured rule over `**/*.yml` or `**/*.json`, with one passing
/// empty-mapping fixture.
fn rule(id: &str, format: &str, path: Value, assert: Value) -> Value {
    let ext = if format == "yaml" { "yml" } else { "json" };
    json!({
        "id": id, "kind": "structured", "paths": [format!("**/*.{ext}")],
        "structure": { "format": format, "path": path, "assert": assert },
        "remediation": "Fix the configuration.",
        "fixtures": [{ "path": format!("a.{ext}"), "content": "{}\n", "expectAll": [] }]
    })
}

/// Runs `check --all-matches --format json` in the working tree and at
/// `sha`, asserts both agree, and returns `path:line:column id` findings.
fn findings(root: &Path, policy: &[u8], sha: &str) -> Vec<String> {
    let args = ["--all-matches", "--format", "json"];
    let working = cli(&[&["check"][..], &args].concat(), policy, root);
    let exact = cli(
        &[&["check", "--commit", sha][..], &args].concat(),
        policy,
        root,
    );
    let code = working.status.code();
    assert!(matches!(code, Some(0 | 1)), "{working:?}");
    let parse = |output: Output| {
        assert_eq!(output.status.code(), code, "{output:?}");
        let mut value: Value = serde_json::from_slice(&output.stdout).unwrap();
        value.as_object_mut().unwrap().remove("source");
        value
    };
    let (working, exact) = (parse(working), parse(exact));
    assert_eq!(working, exact);
    working["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            format!(
                "{}:{}:{} {}",
                finding["path"].as_str().unwrap(),
                finding["line"],
                finding["column"],
                finding["ruleId"].as_str().unwrap()
            )
        })
        .collect()
}

/// Runs `check` in both modes, asserts exit 2 and the same error, and
/// returns it.
fn unjudged(root: &Path, policy: &[u8], sha: &str) -> String {
    let working = run(cli(&["check"], policy, root), 2);
    let exact = run(cli(&["check", "--commit", sha], policy, root), 2);
    assert_eq!(working, exact);
    working
}

const MANIFESTS: &str = "\
privileged: true
items:
  - kind: Deployment
    spec:
      template:
        spec:
          containers:
            - name: privileged
              privilegedMode: true
              note: \"privileged: true\"
              securityContext: {privileged: true}
  - kind: CronJob
    spec:
      jobTemplate:
        spec:
          template:
            spec:
              containers:
                - securityContext:
                    privileged: \"true\"
                - securityContext:
                    privileged: false
";

/// A key directly in the current node is selected as `key` selects it, and
/// the same key at any depth, through sequences, is selected too. A value
/// that is the name, a longer key and a string holding the name are not.
#[test]
fn yaml_descendants_match_shallow_and_deep_keys_only() {
    let not_true = json!({ "kind": "not-equals", "value": "true" });
    let bytes = policy(&[
        rule(
            "k/fixed",
            "yaml",
            json!([{ "key": "privileged" }]),
            not_true.clone(),
        ),
        rule(
            "k/any",
            "yaml",
            json!([{ "descendant": "privileged" }]),
            not_true.clone(),
        ),
        rule(
            "k/containers",
            "yaml",
            json!([
                { "descendant": "containers" },
                { "each": "sequence" },
                { "key": "securityContext" },
                { "key": "privileged" }
            ]),
            not_true,
        ),
    ]);
    let (repo, sha) = checkout(&[
        ("deploy/all.yml", MANIFESTS),
        ("deploy/shallow.yml", "name: x\nprivileged: true\n"),
    ]);
    assert_eq!(
        findings(repo.path(), &bytes, &sha),
        [
            "deploy/all.yml:1:13 k/any",
            "deploy/all.yml:1:13 k/fixed",
            "deploy/all.yml:11:45 k/any",
            "deploy/all.yml:11:45 k/containers",
            "deploy/all.yml:20:33 k/any",
            "deploy/all.yml:20:33 k/containers",
            "deploy/shallow.yml:2:13 k/any",
            "deploy/shallow.yml:2:13 k/fixed",
        ]
    );
}

const SCHEMA: &str = r#"{
  "type": "object",
  "properties": {
    "name": { "type": "string" },
    "address": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "geo": { "type": "object", "properties": { "lat": { "type": "number" } } }
      }
    }
  },
  "allOf": [
    [{ "properties": { "tags": { "type": "object" } } }],
    { "description": "properties", "propertiesCount": { "type": "object" } }
  ]
}
"#;

/// The JSON schema intent: every object schema under any properties key,
/// including one nested in another match and one in nested arrays.
#[test]
fn json_descendants_find_nested_matches_and_arrays() {
    let bytes = policy(&[
        rule(
            "s/closed",
            "json",
            json!([
                { "descendant": "properties" },
                { "each": "mapping", "where": { "key": "type", "equals": "object" } }
            ]),
            json!({ "kind": "has-key", "key": "additionalProperties" }),
        ),
        rule(
            "s/fixed",
            "json",
            json!([
                { "key": "properties" },
                { "each": "mapping", "where": { "key": "type", "equals": "object" } }
            ]),
            json!({ "kind": "has-key", "key": "additionalProperties" }),
        ),
    ]);
    let (repo, sha) = checkout(&[("schemas/user.json", SCHEMA)]);
    assert_eq!(
        findings(repo.path(), &bytes, &sha),
        [
            // geo sits under address.properties, one match inside another.
            "schemas/user.json:9:9 s/closed",
            // tags sits in an array inside an array.
            "schemas/user.json:14:24 s/closed",
        ]
    );
}

/// Overlapping starts (a match inside a match) select each node once, and
/// every finding is distinct and in source order.
#[test]
fn overlapping_walks_report_each_match_once() {
    let yaml = "a:\n  b: 1\n  a:\n    b: 2\n    list: [{b: 3}, [{a: {b: 4}}]]\n";
    let json = r#"{"a": {"b": 1, "a": {"b": 2, "list": [{"b": 3}, [{"a": {"b": 4}}]]}}}"#;
    let path = json!([{ "descendant": "a" }, { "descendant": "b" }]);
    let absent = json!({ "kind": "absent" });
    let bytes = policy(&[
        rule("o/yaml", "yaml", path.clone(), absent.clone()),
        rule("o/json", "json", path, absent),
    ]);
    let (repo, sha) = checkout(&[("o.yml", yaml), ("o.json", json)]);
    assert_eq!(
        findings(repo.path(), &bytes, &sha),
        [
            "o.json:1:8 o/json",
            "o.json:1:22 o/json",
            "o.json:1:40 o/json",
            "o.json:1:57 o/json",
            "o.yml:2:3 o/yaml",
            "o.yml:4:5 o/yaml",
            "o.yml:5:13 o/yaml",
            "o.yml:5:26 o/yaml",
        ]
    );

    // A consistency extract takes the same nodes: values 1 to 4, so a
    // list of 1 to 5 has one value the walk did not select.
    let consistency = json!({
        "id": "o/values", "kind": "consistency", "paths": ["o.yml", "list.yml"],
        "consistency": {
            "form": "same-values",
            "left": {
                "name": "walk", "paths": ["o.yml"],
                "extract": { "from": "yaml", "path": [{ "descendant": "a" }, { "descendant": "b" }], "take": "value" }
            },
            "right": {
                "name": "list", "paths": ["list.yml"],
                "extract": { "from": "yaml", "path": [{ "each": "sequence" }], "take": "value" }
            }
        },
        "remediation": "Keep them in step.",
        "fixtures": [{ "files": [{ "path": "o.yml", "content": "a: {b: x}\n" }, { "path": "list.yml", "content": "[x]\n" }], "expectFindings": [] }]
    });
    let (repo, sha) = checkout(&[("o.yml", yaml), ("list.yml", "[1, 2, 3, 4, 5]\n")]);
    assert_eq!(
        findings(repo.path(), &policy(&[consistency]), &sha),
        ["list.yml:1:14 o/values"]
    );
}

/// No match is the same as a fixed path that finds nothing: present reports
/// at the node the walk started from, and the other assertions pass.
#[test]
fn no_match_behaves_like_a_missing_fixed_path() {
    let bytes = policy(&[
        rule(
            "n/yaml-present",
            "yaml",
            json!([{ "key": "spec" }, { "descendant": "containers" }]),
            json!({ "kind": "present" }),
        ),
        rule(
            "n/yaml-absent",
            "yaml",
            json!([{ "descendant": "containers" }]),
            json!({ "kind": "absent" }),
        ),
        rule(
            "n/json-present",
            "json",
            json!([{ "descendant": "containers" }]),
            json!({ "kind": "present" }),
        ),
        rule(
            "n/json-equals",
            "json",
            json!([{ "descendant": "containers" }]),
            json!({ "kind": "equals", "value": "x" }),
        ),
    ]);
    let (repo, sha) = checkout(&[
        (
            "n.yml",
            "kind: Pod\nspec:\n  initContainers: []\n  note: containers\n",
        ),
        (
            "n.json",
            "{\"spec\": {\"Containers\": [], \"name\": \"containers\"}}\n",
        ),
    ]);
    assert_eq!(
        findings(repo.path(), &bytes, &sha),
        ["n.json:1:1 n/json-present", "n.yml:3:3 n/yaml-present"]
    );
}

/// A merge key anywhere in the searched nodes could hide a match, and a
/// cyclic alias makes the searched structure endless, so neither can be
/// judged; outside the searched nodes they are fine. JSON `<<` is an
/// ordinary key. tests/aliases.rs pins the aliases the walk follows.
#[test]
fn merge_keys_and_cycles_in_the_walk_fail_closed() {
    let rule_under = |id: &str, path: Value| {
        let mut rule = rule(id, "yaml", path, json!({ "kind": "absent" }));
        rule["paths"] = json!([format!("{}.yml", id.replace('/', "-"))]);
        rule
    };
    let cases = [
        (
            "a/cycle",
            "defaults: &d {x: 1, again: *d}\nspec:\n  other: *d\n",
            "follows the YAML alias at 1:28 into its anchored node at 1:11",
        ),
        (
            "a/merge",
            "defaults: &d {x: 1}\nspec:\n  - <<: *d\n",
            "reaches a mapping with a << merge key at 3:5",
        ),
        (
            "a/key",
            "defaults: &d {k: *d}\nspec:\n  *d : 1\n",
            "follows the YAML alias at 1:18 into its anchored node at 1:11",
        ),
    ];
    for (id, content, message) in cases {
        let file = format!("{}.yml", id.replace('/', "-"));
        let bytes = policy(&[rule_under(id, json!([{ "descendant": "privileged" }]))]);
        let (repo, sha) = checkout(&[(&file, content)]);
        let error = unjudged(repo.path(), &bytes, &sha);
        assert!(
            error.contains(&format!("[{id}] {file}: ")) && error.contains(message),
            "{id}: {error}"
        );
        // Below a fixed key that skips the alias, the walk passes.
        let bytes = policy(&[rule_under(
            id,
            json!([{ "key": "elsewhere" }, { "descendant": "privileged" }]),
        )]);
        let (repo, sha) = checkout(&[(
            &file,
            &format!("{content}elsewhere: {{privileged: true}}\n"),
        )]);
        assert_eq!(
            findings(repo.path(), &bytes, &sha),
            [format!("{file}:4:13 {id}")]
        );
    }

    let bytes = policy(&[rule(
        "a/json",
        "json",
        json!([{ "descendant": "privileged" }]),
        json!({ "kind": "absent" }),
    )]);
    let (repo, sha) = checkout(&[("m.json", "{\"<<\": {\"privileged\": true}}\n")]);
    assert_eq!(findings(repo.path(), &bytes, &sha), ["m.json:1:9 a/json"]);
}

/// The walk is bounded by the parse limits: a match at the deepest allowed
/// level is found, a deeper file exits 2, and a large file with every
/// segment a descendant step stays fast.
#[test]
fn descendant_walks_stay_within_the_parse_bounds() {
    // levels mappings around the innermost one: 127 is the deepest allowed.
    let deep_yaml = |levels: usize| {
        format!(
            "{}{{privileged: true}}{}\n",
            "{k: ".repeat(levels),
            "}".repeat(levels)
        )
    };
    let deep_json = |levels: usize| {
        format!(
            "{}{{\"privileged\": true}}{}\n",
            "{\"k\": ".repeat(levels),
            "}".repeat(levels)
        )
    };
    let path = json!([{ "descendant": "privileged" }]);
    let not_true = json!({ "kind": "not-equals", "value": "true" });
    let bytes = policy(&[
        rule("b/yaml", "yaml", path.clone(), not_true),
        rule(
            "b/json",
            "json",
            path,
            json!({ "kind": "not-equals", "value": true }),
        ),
    ]);
    let (repo, sha) = checkout(&[("d.yml", &deep_yaml(127)), ("d.json", &deep_json(127))]);
    assert_eq!(
        findings(repo.path(), &bytes, &sha),
        ["d.json:1:778 b/json", "d.yml:1:522 b/yaml"]
    );
    for (file, content) in [("deep.yml", deep_yaml(200)), ("deep.json", deep_json(200))] {
        let (repo, sha) = checkout(&[(file, &content)]);
        let error = unjudged(repo.path(), &bytes, &sha);
        assert!(
            error.contains("nests deeper than 128 levels"),
            "{file}: {error}"
        );
    }

    // 5000 entries, each a chain of 15 nested a keys around a b key: 34
    // nodes each, under the 200000-node limit. Fifteen descendant a steps
    // each start from every a value still below them, so the walks overlap
    // heavily, and a last step finds each entry's b once.
    let entries: Vec<String> = (0..5000)
        .map(|n| {
            format!(
                "\"e{n}\": {}{{\"b\": {n}}}{}",
                "{\"a\": ".repeat(15),
                "}".repeat(15)
            )
        })
        .collect();
    let big = format!("{{{}}}\n", entries.join(",\n"));
    let mut steps = vec![json!({ "descendant": "a" }); 15];
    steps.push(json!({ "descendant": "b" }));
    let bytes = policy(&[rule(
        "b/big",
        "json",
        json!(steps),
        json!({ "kind": "absent" }),
    )]);
    let (repo, sha) = checkout(&[("big.json", &big)]);
    let started = Instant::now();
    let found = findings(repo.path(), &bytes, &sha);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(found.len(), 5000);
}

/// The loader and the schema reject the same malformed descendant segments,
/// and the builder names the segment in the rule file.
#[test]
fn malformed_descendant_segments_are_rejected() {
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let assert = json!({ "kind": "absent" });
    let cases = [
        (
            json!([{ "descendant": "" }]),
            assert.clone(),
            "descendant key must be 1 to 1024 bytes",
        ),
        (
            json!([{ "descendant": "a", "key": "b" }]),
            assert.clone(),
            "exactly one of key, index, each or descendant",
        ),
        (
            json!([{ "descendant": "a", "where": { "key": "a", "equals": "b" } }]),
            assert.clone(),
            "where filter belongs to an each segment",
        ),
        (json!([{ "descendant": 1 }]), assert.clone(), "invalid type"),
        (
            json!([{ "key": "a" }]),
            json!({ "kind": "has-path", "path": [{ "descendant": "b" }] }),
            "move each or descendant into the structure path",
        ),
    ];
    for (path, assert, message) in cases {
        let rule = rule("m/x", "yaml", path, assert);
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
    let good = policy(&[rule("m/x", "json", json!([{ "descendant": "a" }]), assert)]);
    let value: Value = serde_json::from_slice(&good).unwrap();
    assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
    run(cli(&["validate"], &good, Path::new(ROOT)), 0);
}
