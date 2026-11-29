//! Pins how structured YAML rules follow aliases: a shared list or a reused
//! step is judged through every alias that names it, without copying it,
//! and one violation in the anchored node is one finding at the authored
//! node, while findings at the key that selected a node stay one per key.
//! Anchors are local to their document. Cycles, aliases nested deeper than
//! the depth limit and repeated references beyond the read budget exit 2 in
//! the working tree and at an exact commit alike, and so do merge keys,
//! which Rulecheck still does not expand. All fixtures are synthetic.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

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

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A repository holding `files`, committed, and the commit's SHA.
fn checkout(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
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
            "alias fixture",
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

/// A structured YAML rule over `**/*.yml` with one passing fixture.
fn rule(id: &str, path: Value, assert: Value) -> Value {
    json!({
        "id": id, "kind": "structured", "paths": ["**/*.yml"],
        "structure": { "format": "yaml", "path": path, "assert": assert },
        "remediation": "Fix the configuration.",
        "fixtures": [{ "path": "a.yml", "content": "{}\n", "expectAll": [] }]
    })
}

/// Runs `check --all-matches --format json` in the working tree and at
/// `sha`, asserts both agree and match the result schema, and returns
/// `path:line:column id text` findings, where `text` is the source the
/// finding's byte range covers.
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
    let schema: Value = serde_json::from_str(include_str!("../schema/result-v1.json")).unwrap();
    let parse = |output: Output| {
        assert_eq!(output.status.code(), code, "{output:?}");
        let mut value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
        value.as_object_mut().unwrap().remove("source");
        value
    };
    let (working, exact) = (parse(working), parse(exact));
    assert_eq!(working, exact);
    let findings = working["findings"].as_array().unwrap();
    assert_eq!(code == Some(1), !findings.is_empty());
    findings
        .iter()
        .map(|finding| {
            let path = finding["path"].as_str().unwrap();
            let content = fs::read_to_string(root.join(path)).unwrap();
            let start = finding["byteStart"].as_u64().unwrap() as usize;
            let end = finding["byteEnd"].as_u64().unwrap() as usize;
            format!(
                "{path}:{}:{} {} {}",
                finding["line"],
                finding["column"],
                finding["ruleId"].as_str().unwrap(),
                &content[start..end]
            )
        })
        .collect()
}

/// Runs `check` in both modes, human and JSON, asserts exit 2 with the same
/// error and a JSON result that reports no findings and an error outcome,
/// so it can never be read as a pass. Returns the error.
fn unjudged(root: &Path, policy: &[u8], sha: &str) -> String {
    let mut errors = Vec::new();
    for mode in [&["check"][..], &["check", "--commit", sha][..]] {
        let human = cli(mode, policy, root);
        assert_eq!(human.status.code(), Some(2), "{human:?}");
        assert!(human.stdout.is_empty(), "{human:?}");
        errors.push(String::from_utf8(human.stderr).unwrap());

        let output = cli(&[mode, &["--format", "json"][..]].concat(), policy, root);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["exitCode"], 2);
        assert_eq!(result["outcome"], "error");
        assert_eq!(result["findings"], json!([]));
        assert!(!result["diagnostics"].as_array().unwrap().is_empty());
    }
    assert_eq!(errors[0], errors[1]);
    errors.remove(0)
}

const PIN: &str = "@0123456789abcdef0123456789abcdef01234567";

/// Every `uses` of a step pins a full commit SHA: once along a fixed path
/// and once with a `descendant` segment.
fn pinned() -> Vec<u8> {
    let assert = json!({ "kind": "matches", "pattern": "@[0-9a-f]{40}$" });
    policy(&[
        rule(
            "ci/pinned",
            json!([
                { "key": "jobs" }, { "each": "mapping" }, { "key": "steps" },
                { "each": "sequence", "where": { "key": "uses", "matches": "^actions/" } },
                { "key": "uses" }
            ]),
            assert.clone(),
        ),
        rule(
            "ci/pinned-anywhere",
            json!([{ "descendant": "uses" }]),
            assert,
        ),
    ])
}

/// A list shared by three jobs: written in the first, named by an alias in
/// the other two. `checkout` is the version of its first step.
fn shared(checkout: &str) -> String {
    format!(
        "env: &env {{CI: \"true\"}}\n\
         jobs:\n\
         \x20 build:\n\
         \x20   env: *env\n\
         \x20   steps: &steps\n\
         \x20     - uses: actions/checkout{checkout}\n\
         \x20     - uses: actions/cache{PIN}\n\
         \x20     - run: make\n\
         \x20 test:\n\
         \x20   env: *env\n\
         \x20   steps: *steps\n\
         \x20 lint:\n\
         \x20   steps: *steps\n"
    )
}

#[test]
fn a_shared_list_is_judged_once_at_its_authored_node() {
    let policy = pinned();
    let (repo, sha) = checkout(&[("w.yml", &shared(PIN))]);
    assert_eq!(findings(repo.path(), &policy, &sha), Vec::<String>::new());

    // One unpinned step in the anchored list is reached directly and through
    // two aliases, by both rules, and is one finding per rule at the scalar.
    let (repo, sha) = checkout(&[("w.yml", &shared("@v4"))]);
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        [
            "w.yml:6:15 ci/pinned actions/checkout@v4",
            "w.yml:6:15 ci/pinned-anywhere actions/checkout@v4",
        ]
    );
}

#[test]
fn an_individually_reused_step_is_judged_at_its_authored_node() {
    let policy = pinned();
    let content = |checkout: &str| {
        format!(
            "jobs:\n\
             \x20 build:\n\
             \x20   steps:\n\
             \x20     - &checkout {{uses: actions/checkout{checkout}, with: {{depth: 1}}}}\n\
             \x20     - run: make\n\
             \x20 test:\n\
             \x20   steps:\n\
             \x20     - *checkout\n\
             \x20     - run: make test\n\
             \x20 docs:\n\
             \x20   steps: [run: make docs, *checkout]\n"
        )
    };
    let (repo, sha) = checkout(&[("w.yml", &content(PIN))]);
    assert_eq!(findings(repo.path(), &policy, &sha), Vec::<String>::new());

    let (repo, sha) = checkout(&[("w.yml", &content("@v4"))]);
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        [
            "w.yml:4:26 ci/pinned actions/checkout@v4",
            "w.yml:4:26 ci/pinned-anywhere actions/checkout@v4",
        ]
    );

    // A filter and an assertion read the step through the alias too: has-path
    // finds `with.depth` in every job, so nothing is reported.
    let policy = policy_of(rule(
        "ci/depth",
        json!([
            { "key": "jobs" }, { "each": "mapping" }, { "key": "steps" },
            { "each": "sequence", "where": { "key": "uses", "matches": "^actions/checkout" } }
        ]),
        json!({ "kind": "has-path", "path": [{ "key": "with" }, { "key": "depth" }] }),
    ));
    assert_eq!(findings(repo.path(), &policy, &sha), Vec::<String>::new());
}

fn policy_of(rule: Value) -> Vec<u8> {
    policy(&[rule])
}

/// Aliases that a rule's path or walk passes without a match change nothing,
/// and an alias the path never reaches is not read at all.
#[test]
fn unrelated_aliases_pass() {
    let content = "\
defaults: &defaults {retries: 3, labels: [a, b]}
matrix: &os [ubuntu, macos]
jobs:
  build:
    config: *defaults
    os: *os
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567
  test:
    config: *defaults
    steps: []
";
    let (repo, sha) = checkout(&[("w.yml", content)]);
    assert_eq!(findings(repo.path(), &pinned(), &sha), Vec::<String>::new());
    let os = policy(&[
        rule(
            "ci/os",
            json!([{ "key": "jobs" }, { "key": "build" }, { "key": "os" }]),
            json!({ "kind": "contains", "value": "macos" }),
        ),
        rule(
            "ci/labels",
            json!([{ "descendant": "labels" }]),
            json!({ "kind": "contains", "value": "a" }),
        ),
    ]);
    assert_eq!(findings(repo.path(), &os, &sha), Vec::<String>::new());
}

/// Each logical selection is evaluated in its own context before identical
/// findings are merged: a finding about the anchored node itself is one
/// finding, while a finding at the key that selected it is one per key.
#[test]
fn each_selection_is_evaluated_in_its_own_context() {
    let content = "\
jobs:
  base: &job
    runs-on: ubuntu-24.04
    extra: true
  a: *job
  b: *job
";
    let (repo, sha) = checkout(&[("w.yml", content)]);
    let jobs = json!([{ "key": "jobs" }, { "each": "mapping" }]);
    let policy = policy(&[
        rule(
            "c/keys",
            jobs.clone(),
            json!({ "kind": "exact-keys", "keys": ["runs-on", "timeout-minutes"] }),
        ),
        rule(
            "c/runner",
            json!([{ "key": "jobs" }, { "each": "mapping" }, { "key": "runs-on" }]),
            json!({ "kind": "equals", "value": "ubuntu-22.04" }),
        ),
        rule(
            "c/extra",
            json!([{ "descendant": "extra" }]),
            json!({ "kind": "absent" }),
        ),
    ]);
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        [
            // The missing key, once per selecting key: base, a and b.
            "w.yml:2:3 c/keys base",
            "w.yml:3:14 c/runner ubuntu-24.04",
            // The extra key and the selected value exist once, as written.
            "w.yml:4:5 c/extra extra",
            "w.yml:4:5 c/keys extra",
            "w.yml:5:3 c/keys a",
            "w.yml:6:3 c/keys b",
        ]
    );

    // A filter keeps an entry by its own content, whichever alias reached
    // it, and a selection's next steps start from the node it names.
    let content = "\
envs:
  prod: &prod {name: prod, region: eu}
  dev: {name: dev, region: us}
  primary: *prod
  fallback: *prod
";
    let (repo, sha) = checkout(&[("e.yml", content)]);
    let policy = policy_of(rule(
        "c/region",
        json!([{ "key": "envs" }, { "each": "mapping", "where": { "key": "name", "equals": "prod" } }]),
        json!({ "kind": "has-key", "key": "zone" }),
    ));
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        [
            "e.yml:2:3 c/region prod",
            "e.yml:4:3 c/region primary",
            "e.yml:5:3 c/region fallback",
        ]
    );
}

/// Anchors belong to their document: each document's alias names its own
/// anchor, the latest one of that name, and an alias to an anchor of an
/// earlier document cannot be judged.
#[test]
fn anchors_are_local_to_their_document() {
    let policy = policy_of(rule(
        "d/mode",
        json!([{ "key": "mode" }]),
        json!({ "kind": "equals", "value": "safe" }),
    ));
    let content = "\
base: &m safe
mode: *m
---
base: &m unsafe
other: &m safe
mode: *m
---
base: &m unsafe
mode: *m
";
    let (repo, sha) = checkout(&[("m.yml", content)]);
    // A scalar's span covers its source form, the anchor included.
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        ["m.yml:8:7 d/mode &m unsafe"]
    );

    let (repo, sha) = checkout(&[("m.yml", "base: &m safe\n---\nmode: *m\n")]);
    let error = unjudged(repo.path(), &policy, &sha);
    assert!(
        error.contains(
            "[d/mode] m.yml: the YAML alias near 3:7 names no anchor earlier in its document; \
             anchors are local to their document"
        ),
        "{error}"
    );
    let (repo, sha) = checkout(&[("m.yml", "mode: *m\nbase: &m safe\n")]);
    let error = unjudged(repo.path(), &policy, &sha);
    assert!(
        error.contains("[d/mode] m.yml: cannot parse as YAML near 1:7: while parsing node, found unknown anchor (an alias needs an anchor earlier in the same document)"),
        "{error}"
    );
}

/// An alias inside the node its anchor names makes that node contain itself,
/// and only such an alias can lead a path back to a node it passed. A path
/// or a walk that follows it exits 2, wherever the walk started; a path that
/// never follows it passes.
#[test]
fn cyclic_traversal_cannot_be_judged() {
    let content = "\
node: &n
  name: root
  child:
    name: leaf
    parent: *n
";
    let (repo, sha) = checkout(&[("c.yml", content)]);
    let leaf = policy_of(rule(
        "c/leaf",
        json!([{ "key": "node" }, { "key": "child" }, { "key": "name" }]),
        json!({ "kind": "equals", "value": "leaf" }),
    ));
    assert_eq!(findings(repo.path(), &leaf, &sha), Vec::<String>::new());

    let cycle = "follows the YAML alias at 5:13 into its anchored node at 1:7, which contains \
                 the alias, so the structure is cyclic; break the cycle or narrow the path scope";
    for path in [
        json!([{ "key": "node" }, { "key": "child" }, { "key": "parent" }]),
        json!([{ "descendant": "missing" }]),
        json!([{ "key": "node" }, { "key": "child" }, { "descendant": "name" }]),
    ] {
        let policy = policy_of(rule("c/cycle", path, json!({ "kind": "present" })));
        let error = unjudged(repo.path(), &policy, &sha);
        assert!(
            error.contains(&format!("[c/cycle] c.yml: the structure path {cycle}")),
            "{error}"
        );
    }

    // The alias inside `a` is a cycle however the path reaches it, here
    // through another alias, before the path has come back to any node.
    let content = "\
a: &a {next: &b {name: b, back: *a}}
start: *b
";
    let (repo, sha) = checkout(&[("c.yml", content)]);
    for path in [
        json!([{ "key": "start" }, { "key": "back" }, { "key": "next" }, { "key": "name" }]),
        json!([{ "key": "start" }, { "key": "back" }]),
    ] {
        let policy = policy_of(rule("c/back", path, json!({ "kind": "present" })));
        let error = unjudged(repo.path(), &policy, &sha);
        assert!(
            error.contains("[c/back] c.yml: the structure path follows the YAML alias at 1:33 into its anchored node at 1:4"),
            "{error}"
        );
    }
    // The alias `start` names `b`, which does not contain it.
    let name = policy_of(rule(
        "c/name",
        json!([{ "key": "start" }, { "key": "name" }]),
        json!({ "kind": "equals", "value": "b" }),
    ));
    assert_eq!(findings(repo.path(), &name, &sha), Vec::<String>::new());
}

/// A list of `width` copies of `item`, then levels whose every item is an
/// alias to the level below, so the last level stands for `width^levels`
/// scalars in a file of a few hundred bytes.
fn laughs(levels: usize, width: usize) -> String {
    let mut content = format!("l0: &l0 [{}]\n", vec!["x"; width].join(", "));
    for level in 1..=levels {
        let below = format!("*l{}", level - 1);
        content += &format!(
            "l{level}: &l{level} [{}]\n",
            vec![below.as_str(); width].join(", ")
        );
    }
    content
}

/// Repeated references are read again each time, never copied, and every
/// read counts against the file's budget, so an exponential expansion exits
/// 2 quickly instead of passing or running away.
#[test]
fn repeated_references_count_against_the_traversal_budget() {
    let (repo, sha) = checkout(&[("l.yml", &laughs(8, 10))]);
    let cases = [
        (
            json!([{ "descendant": "missing" }]),
            "the structure check reads more than 12800000 nodes in the file, counting a node \
             again each time a YAML alias leads to it",
        ),
        (
            json!([
                { "key": "l8" }, { "each": "sequence" }, { "each": "sequence" },
                { "each": "sequence" }, { "each": "sequence" }, { "each": "sequence" },
                { "each": "sequence" }
            ]),
            "the structure path selects more than 200000 nodes in one segment through YAML aliases",
        ),
    ];
    for (path, message) in cases {
        let policy = policy_of(rule(
            "b/laughs",
            path,
            json!({ "kind": "equals", "value": "x" }),
        ));
        let started = Instant::now();
        let error = unjudged(repo.path(), &policy, &sha);
        assert!(
            error.contains(&format!("[b/laughs] l.yml: {message}")),
            "{error}"
        );
        assert!(started.elapsed() < Duration::from_secs(60), "{error}");
    }
    // A path that reads little of the same file is judged, through eight
    // aliases, at the authored scalar.
    let mut path = vec![json!({ "key": "l8" })];
    path.extend(vec![json!({ "index": 0 }); 9]);
    let narrow = policy_of(rule(
        "b/laughs",
        json!(path),
        json!({ "kind": "equals", "value": "y" }),
    ));
    assert_eq!(
        findings(repo.path(), &narrow, &sha),
        ["l.yml:1:10 b/laughs x"]
    );

    // An anchored mapping of 120,001 nodes named by four aliases stands for
    // more nodes than a file may hold, so a copy would exceed the node limit.
    // Following the aliases reads it in place, every time.
    let keys: String = (0..60_000).map(|i| format!("k{i}: v\n")).collect();
    let big = format!(
        "big: &big\n{}\na: *big\nb: *big\nc: *big\nd: *big\n",
        keys.lines()
            .map(|line| format!("  {line}\n"))
            .collect::<String>()
    );
    let (repo, sha) = checkout(&[("big.yml", &big)]);
    let policy = policy(&[
        rule(
            "b/last",
            json!([{ "key": "d" }, { "key": "k59999" }]),
            json!({ "kind": "equals", "value": "v" }),
        ),
        rule(
            "b/each",
            json!([{ "each": "mapping" }, { "key": "k59999" }]),
            json!({ "kind": "equals", "value": "w" }),
        ),
        rule(
            "b/walk",
            json!([{ "descendant": "k0" }]),
            json!({ "kind": "equals", "value": "w" }),
        ),
    ]);
    let started = Instant::now();
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        ["big.yml:2:7 b/walk v", "big.yml:60001:11 b/each v"]
    );
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// Aliases nested in aliases deepen the logical path; past 128 levels the
/// path cannot be judged even though the file as written is shallow.
#[test]
fn aliases_cannot_nest_past_the_depth_limit() {
    let chain = |levels: usize| {
        let mut content = String::from("l0: &l0 [x]\n");
        for level in 1..levels {
            content += &format!("l{level}: &l{level} [*l{}]\n", level - 1);
        }
        content
    };
    let policy = policy_of(rule(
        "d/deep",
        json!([{ "descendant": "missing" }]),
        json!({ "kind": "absent" }),
    ));
    let (repo, sha) = checkout(&[("d.yml", &chain(127))]);
    assert_eq!(findings(repo.path(), &policy, &sha), Vec::<String>::new());
    let (repo, sha) = checkout(&[("d.yml", &chain(128))]);
    let error = unjudged(repo.path(), &policy, &sha);
    assert!(
        error.contains("[d/deep] d.yml: the structure path nests deeper than 128 levels through the YAML alias at 2:10"),
        "{error}"
    );
}

/// Following aliases adds no `<<` merge semantics: a mapping with a merge
/// key exits 2 when a step, filter, assertion or walk looks up its keys,
/// whether the mapping is written out or reached through an alias.
#[test]
fn merge_keys_stay_unsupported() {
    let content = "\
base: &base {timeout-minutes: 5}
merged: &merged
  <<: *base
  runs-on: x
jobs:
  a: *merged
";
    let (repo, sha) = checkout(&[("m.yml", content)]);
    for path in [
        json!([{ "key": "merged" }, { "key": "runs-on" }]),
        json!([{ "key": "jobs" }, { "key": "a" }, { "key": "runs-on" }]),
        json!([{ "descendant": "timeout-minutes" }]),
    ] {
        let policy = policy_of(rule("m/merge", path, json!({ "kind": "present" })));
        let error = unjudged(repo.path(), &policy, &sha);
        assert!(
            error.contains(
                "[m/merge] m.yml: the structure path reaches a mapping with a << merge key at 2:9"
            ),
            "{error}"
        );
    }
    let policy = policy_of(rule(
        "m/base",
        json!([{ "key": "base" }]),
        json!({ "kind": "has-key", "key": "timeout-minutes" }),
    ));
    assert_eq!(findings(repo.path(), &policy, &sha), Vec::<String>::new());
}

/// A YAML extract follows aliases like a structured rule, and a value
/// reached through several aliases is one reference at its authored node.
#[test]
fn extracts_follow_aliases_and_take_each_authored_node_once() {
    let rule = json!({
        "id": "pkg/files-exist",
        "kind": "consistency",
        "paths": ["pkg/**"],
        "consistency": {
            "form": "path-exists",
            "source": {
                "name": "groups",
                "paths": ["pkg/groups.yml"],
                "extract": { "from": "yaml", "path": [{ "key": "groups" }, { "each": "mapping" }, { "each": "sequence" }], "take": "value" }
            },
            "base": "root"
        },
        "remediation": "List only files that exist.",
        "fixtures": [{
            "files": [
                { "path": "pkg/groups.yml", "content": "groups:\n  a: &a [pkg/a.txt]\n  b: *a\n" },
                { "path": "pkg/a.txt" }
            ],
            "expectFindings": []
        }]
    });
    let content = "\
groups:
  core: &core [pkg/a.txt, pkg/gone.txt]
  web: *core
  cli: *core
";
    let (repo, sha) = checkout(&[("pkg/groups.yml", content), ("pkg/a.txt", "")]);
    let policy = policy_of(rule);
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        ["pkg/groups.yml:2:27 pkg/files-exist pkg/gone.txt"]
    );
}

/// An alias used as a key has the text of its anchored scalar, so a key
/// segment selects through it and a key repeated through an alias is a
/// duplicate key.
#[test]
fn alias_keys_have_their_anchored_text() {
    let policy = policy_of(rule(
        "k/image",
        json!([{ "key": "services" }, { "each": "mapping" }, { "key": "image" }]),
        json!({ "kind": "matches", "pattern": "@sha256:" }),
    ));
    let content = "\
services:
  web: {&image image: nginx@sha256:0}
  api: {*image : api:latest}
";
    let (repo, sha) = checkout(&[("s.yml", content)]);
    assert_eq!(
        findings(repo.path(), &policy, &sha),
        ["s.yml:3:18 k/image api:latest"]
    );

    let (repo, sha) = checkout(&[("s.yml", "services:\n  web: {&k image: a, *k : b}\n")]);
    let error = unjudged(repo.path(), &policy, &sha);
    assert!(
        error.contains("[k/image] s.yml: duplicate YAML key \"image\" at 2:22"),
        "{error}"
    );
}
