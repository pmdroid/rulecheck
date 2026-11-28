//! Pins counted syntax rules: a selector with `matches: "all"` reports every
//! selected node to `check --all-matches`, baselines and `expectAll`, once per
//! node, in document order. Without it a syntax rule keeps v1 behaviour: one
//! finding per file, no counts and no baseline entry. Covers TypeScript and
//! Python, nested and multiply enclosed nodes, baseline record and check with
//! one more and one fewer finding, a changed selector digest, incomplete
//! scans, and working-tree and exact-commit parity.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const BASELINE: &str = ".rulecheck/baseline.json";

fn cli(args: &[&str], policy: &[u8], root: &Path) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rulecheck-evaluator"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run rulecheck");
    let _ = child.stdin.take().unwrap().write_all(policy);
    child.wait_with_output().unwrap()
}

fn run(output: Output, code: i32) -> (String, String) {
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    (stdout, stderr)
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
            "Rulecheck syntax count fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    fs::create_dir(repo.path().join(".rulecheck")).unwrap();
    repo
}

fn schema(name: &str) -> Value {
    let text = fs::read_to_string(Path::new(ROOT).join("schema").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn policy(rules: &[Value]) -> Vec<u8> {
    let policy = json!({ "version": 1, "rules": rules });
    let errors = common::violations(&schema("policy-v1.json"), &policy);
    assert!(errors.is_empty(), "{errors:?}");
    serde_json::to_vec(&policy).unwrap()
}

/// A comment rule for one language. `counted` adds `matches: "all"`.
fn comment_rule(id: &str, language: &str, paths: &[&str], counted: bool) -> Value {
    let (path, content, clean, expect_all) = match language {
        "typescript" => (
            "src/x.ts",
            "// one\nlet a = 1; /* two */\n",
            "let clean = 1;\n",
            json!([{ "line": 1, "column": 1 }, { "line": 2, "column": 12 }]),
        ),
        _ => (
            "py/x.py",
            "# one\nx = 1  # two\n",
            "clean = 1\n",
            json!([{ "line": 1, "column": 1 }, { "line": 2, "column": 8 }]),
        ),
    };
    let mut selector = json!({ "language": language, "node": "comment" });
    let fixture = if counted {
        selector["matches"] = json!("all");
        json!({ "path": path, "content": content, "expectAll": expect_all })
    } else {
        json!({ "path": path, "content": content, "expect": { "line": 1, "column": 1 } })
    };
    json!({
        "id": id, "kind": "syntax", "paths": paths,
        "selector": selector,
        "remediation": "Remove the comment.",
        "fixtures": [fixture, { "path": path, "content": clean, "expect": null }]
    })
}

fn rules(counted: bool) -> Vec<u8> {
    policy(&[
        comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], counted),
        comment_rule("py/no-comments", "python", &["py/**/*.py"], counted),
    ])
}

/// Two TypeScript comments in `src/a.ts`, two Python comments in `py/b.py`,
/// and a clean file for each language.
fn legacy() -> tempfile::TempDir {
    let repo = repo();
    let root = repo.path();
    write(root, "src/a.ts", "// one\nlet a = 1; /* two */\n");
    write(root, "src/clean.ts", "let c = 3;\n");
    write(root, "py/b.py", "# one\nx = 1  # two\n");
    write(root, "py/clean.py", "y = 2\n");
    git(root, &["add", "-A"]);
    repo
}

fn json_check(args: &[&str], policy: &[u8], root: &Path, code: i32) -> Value {
    let (stdout, _) = run(cli(args, policy, root), code);
    let result: Value = serde_json::from_str(&stdout).unwrap();
    let errors = common::violations(&schema("result-v1.json"), &result);
    assert!(errors.is_empty(), "{errors:?}\n{result:#}");
    result
}

type Found = (String, String, u64, u64, u64, u64);

/// (rule, path, line, column, byteStart, byteEnd) of every finding.
fn findings(result: &Value) -> Vec<Found> {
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

fn finding(id: &str, path: &str, at: (u64, u64), span: (u64, u64)) -> Found {
    (id.into(), path.into(), at.0, at.1, span.0, span.1)
}

#[test]
fn counted_rules_report_every_node_in_order_and_the_default_is_unchanged() {
    let repo = legacy();
    let root = repo.path();
    let counted = rules(true);
    run(cli(&["test"], &counted, root), 0);

    let expected = vec![
        finding("py/no-comments", "py/b.py", (1, 1), (0, 5)),
        finding("py/no-comments", "py/b.py", (2, 8), (13, 18)),
        finding("ts/no-comments", "src/a.ts", (1, 1), (0, 6)),
        finding("ts/no-comments", "src/a.ts", (2, 12), (18, 27)),
    ];
    let result = json_check(
        &["check", "--all-matches", "--format", "json"],
        &counted,
        root,
        1,
    );
    assert_eq!(findings(&result), expected);
    assert_eq!(result["source"]["matches"], "all");
    // The same scan twice gives the same bytes.
    let (first, _) = run(cli(&["check", "--all-matches"], &counted, root), 1);
    let (second, _) = run(cli(&["check", "--all-matches"], &counted, root), 1);
    assert_eq!(first, second);
    assert_eq!(
        first,
        "py/b.py:1:1: [py/no-comments] Remove the comment.\n\
         py/b.py:2:8: [py/no-comments] Remove the comment.\n\
         src/a.ts:1:1: [ts/no-comments] Remove the comment.\n\
         src/a.ts:2:12: [ts/no-comments] Remove the comment.\n"
    );

    // Without --all-matches the opt-in changes nothing: one finding per file,
    // the same as a v1 syntax rule.
    let (default, _) = run(cli(&["check"], &counted, root), 1);
    let (v1, _) = run(cli(&["check"], &rules(false), root), 1);
    assert_eq!(default, v1);
    assert_eq!(
        default,
        "py/b.py:1:1: [py/no-comments] Remove the comment.\n\
         src/a.ts:1:1: [ts/no-comments] Remove the comment.\n"
    );
    let v1 = json_check(&["check", "--format", "json"], &rules(false), root, 1);
    let default = json_check(&["check", "--format", "json"], &counted, root, 1);
    assert_eq!(findings(&default), findings(&v1));
    assert_eq!(
        findings(&default),
        vec![expected[0].clone(), expected[2].clone()]
    );
    assert!(default["source"].get("matches").is_none());

    // The uncounted rule is still refused by --all-matches.
    let (_, stderr) = run(cli(&["check", "--all-matches"], &rules(false), root), 2);
    assert!(
        stderr.contains("--all-matches counts a syntax rule only with selector matches: \"all\""),
        "{stderr}"
    );

    // A passing case: only clean files in scope.
    fs::remove_file(root.join("src/a.ts")).unwrap();
    fs::remove_file(root.join("py/b.py")).unwrap();
    git(root, &["add", "-A"]);
    let (stdout, _) = run(cli(&["check", "--all-matches"], &counted, root), 0);
    assert_eq!(stdout, "");
}

#[test]
fn a_node_is_one_match_however_many_ancestors_enclose_it() {
    let repo = repo();
    let root = repo.path();
    // A comment in a function nested in a function: the outer and the inner
    // body both enclose it, and it is still one finding. So is a comment in
    // an arrow function inside a function, with two different `inside` kinds.
    let nested =
        "function outer() {\n  function inner() {\n    // twice enclosed\n  }\n}\n// outside\n";
    let mixed = "function f() {\n  const g = () => {\n    // inner\n  };\n}\n";
    // Nested calls are distinct nodes with distinct ranges, each a finding,
    // the enclosing call first.
    let calls = "f(g(h()));\n";
    let py = "def f():\n    def g():\n        # inner\n        pass\n    pass\n";
    write(root, "src/nested.ts", nested);
    write(root, "src/mixed.ts", mixed);
    write(root, "src/calls.ts", calls);
    write(root, "py/a.py", py);
    git(root, &["add", "-A"]);
    let enclosed = |id: &str,
                    language: &str,
                    paths: &[&str],
                    inside: Value,
                    path: &str,
                    content: &str,
                    at: Value| {
        json!({
            "id": id, "kind": "syntax", "paths": paths,
            "selector": { "language": language, "node": "comment", "inside": inside, "matches": "all" },
            "remediation": "Remove the comment.",
            "fixtures": [{ "path": path, "content": content, "expectAll": at }]
        })
    };
    let rules = policy(&[
        enclosed(
            "ts/no-body-comments",
            "typescript",
            &["src/nested.ts"],
            json!({ "kinds": ["function_declaration"], "field": "body" }),
            "src/nested.ts",
            nested,
            json!([{ "line": 3, "column": 5 }]),
        ),
        enclosed(
            "ts/no-function-comments",
            "typescript",
            &["src/mixed.ts"],
            json!({ "kinds": ["function_declaration", "arrow_function"] }),
            "src/mixed.ts",
            mixed,
            json!([{ "line": 3, "column": 5 }]),
        ),
        enclosed(
            "py/no-function-comments",
            "python",
            &["py/**/*.py"],
            json!({ "kinds": ["function_definition"] }),
            "py/a.py",
            py,
            json!([{ "line": 3, "column": 9 }]),
        ),
        json!({
            "id": "ts/no-calls", "kind": "syntax", "paths": ["src/calls.ts"],
            "selector": { "language": "typescript", "node": "call_expression", "matches": "all" },
            "remediation": "Inline the call.",
            "fixtures": [{ "path": "src/calls.ts", "content": calls, "expectAll": [
                { "line": 1, "column": 1 }, { "line": 1, "column": 3 }, { "line": 1, "column": 5 }
            ] }]
        }),
    ]);
    run(cli(&["test"], &rules, root), 0);
    let result = json_check(
        &["check", "--all-matches", "--format", "json"],
        &rules,
        root,
        1,
    );
    assert_eq!(
        findings(&result),
        vec![
            finding("py/no-function-comments", "py/a.py", (3, 9), (30, 37)),
            finding("ts/no-calls", "src/calls.ts", (1, 1), (0, 9)),
            finding("ts/no-calls", "src/calls.ts", (1, 3), (2, 8)),
            finding("ts/no-calls", "src/calls.ts", (1, 5), (4, 7)),
            finding("ts/no-function-comments", "src/mixed.ts", (3, 5), (39, 47)),
            finding("ts/no-body-comments", "src/nested.ts", (3, 5), (44, 61)),
        ]
    );
    let (recorded, _) = run(cli(&["baseline"], &rules, root), 0);
    let recorded: Value = serde_json::from_str(&recorded).unwrap();
    assert_eq!(
        recorded["rules"]["ts/no-body-comments"]["paths"],
        json!({ "src/nested.ts": 1 })
    );
    assert_eq!(
        recorded["rules"]["ts/no-function-comments"]["paths"],
        json!({ "src/mixed.ts": 1 })
    );
    assert_eq!(
        recorded["rules"]["py/no-function-comments"]["paths"],
        json!({ "py/a.py": 1 })
    );
    assert_eq!(
        recorded["rules"]["ts/no-calls"]["paths"],
        json!({ "src/calls.ts": 3 })
    );
}

#[test]
fn nested_nodes_that_start_together_repeat_their_location() {
    let repo = repo();
    let root = repo.path();
    let content = "const c = user!.address!;\n";
    write(root, "src/a.ts", content);
    git(root, &["add", "-A"]);
    let rule = |expect_all: Value| {
        json!({
            "id": "ts/no-non-null", "kind": "syntax", "paths": ["src/**/*.ts"],
            "selector": { "language": "typescript", "node": "non_null_expression", "matches": "all" },
            "remediation": "Check for null instead.",
            "fixtures": [{ "path": "src/a.ts", "content": content, "expectAll": expect_all }]
        })
    };
    let at = json!({ "line": 1, "column": 11 });
    let rules = policy(&[rule(json!([at, at]))]);
    run(cli(&["test"], &rules, root), 0);
    // Two findings at one location, told apart by their byte ranges. Output
    // order is path, location, rule, then byte range, so the inner, shorter
    // assertion comes first.
    let result = json_check(
        &["check", "--all-matches", "--format", "json"],
        &rules,
        root,
        1,
    );
    assert_eq!(
        findings(&result),
        vec![
            finding("ts/no-non-null", "src/a.ts", (1, 11), (10, 15)),
            finding("ts/no-non-null", "src/a.ts", (1, 11), (10, 24)),
        ]
    );
    // One location for two nodes undercounts and fails the fixture.
    let (stdout, _) = run(cli(&["test"], &policy(&[rule(json!([at]))]), root), 1);
    assert!(
        stdout.contains("found 2 violations at 1:11, 1:11"),
        "{stdout}"
    );
    // Locations must still ascend.
    let later = json!({ "line": 1, "column": 12 });
    let descending = json!({ "version": 1, "rules": [rule(json!([later, at]))] });
    let (_, stderr) = run(
        cli(
            &["validate"],
            &serde_json::to_vec(&descending).unwrap(),
            root,
        ),
        2,
    );
    assert!(
        stderr.contains(
            "list expectAll locations in ascending order; repeat a location only for nested nodes"
        ),
        "{stderr}"
    );
}

#[test]
fn expect_all_needs_the_opt_in() {
    let root = Path::new(ROOT);
    // A counted fixture asserts every node; a wrong list fails the test command.
    let mut rule = comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], true);
    run(cli(&["test"], &policy(&[rule.clone()]), root), 0);
    rule["fixtures"][0]["expectAll"] = json!([{ "line": 1, "column": 1 }]);
    let (stdout, _) = run(cli(&["test"], &policy(&[rule]), root), 1);
    assert!(
        stdout.contains("expected 1 violation at 1:1, found 2 violations at 1:1, 2:12"),
        "{stdout}"
    );

    // Without matches: "all", expectAll is refused by the evaluator and the schema.
    let mut uncounted = comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], false);
    uncounted["fixtures"][0] = json!({ "path": "src/x.ts", "content": "// a\n", "expectAll": [{ "line": 1, "column": 1 }] });
    let document = json!({ "version": 1, "rules": [uncounted] });
    let (_, stderr) = run(
        cli(&["validate"], &serde_json::to_vec(&document).unwrap(), root),
        2,
    );
    assert!(
        stderr.contains(
            "expectAll is not available because syntax rules count matching nodes only with \
             selector matches: \"all\""
        ),
        "{stderr}"
    );
    assert!(!common::violations(&schema("policy-v1.json"), &document).is_empty());

    // matches takes only "all".
    let mut other = comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], true);
    other["selector"]["matches"] = json!("first");
    let document = json!({ "version": 1, "rules": [other] });
    run(
        cli(&["validate"], &serde_json::to_vec(&document).unwrap(), root),
        2,
    );
    assert!(!common::violations(&schema("policy-v1.json"), &document).is_empty());
}

fn record(root: &Path, policy: &[u8]) -> String {
    run(
        cli(
            &["baseline", "--baseline", BASELINE, "--write"],
            policy,
            root,
        ),
        0,
    );
    read(root, BASELINE)
}

#[test]
fn baselines_allow_existing_nodes_and_fail_additions() {
    let repo = legacy();
    let root = repo.path();
    let counted = rules(true);
    let saved = record(root, &counted);
    let baseline: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        baseline["rules"]["ts/no-comments"]["paths"],
        json!({ "src/a.ts": 2 })
    );
    assert_eq!(
        baseline["rules"]["py/no-comments"]["paths"],
        json!({ "py/b.py": 2 })
    );
    run(cli(&["check", "--baseline", BASELINE], &counted, root), 0);
    run(
        cli(
            &["check", "--baseline", BASELINE, "--strict-baseline"],
            &counted,
            root,
        ),
        0,
    );

    // One more finding in a file that already has some fails that file only.
    write(root, "src/a.ts", "// one\nlet a = 1; /* two */\n// three\n");
    write(root, "py/b.py", "# one\nx = 1  # two\n# three\n");
    let (stdout, _) = run(cli(&["check", "--baseline", BASELINE], &counted, root), 1);
    assert_eq!(
        stdout,
        "py/b.py:1:1: [py/no-comments] Remove the comment.\n\
         py/b.py:2:8: [py/no-comments] Remove the comment.\n\
         py/b.py:3:1: [py/no-comments] Remove the comment.\n\
         src/a.ts:1:1: [ts/no-comments] Remove the comment.\n\
         src/a.ts:2:12: [ts/no-comments] Remove the comment.\n\
         src/a.ts:3:1: [ts/no-comments] Remove the comment.\n\
         py/b.py: [py/no-comments] 3 findings, baseline allows 2\n\
         src/a.ts: [ts/no-comments] 3 findings, baseline allows 2\n"
    );
    // A new finding in a clean file has no allowance.
    write(root, "src/a.ts", "// one\nlet a = 1; /* two */\n");
    write(root, "py/b.py", "# one\nx = 1  # two\n");
    write(root, "src/clean.ts", "let c = 3; // new\n");
    let result = json_check(
        &["check", "--baseline", BASELINE, "--format", "json"],
        &counted,
        root,
        1,
    );
    assert_eq!(
        findings(&result),
        vec![finding("ts/no-comments", "src/clean.ts", (1, 12), (11, 17))]
    );

    // One fewer finding passes, with a note to tighten; strict mode fails it.
    write(root, "src/clean.ts", "let c = 3;\n");
    write(root, "src/a.ts", "let a = 1; /* two */\n");
    let (stdout, stderr) = run(cli(&["check", "--baseline", BASELINE], &counted, root), 0);
    assert_eq!(stdout, "");
    assert!(
        stderr.contains(
            "src/a.ts: [ts/no-comments] 1 finding, baseline allows 2; tighten the baseline"
        ),
        "{stderr}"
    );
    let (stdout, _) = run(
        cli(
            &["check", "--baseline", BASELINE, "--strict-baseline"],
            &counted,
            root,
        ),
        1,
    );
    assert!(
        stdout.contains("src/a.ts: [ts/no-comments] 1 finding, baseline allows 2"),
        "{stdout}"
    );
    assert_eq!(read(root, BASELINE), saved);
}

#[test]
fn a_changed_selector_or_opt_in_invalidates_the_entry() {
    let repo = legacy();
    let root = repo.path();
    record(root, &rules(true));
    // Dropping a node with an ignore filter changes the digest, so the old
    // counts are not applied.
    let mut changed = comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], true);
    changed["selector"]["ignore"] = json!([{ "kind": "literal", "value": "two" }]);
    changed["fixtures"][0]["expectAll"] = json!([{ "line": 1, "column": 1 }]);
    let changed = policy(&[
        changed,
        comment_rule("py/no-comments", "python", &["py/**/*.py"], true),
    ]);
    let (_, stderr) = run(cli(&["check", "--baseline", BASELINE], &changed, root), 2);
    assert!(
        stderr.contains("[ts/no-comments] the baseline was recorded for other match semantics"),
        "{stderr}"
    );
    // So does a different node kind or `inside`.
    let mut moved = comment_rule("ts/no-comments", "typescript", &["src/**/*.ts"], true);
    moved["selector"]["inside"] = json!({ "kinds": ["function_declaration"] });
    moved["fixtures"][0]["expectAll"] = json!([]);
    let moved = policy(&[
        moved,
        comment_rule("py/no-comments", "python", &["py/**/*.py"], true),
    ]);
    let (_, stderr) = run(cli(&["check", "--baseline", BASELINE], &moved, root), 2);
    assert!(
        stderr.contains("[ts/no-comments] the baseline was recorded for other match semantics"),
        "{stderr}"
    );
    // Opting out again makes the rule uncounted, and its entry cannot be judged.
    let (_, stderr) = run(
        cli(&["check", "--baseline", BASELINE], &rules(false), root),
        2,
    );
    assert!(
        stderr.contains(
            "the baseline lists counts for a syntax rule without selector matches: \"all\""
        ),
        "{stderr}"
    );
    // An uncounted rule with findings cannot be recorded.
    let (_, stderr) = run(cli(&["baseline"], &rules(false), root), 2);
    assert!(
        stderr.contains(
            "syntax rules cannot be recorded in a baseline unless their selector sets matches: \"all\""
        ),
        "{stderr}"
    );
    // Each change gives a different digest.
    let digest = |policy: &[u8]| {
        let (stdout, _) = run(cli(&["baseline"], policy, root), 0);
        let value: Value = serde_json::from_str(&stdout).unwrap();
        value["rules"]["py/no-comments"]["matcher"]
            .as_str()
            .unwrap()
            .to_owned()
            + value["rules"]["ts/no-comments"]["matcher"]
                .as_str()
                .unwrap_or("none")
    };
    assert_ne!(digest(&rules(true)), digest(&changed));
}

#[test]
fn incomplete_scans_write_no_baseline() {
    let repo = legacy();
    let root = repo.path();
    let counted = rules(true);
    let saved = record(root, &counted);
    let write_baseline = ["baseline", "--baseline", BASELINE, "--write"];

    // A file the grammar cannot parse cannot be counted, in either language.
    for (path, content) in [("src/bad.ts", "let = ;\n"), ("py/bad.py", "def (:\n")] {
        write(root, path, content);
        git(root, &["add", "-A"]);
        let (_, stderr) = run(cli(&write_baseline, &counted, root), 2);
        assert!(
            stderr.contains(&format!("{path}: cannot parse")),
            "{stderr}"
        );
        assert_eq!(read(root, BASELINE), saved);
        run(cli(&["check", "--baseline", BASELINE], &counted, root), 2);
        fs::remove_file(root.join(path)).unwrap();
        git(root, &["add", "-A"]);
    }

    // A budget stop records nothing, and a check over it is not compared.
    let large = format!("// one\nlet a = \"{}\";\n", "x".repeat(600 * 1024));
    write(root, "src/large-a.ts", &large);
    write(root, "src/large-b.ts", &large);
    git(root, &["add", "-A"]);
    let (_, stderr) = run(
        cli(
            &[&write_baseline[..], &["--text-budget", "1"]].concat(),
            &counted,
            root,
        ),
        2,
    );
    assert!(
        stderr.contains("cannot record a baseline from a partial scan, so nothing was written"),
        "{stderr}"
    );
    assert_eq!(read(root, BASELINE), saved);
    let result = json_check(
        &[
            "check",
            "--baseline",
            BASELINE,
            "--text-budget",
            "1",
            "--format",
            "json",
        ],
        &counted,
        root,
        2,
    );
    assert!(result["partial"].is_object(), "{result:#}");
    assert!(result.get("baseline").is_none());

    // An empty scope records nothing either.
    fs::remove_file(root.join("src/large-a.ts")).unwrap();
    fs::remove_file(root.join("src/large-b.ts")).unwrap();
    fs::remove_file(root.join("py/b.py")).unwrap();
    fs::remove_file(root.join("py/clean.py")).unwrap();
    git(root, &["add", "-A"]);
    let (_, stderr) = run(cli(&write_baseline, &counted, root), 2);
    assert!(
        stderr.contains("[py/no-comments] empty text scope"),
        "{stderr}"
    );
    assert_eq!(read(root, BASELINE), saved);
}

#[test]
fn working_tree_and_exact_commit_agree() {
    let repo = legacy();
    let root = repo.path();
    let counted = rules(true);
    let sha = commit(root);
    let tree = json_check(
        &["check", "--all-matches", "--format", "json"],
        &counted,
        root,
        1,
    );
    let exact = json_check(
        &[
            "check",
            "--commit",
            &sha,
            "--all-matches",
            "--format",
            "json",
        ],
        &counted,
        root,
        1,
    );
    assert_eq!(findings(&tree), findings(&exact));
    assert_eq!(findings(&tree).len(), 4);

    let (from_tree, _) = run(cli(&["baseline"], &counted, root), 0);
    let (from_commit, _) = run(cli(&["baseline", "--commit", &sha], &counted, root), 0);
    assert_eq!(from_tree, from_commit);
    fs::write(root.join(BASELINE), &from_tree).unwrap();

    // An added node fails both checks the same way, before and after commit.
    write(root, "src/a.ts", "// one\nlet a = 1; /* two */\n// three\n");
    let (tree, _) = run(cli(&["check", "--baseline", BASELINE], &counted, root), 1);
    let added = commit(root);
    let (exact, _) = run(
        cli(
            &["check", "--commit", &added, "--baseline", BASELINE],
            &counted,
            root,
        ),
        1,
    );
    assert_eq!(tree, exact);
    assert!(
        tree.ends_with("src/a.ts: [ts/no-comments] 3 findings, baseline allows 2\n"),
        "{tree}"
    );
    // The recorded commit is still within its baseline.
    run(
        cli(
            &["check", "--commit", &sha, "--baseline", BASELINE],
            &counted,
            root,
        ),
        0,
    );
}
