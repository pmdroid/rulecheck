//! Bounded cross-file consistency rules: normalization, duplicates, empty
//! scopes, symlinks, path traversal, deterministic findings and limits, with
//! the same result in a working-tree check and an exact-commit check.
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

/// Stages everything, commits and returns the commit.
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
            "Consistency fixture",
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

fn policy(rule: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({ "version": 1, "rules": [rule] })).unwrap()
}

/// Flags documented in docs/*.md must be the keys of config/*.json.
fn flags() -> Value {
    json!({
        "id": "docs/flags-match-config",
        "kind": "consistency",
        "paths": ["docs/*.md", "config/*.json"],
        "consistency": {
            "form": "same-values",
            "left": { "name": "documented", "paths": ["docs/*.md"], "extract": "(?m)^- `([^`]*)`" },
            "right": { "name": "configured", "paths": ["config/*.json"], "extract": "\"([^\"]*)\"\\s*:" }
        },
        "remediation": "Keep docs and config in step.",
        "fixtures": [{
            "files": [
                { "path": "docs/flags.md", "content": "- `a`\n" },
                { "path": "config/flags.json", "content": "{\"a\": 1}" }
            ],
            "expectFindings": []
        }]
    })
}

/// Every `include:` line of a manifest names a file under pkg/.
fn manifest(base: &str) -> Value {
    let reference = if base == "root" { "pkg/a.txt" } else { "a.txt" };
    json!({
        "id": "pkg/manifest-files-exist",
        "kind": "consistency",
        "paths": ["pkg/**"],
        "consistency": {
            "form": "path-exists",
            "source": { "name": "manifest", "paths": ["pkg/**/MANIFEST"], "extract": "(?m)^include:(.*)$" },
            "base": base
        },
        "remediation": "List only files that exist.",
        "fixtures": [{
            "files": [
                { "path": "pkg/MANIFEST", "content": format!("include: {reference}\n") },
                { "path": "pkg/a.txt" }
            ],
            "expectFindings": []
        }]
    })
}

/// Runs the human and JSON checks in both modes and asserts they agree.
/// Returns the human stdout and the JSON findings.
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
    let mut tree: Value = serde_json::from_str(&json_tree).unwrap();
    let exact: Value = serde_json::from_str(&json_exact).unwrap();
    let schema: Value = serde_json::from_str(include_str!("../schema/result-v1.json")).unwrap();
    assert_eq!(common::violations(&schema, &tree), Vec::<String>::new());
    assert_eq!(tree["findings"], exact["findings"]);
    assert_eq!(tree["diagnostics"], exact["diagnostics"]);
    let (stdout, stderr) = run(cli(&["check"], policy, root), code);
    (stdout, stderr, tree["findings"].take())
}

#[test]
fn rule_and_fixture_shapes_match_the_schema() {
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    for rule in [flags(), manifest("root"), manifest("file")] {
        let bytes = policy(rule);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
        let root = Path::new(ROOT);
        assert_eq!(run(cli(&["validate"], &bytes, root), 0).0, "");
        assert_eq!(
            run(cli(&["test"], &bytes, root), 0).0,
            "1 fixtures passed\n"
        );
    }
    // A text-style fixture on a consistency rule, and a consistency fixture on
    // a text rule, are refused by both.
    let mut text_fixture = flags();
    text_fixture["fixtures"] = json!([{ "path": "docs/a.md", "content": "", "expect": null }]);
    let mut text_rule = json!({
        "id": "x/y", "kind": "text", "paths": ["**"], "remediation": "r",
        "pattern": { "kind": "literal", "value": "x" },
        "fixtures": [{ "files": [{ "path": "a", "content": "" }], "expectFindings": [] }]
    });
    for (rule, message) in [
        (
            text_fixture,
            "consistency fixtures take files and expectFindings",
        ),
        (
            text_rule.take(),
            "files and expectFindings are for consistency rules",
        ),
    ] {
        let bytes = policy(rule);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_ne!(common::violations(&schema, &value), Vec::<String>::new());
        let stderr = run(cli(&["validate"], &bytes, Path::new(ROOT)), 2).1;
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn invalid_consistency_blocks_are_refused() {
    let root = Path::new(ROOT);
    let cases: Vec<(Value, &str)> = vec![
        (json!("([a-z]+)-([0-9]+)"), "exactly one capture group"),
        (json!("[a-z]+"), "exactly one capture group"),
        (json!("("), "invalid extract regex"),
    ];
    for (extract, message) in cases {
        let mut rule = flags();
        rule["consistency"]["left"]["extract"] = extract;
        let stderr = run(cli(&["validate"], &policy(rule), root), 2).1;
        assert!(stderr.contains(message), "{stderr}");
    }
    let mut same_name = flags();
    same_name["consistency"]["right"]["name"] = json!("documented");
    let stderr = run(cli(&["validate"], &policy(same_name), root), 2).1;
    assert!(stderr.contains("both named \"documented\""), "{stderr}");
    let mut missing = flags();
    missing.as_object_mut().unwrap().remove("consistency");
    let stderr = run(cli(&["validate"], &policy(missing), root), 2).1;
    assert!(stderr.contains("require a consistency block"), "{stderr}");
    let mut wrong_kind = flags();
    wrong_kind["kind"] = json!("forbidden-path");
    let stderr = run(cli(&["validate"], &policy(wrong_kind), root), 2).1;
    assert!(stderr.contains("only they take one"), "{stderr}");
    let mut skip = flags();
    skip["skipIfContent"] = json!({ "kind": "literal", "value": "x", "firstBytes": 10 });
    let stderr = run(cli(&["validate"], &policy(skip), root), 2).1;
    assert!(stderr.contains("take no skipIfContent"), "{stderr}");
}

#[test]
fn values_are_trimmed_deduplicated_and_reported_once_at_their_first_occurrence() {
    let repo = repo(&[
        // " beta " is trimmed, "" is dropped, "gamma" appears twice.
        ("docs/a.md", "- ` beta `\n- ``\n- `gamma`\n"),
        ("docs/b.md", "- `gamma`\n- `alpha`\n"),
        ("config/one.json", "{\"beta\": 1, \"delta\": 2}"),
        ("config/two.json", "{\"alpha\": 1, \"delta\": 3}"),
        // Outside the rule's paths: never read.
        ("notes/x.md", "- `zeta`\n"),
    ]);
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(flags()), 1);
    assert_eq!(
        stdout,
        "config/one.json:1:14: [docs/flags-match-config] \"delta\" is in configured but not in documented. Keep docs and config in step.\n\
         docs/a.md:3:4: [docs/flags-match-config] \"gamma\" is in documented but not in configured. Keep docs and config in step.\n"
    );
    assert_eq!(stderr, "");
    assert_eq!(
        findings[0]["message"],
        json!("\"delta\" is in configured but not in documented.")
    );
    assert_eq!(findings[0]["byteStart"], json!(13));
    assert_eq!(findings[0]["byteEnd"], json!(18));
    // --all-matches reports the same findings: each missing value once.
    let all = run(
        cli(&["check", "--all-matches"], &policy(flags()), repo.path()),
        1,
    )
    .0;
    assert_eq!(all, stdout);
}

#[test]
fn a_scope_with_no_file_cannot_be_judged_in_either_mode() {
    let repo = repo(&[("docs/flags.md", "- `a`\n"), ("src/main.rs", "")]);
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(flags()), 2);
    assert_eq!(stdout, "");
    assert_eq!(findings, json!([]));
    assert_eq!(
        stderr,
        "[docs/flags-match-config] empty consistency scope \"configured\": no file of the rule's \
inventory matches it; track a matching file or update the scope's path globs\n\
rulecheck: one or more consistency rules have a scope that matched no repository files\n"
    );
    // A scope whose files hold no values is judged: the other side's values
    // are all missing from it.
    write(repo.path(), "config/flags.json", "{}");
    let (stdout, ..) = both_modes(repo.path(), &policy(flags()), 1);
    assert_eq!(
        stdout,
        "docs/flags.md:1:4: [docs/flags-match-config] \"a\" is in documented but not in configured. Keep docs and config in step.\n"
    );
}

#[test]
fn references_resolve_from_the_root_or_the_file_and_never_leave_the_repository() {
    let manifest_text = "include: a.txt\n\
include: ./sub/../a.txt\n\
include: sub/b.txt\n\
include: missing.txt\n\
include: ../outside.txt\n\
include: ../../../etc/passwd\n\
include: /etc/passwd\n\
include: sub//b.txt\n\
include: .git/config\n\
include: sub\\b.txt\n";
    let repo = repo(&[
        ("pkg/MANIFEST", manifest_text),
        ("pkg/a.txt", ""),
        ("pkg/sub/b.txt", ""),
        // In the repository but outside the rule's paths, so not in its inventory.
        ("outside.txt", ""),
    ]);
    let (stdout, _, findings) = both_modes(repo.path(), &policy(manifest("file")), 1);
    let lines: Vec<_> = stdout.lines().collect();
    let r = "List only files that exist.";
    assert_eq!(
        lines,
        [
            format!(
                "pkg/MANIFEST:4:10: [pkg/manifest-files-exist] \"missing.txt\" resolves to pkg/missing.txt, which is not in the selected inventory. {r}"
            ),
            format!(
                "pkg/MANIFEST:5:10: [pkg/manifest-files-exist] \"../outside.txt\" resolves to outside.txt, which is not in the selected inventory. {r}"
            ),
            format!(
                "pkg/MANIFEST:6:10: [pkg/manifest-files-exist] \"../../../etc/passwd\" climbs above the repository root; a reference must name a file inside the repository. {r}"
            ),
            format!(
                "pkg/MANIFEST:7:10: [pkg/manifest-files-exist] \"/etc/passwd\" is absolute; a reference must name a file inside the repository. {r}"
            ),
            format!(
                "pkg/MANIFEST:8:10: [pkg/manifest-files-exist] \"sub//b.txt\" has an empty path segment; a reference must name a file inside the repository. {r}"
            ),
            format!(
                "pkg/MANIFEST:9:10: [pkg/manifest-files-exist] \".git/config\" names a .git directory; a reference must name a file inside the repository. {r}"
            ),
            format!(
                "pkg/MANIFEST:10:10: [pkg/manifest-files-exist] \"sub\\b.txt\" contains a backslash or control character; a reference must name a file inside the repository. {r}"
            ),
        ]
    );
    assert_eq!(findings.as_array().unwrap().len(), 7);

    // From the root, the same manifest names root-relative paths.
    let mut root_rule = manifest("root");
    root_rule["paths"] = json!(["pkg/**", "a.txt"]);
    write(
        repo.path(),
        "pkg/MANIFEST",
        "include: pkg/a.txt\ninclude: a.txt\ninclude: ../a.txt\n",
    );
    let (stdout, ..) = both_modes(repo.path(), &policy(root_rule), 1);
    assert_eq!(
        stdout,
        format!(
            "pkg/MANIFEST:2:10: [pkg/manifest-files-exist] a.txt is not in the selected inventory. {r}\n\
             pkg/MANIFEST:3:10: [pkg/manifest-files-exist] \"../a.txt\" climbs above the repository root; a reference must name a file inside the repository. {r}\n"
        )
    );
}

#[cfg(unix)]
#[test]
fn a_symlink_in_scope_cannot_be_judged_in_either_mode() {
    let repo = repo(&[("pkg/MANIFEST", "include: a.txt\n"), ("pkg/real.txt", "")]);
    std::os::unix::fs::symlink("real.txt", repo.path().join("pkg/a.txt")).unwrap();
    let message = "rulecheck: [pkg/manifest-files-exist] pkg/a.txt: a symlink or submodule is in \
the scope of a consistency rule, which judges regular files only; exclude it\n";
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(manifest("file")), 2);
    assert_eq!(stdout, "");
    assert_eq!(stderr, message);

    // Excluded, the symlink is outside the inventory, so the reference to it
    // is missing in both modes.
    let mut excluded = manifest("file");
    excluded["exclude"] = json!(["pkg/a.txt"]);
    let (stdout, ..) = both_modes(repo.path(), &policy(excluded), 1);
    assert_eq!(
        stdout,
        "pkg/MANIFEST:1:10: [pkg/manifest-files-exist] \"a.txt\" resolves to pkg/a.txt, which is not \
in the selected inventory. List only files that exist.\n"
    );
}

#[test]
fn a_scope_over_its_value_limit_cannot_be_judged() {
    // Exactly 10,000 distinct values on each side are judged, even with every
    // value repeated; one more distinct value on either side is not.
    let values = |count: usize| -> Vec<String> { (0..count).map(|n| format!("v{n}")).collect() };
    let docs = |values: &[String]| -> String {
        values
            .iter()
            .chain(values)
            .map(|value| format!("- `{value}`\n"))
            .collect()
    };
    let config = |values: &[String]| -> String {
        let keys: Vec<_> = values
            .iter()
            .map(|value| format!("\"{value}\": 1"))
            .collect();
        format!("{{{}}}", keys.join(", "))
    };
    let limit = values(10_000);
    let repo = repo(&[
        ("docs/flags.md", &docs(&limit)),
        ("config/flags.json", &config(&limit)),
    ]);
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(flags()), 0);
    assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));

    let over = values(10_001);
    write(repo.path(), "docs/flags.md", &docs(&over));
    let (_, stderr, _) = both_modes(repo.path(), &policy(flags()), 2);
    assert!(
        stderr.starts_with(
            "rulecheck: [docs/flags-match-config] scope \"documented\" extracted more than 10000 \
distinct values; narrow its paths or tighten the extract regex\n"
        ),
        "{stderr}"
    );
    write(repo.path(), "docs/flags.md", &docs(&limit));
    write(repo.path(), "config/flags.json", &config(&over));
    let (_, stderr, _) = both_modes(repo.path(), &policy(flags()), 2);
    assert!(
        stderr.starts_with(
            "rulecheck: [docs/flags-match-config] scope \"configured\" extracted more than 10000 \
distinct values; narrow its paths or tighten the extract regex\n"
        ),
        "{stderr}"
    );

    write(repo.path(), "config/flags.json", &config(&limit));
    let long = format!("- `{}`\n", "x".repeat(1025));
    write(repo.path(), "docs/flags.md", &long);
    let (_, stderr, _) = both_modes(repo.path(), &policy(flags()), 2);
    assert!(stderr.contains("longer than 1024 bytes"), "{stderr}");
}

/// Every category directory under items/ must be listed in
/// config/categories.txt. The category comes from the file's path, so one
/// category with many files gives many copies of one value.
fn categories() -> Value {
    json!({
        "id": "items/categories-listed",
        "kind": "consistency",
        "paths": ["items/**", "config/categories.txt"],
        "consistency": {
            "form": "subset",
            "left": {
                "name": "categories",
                "paths": ["items/**"],
                "extract": { "from": "path", "pattern": "^items/([^/]+)/" }
            },
            "right": { "name": "listed", "paths": ["config/categories.txt"], "extract": "(?m)^(.*)$" }
        },
        "remediation": "List the category.",
        "fixtures": [{
            "files": [
                { "path": "items/a/one.txt" },
                { "path": "config/categories.txt", "content": "a\n" }
            ],
            "expectFindings": []
        }]
    })
}

#[test]
fn one_value_repeated_across_many_files_counts_once() {
    // 10,001 files in category a, and category b only in a nested directory.
    let repo = repo(&[("config/categories.txt", "a\n")]);
    for n in 0..10_001 {
        write(repo.path(), &format!("items/a/{n:05}.txt"), "");
    }
    write(repo.path(), "items/b/deep/nested/only.txt", "");
    write(repo.path(), "items/b/deep/nested/second.txt", "");
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(categories()), 1);
    assert_eq!(
        stdout,
        "items/b/deep/nested/only.txt:1:1: [items/categories-listed] \"b\" is in categories but \
not in listed. List the category.\n"
    );
    assert_eq!(stderr, "");
    assert_eq!(findings.as_array().unwrap().len(), 1);

    write(repo.path(), "config/categories.txt", "a\nb\n");
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(categories()), 0);
    assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));
}

/// Every `[tag]` used in notes/ must be declared in tags.txt, and the other
/// way round.
fn tags(form: &str) -> Value {
    json!({
        "id": "notes/tags-declared",
        "kind": "consistency",
        "paths": ["notes/**", "tags.txt"],
        "consistency": {
            "form": form,
            "left": { "name": "used", "paths": ["notes/**"], "extract": "\\[([^\\]]*)\\]" },
            "right": { "name": "declared", "paths": ["tags.txt"], "extract": "(?m)^(.*)$" }
        },
        "remediation": "Declare the tag.",
        "fixtures": [{
            "files": [
                { "path": "notes/a.md", "content": "[x]\n" },
                { "path": "tags.txt", "content": "x\n" }
            ],
            "expectFindings": []
        }]
    })
}

#[test]
fn one_value_repeated_in_one_file_counts_once_and_is_reported_at_its_first_occurrence() {
    // 30,000 copies of [common] in one file. [rare] first appears after a
    // multibyte character on line 2, then again on many later lines and in a
    // later file.
    let mut notes = String::from("[common]\nü [rare] [common]\n");
    for _ in 0..15_000 {
        notes.push_str("[common] [rare] [common]\n");
    }
    let repo = repo(&[
        ("notes/a.md", &notes),
        ("notes/b.md", "[rare]\n"),
        ("tags.txt", "common\nunused\n"),
    ]);
    let rare = "notes/a.md:2:4: [notes/tags-declared] \"rare\" is in used but not in declared. \
Declare the tag.\n";
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(tags("subset")), 1);
    assert_eq!(stdout, rare);
    assert_eq!(stderr, "");
    assert_eq!(findings[0]["byteStart"], json!(13));
    assert_eq!(findings[0]["byteEnd"], json!(17));

    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(tags("same-values")), 1);
    assert_eq!(
        stdout,
        format!(
            "{rare}tags.txt:2:1: [notes/tags-declared] \"unused\" is in declared but not in used. \
Declare the tag.\n"
        )
    );
    assert_eq!(stderr, "");
    assert_eq!(findings[0]["byteStart"], json!(13));

    write(repo.path(), "tags.txt", "common\nrare\n");
    for form in ["subset", "same-values"] {
        let (stdout, stderr, _) = both_modes(repo.path(), &policy(tags(form)), 0);
        assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));
    }
}

#[test]
fn repeated_extraction_attempts_exhaust_the_work_budget() {
    // Every [x] is one attempt, and a file holds at most 1 MiB, so the budget
    // is spent by repeats within each file and across files. 1,000,000
    // attempts in one scope are judged; one more exits 2 instead of passing on
    // the values seen so far.
    let repeats = |count: usize| "[x]".repeat(count);
    let repo = repo(&[("tags.txt", "x\n")]);
    for file in ["a", "b", "c", "d"] {
        write(repo.path(), &format!("notes/{file}.md"), &repeats(250_000));
    }
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(tags("same-values")), 0);
    assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));

    write(repo.path(), "notes/d.md", &repeats(250_001));
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(tags("same-values")), 2);
    assert_eq!(stdout, "");
    assert_eq!(findings, json!([]));
    assert!(
        stderr.starts_with(
            "rulecheck: [notes/tags-declared] scope \"used\" made more than 1000000 extraction \
attempts, repeated values included, which is its work budget; narrow its paths or tighten the \
extract regex\n"
        ),
        "{stderr}"
    );
}

#[test]
fn each_missing_reference_is_reported_whichever_directory_holds_the_file() {
    // Two nested directories both reference local.txt; only one holds it.
    // The result names only the directory without it, whichever directory
    // comes first in the inventory or in a fixture's file list.
    let r = "List only files that exist.";
    for (holder, other) in [("one", "two"), ("two", "one")] {
        let repo = repo(&[
            ("pkg/one/MANIFEST", "include: local.txt\n"),
            ("pkg/two/MANIFEST", "include: local.txt\n"),
            (&format!("pkg/{holder}/local.txt"), ""),
        ]);
        let (stdout, stderr, findings) = both_modes(repo.path(), &policy(manifest("file")), 1);
        assert_eq!(
            stdout,
            format!(
                "pkg/{other}/MANIFEST:1:10: [pkg/manifest-files-exist] \"local.txt\" resolves to \
pkg/{other}/local.txt, which is not in the selected inventory. {r}\n"
            )
        );
        assert_eq!(stderr, "");
        assert_eq!(findings.as_array().unwrap().len(), 1);

        let mut files = vec![
            json!({ "path": "pkg/one/MANIFEST", "content": "include: local.txt\n" }),
            json!({ "path": "pkg/two/MANIFEST", "content": "include: local.txt\n" }),
            json!({ "path": format!("pkg/{holder}/local.txt") }),
        ];
        let expect = json!([{ "path": format!("pkg/{other}/MANIFEST"), "line": 1, "column": 10 }]);
        let mut rule = manifest("file");
        rule["fixtures"] = json!([{ "files": files.clone(), "expectFindings": expect }]);
        files.reverse();
        rule["fixtures"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "files": files, "expectFindings": expect }));
        let (stdout, stderr) = run(cli(&["test"], &policy(rule), Path::new(ROOT)), 0);
        assert_eq!(stdout, "2 fixtures passed\n");
        assert_eq!(stderr, "");
    }
}

#[test]
fn a_budget_stop_reports_no_consistency_findings() {
    // 1.2 MiB of documented values with a 1 MiB budget: the scan stops at the
    // second docs file, so the rule is unevaluated instead of reporting
    // values that file might have held.
    let big: String = format!("- `a`\n{}", "filler\n".repeat(90_000));
    let repo = repo(&[
        ("config/flags.json", "{\"a\": 1}"),
        ("docs/a.md", &big),
        ("docs/b.md", &format!("- `b`\n{big}")),
    ]);
    let (stdout, stderr, findings) = {
        let sha = commit(repo.path());
        let args = ["check", "--text-budget", "1"];
        let tree = run(cli(&args, &policy(flags()), repo.path()), 2);
        let exact = run(
            cli(
                &[&args[..], &["--commit", &sha]].concat(),
                &policy(flags()),
                repo.path(),
            ),
            2,
        );
        assert_eq!(tree, exact);
        let json = run(
            cli(
                &["check", "--text-budget", "1", "--format", "json"],
                &policy(flags()),
                repo.path(),
            ),
            2,
        )
        .0;
        let value: Value = serde_json::from_str(&json).unwrap();
        (tree.0, tree.1, value["findings"].clone())
    };
    assert_eq!(stdout, "");
    assert_eq!(findings, json!([]));
    assert!(
        stderr.starts_with(
            "[docs/flags-match-config] not evaluated on every file in scope: the scan stopped at the text budget\n"
        ),
        "{stderr}"
    );
}

#[test]
fn a_failing_fixture_names_both_finding_lists() {
    let mut rule = flags();
    rule["fixtures"] = json!([{
        "files": [
            { "path": "docs/flags.md", "content": "- `a`\n- `b`\n" },
            { "path": "config/flags.json", "content": "{\"a\": 1}" }
        ],
        "expectFindings": []
    }]);
    let stdout = run(cli(&["test"], &policy(rule.clone()), Path::new(ROOT)), 1).0;
    assert_eq!(
        stdout,
        "docs/flags.md:2:4: [docs/flags-match-config] fixture 1 expected no violations, found \
violations at docs/flags.md:2:4. Keep docs and config in step. Update the rule or fixture.\n"
    );
    // A fixture whose scope has no file cannot be judged.
    rule["fixtures"][0]["files"] = json!([{ "path": "docs/flags.md", "content": "- `a`\n" }]);
    let stdout = run(cli(&["test"], &policy(rule), Path::new(ROOT)), 1).0;
    assert!(
        stdout.contains("scope \"configured\" matches no file in the fixture"),
        "{stdout}"
    );
}

/// Every feature definition must have a key under `features` in the
/// inventory; extra inventory keys are allowed.
fn features() -> Value {
    json!({
        "id": "features/listed-in-inventory",
        "kind": "consistency",
        "paths": ["features/**", "config/features.yml"],
        "consistency": {
            "form": "subset",
            "left": {
                "name": "defined",
                "paths": ["features/*/*.yml"],
                "extract": { "from": "path", "pattern": "^features/([^/]+)/[a-z]+\\.yml$" }
            },
            "right": {
                "name": "inventory",
                "paths": ["config/features.yml"],
                "extract": { "from": "yaml", "path": [{ "key": "features" }, { "each": "mapping" }], "take": "key" }
            }
        },
        "remediation": "List the feature in config/features.yml.",
        "fixtures": [
            {
                "files": [
                    { "path": "features/a/definition.yml" },
                    { "path": "config/features.yml", "content": "features:\n  a: {}\n  extra: {}\n" }
                ],
                "expectFindings": []
            },
            {
                "files": [
                    { "path": "features/a/definition.yml" },
                    { "path": "config/features.yml", "content": "features: {}\n" }
                ],
                "expectFindings": [{ "path": "features/a/definition.yml", "line": 1, "column": 1 }]
            }
        ]
    })
}

const MISSING_B: &str = "features/b/definition.yml:1:1: [features/listed-in-inventory] \"b\" is in defined but not in inventory. List the feature in config/features.yml.\n";

#[test]
fn subset_rules_and_extracts_match_the_schema_and_pass_strict_fixtures() {
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let mut by_value = features();
    by_value["consistency"]["right"]["extract"] = json!({
        "from": "yaml",
        "path": [{ "key": "features" }, { "each": "sequence" }, { "key": "name" }],
        "take": "value"
    });
    by_value["fixtures"] = json!([{
        "files": [
            { "path": "features/a/definition.yml" },
            { "path": "config/features.yml", "content": "features:\n  - name: a\n" }
        ],
        "expectFindings": []
    }, {
        "files": [
            { "path": "features/a/definition.yml" },
            { "path": "config/features.yml", "content": "features:\n  - name: b\n" }
        ],
        "expectFindings": [{ "path": "features/a/definition.yml", "line": 1, "column": 1 }]
    }]);
    // same-values and path-exists take the new extracts too.
    let mut same = features();
    same["consistency"]["form"] = json!("same-values");
    same["fixtures"] = json!([{
        "files": [
            { "path": "features/a/definition.yml" },
            { "path": "config/features.yml", "content": "features:\n  a: {}\n" }
        ],
        "expectFindings": []
    }]);
    for rule in [features(), by_value, same] {
        let bytes = policy(rule);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(common::violations(&schema, &value), Vec::<String>::new());
        let root = Path::new(ROOT);
        assert_eq!(run(cli(&["validate"], &bytes, root), 0).0, "");
        let fixtures = value["rules"][0]["fixtures"].as_array().unwrap().len();
        assert_eq!(
            run(cli(&["test"], &bytes, root), 0).0,
            format!("{fixtures} fixtures passed\n")
        );
    }
    let stdout = run(
        cli(
            &["test", "--strict-fixtures"],
            &policy(features()),
            Path::new(ROOT),
        ),
        0,
    )
    .0;
    assert!(stdout.contains("2 fixtures passed"), "{stdout}");
}

#[test]
fn invalid_extracts_are_refused_by_schema_and_loader() {
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let root = Path::new(ROOT);
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "left",
            json!({ "from": "path", "pattern": "^features/[^/]+/definition\\.yml$" }),
            "exactly one capture group",
        ),
        (
            "left",
            json!({ "from": "path", "pattern": "(" }),
            "invalid extract path pattern regex",
        ),
        ("left", json!({ "from": "path" }), "missing field `pattern`"),
        (
            "left",
            json!({ "from": "path", "pattern": "^(.*)$", "take": "key" }),
            "unknown field `take`",
        ),
        (
            "left",
            json!({ "from": "toml", "pattern": "^(.*)$" }),
            "unknown variant `toml`",
        ),
        (
            "left",
            json!(["^(.*)$"]),
            "extract must be a regex string, or an object",
        ),
        (
            "right",
            json!({ "from": "yaml", "path": [{ "key": "features" }, { "index": 0 }], "take": "key" }),
            "needs a path that ends in a key, an each: \"mapping\" or a descendant segment",
        ),
        (
            "right",
            json!({ "from": "yaml", "path": [], "take": "key" }),
            "needs a path that ends in a key",
        ),
        (
            "right",
            json!({ "from": "yaml", "path": [{ "key": "features" }], "take": "keys" }),
            "unknown variant `keys`",
        ),
        (
            "right",
            json!({ "from": "yaml", "path": [{ "each": "sequence", "where": { "key": "name", "matches": "(" } }], "take": "value" }),
            "not a valid Rust regex",
        ),
    ];
    for (side, extract, message) in cases {
        let mut rule = features();
        rule["consistency"][side]["extract"] = extract.clone();
        let bytes = policy(rule);
        let stderr = run(cli(&["validate"], &bytes, root), 2).1;
        assert!(stderr.contains(message), "{extract}: {stderr}");
        // Shapes the schema can see are refused there too; regex and segment
        // semantics are checked by the loader alone.
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let shape = !message.contains("capture group")
            && !message.contains("regex")
            && !message.contains("needs a path");
        if shape {
            assert_ne!(
                common::violations(&schema, &value),
                Vec::<String>::new(),
                "{extract}"
            );
        }
    }
}

#[test]
fn every_left_value_needs_a_right_value_and_extra_right_values_pass() {
    let repo = repo(&[
        ("features/a/definition.yml", "owner: a-team\n"),
        // Two files of one feature give one value, reported at the first by path.
        ("features/b/definition.yml", "owner: b-team\n"),
        ("features/b/notes.yml", "draft: true\n"),
        ("features/c/definition.yml", "owner: c-team\n"),
        (
            "config/features.yml",
            "# inventory\nfeatures:\n  a: {}\n  c:\n    owner: c-team\n  retired: {}\n",
        ),
        // Outside the rule's paths: never part of the inventory.
        ("docs/features/z/definition.yml", ""),
    ]);
    let (stdout, stderr, findings) = both_modes(repo.path(), &policy(features()), 1);
    assert_eq!(stdout, MISSING_B);
    assert_eq!(stderr, "");
    assert_eq!(
        findings[0]["message"],
        json!("\"b\" is in defined but not in inventory.")
    );
    assert_eq!(findings[0]["byteStart"], json!(0));
    assert_eq!(findings[0]["byteEnd"], json!(0));

    // Listing b clears it; the extra key still passes.
    write(
        repo.path(),
        "config/features.yml",
        "features:\n  a: {}\n  b: {}\n  c: {}\n  retired: {}\n",
    );
    let (stdout, ..) = both_modes(repo.path(), &policy(features()), 0);
    assert_eq!(stdout, "");

    // The definition files are never read: their content does not matter,
    // even when it is not valid YAML.
    write(repo.path(), "features/a/definition.yml", "a: [\n");
    both_modes(repo.path(), &policy(features()), 0);
}

#[test]
fn yaml_values_are_deduplicated_and_reported_at_their_node() {
    // The inventory is the left side here: each listed name needs a definition.
    let mut rule = features();
    let inventory = rule["consistency"]["right"].take();
    rule["consistency"]["right"] = rule["consistency"]["left"].take();
    rule["consistency"]["left"] = inventory;
    rule["consistency"]["left"]["extract"] = json!({
        "from": "yaml",
        "path": [{ "key": "features" }, { "each": "sequence", "where": { "key": "enabled", "equals": "true" } }, { "key": "name" }],
        "take": "value"
    });
    rule.as_object_mut().unwrap().remove("fixtures");
    rule["fixtures"] = json!([{
        "files": [
            { "path": "features/a/definition.yml" },
            { "path": "config/features.yml", "content": "features:\n  - { name: a, enabled: true }\n" }
        ],
        "expectFindings": []
    }]);
    let repo = repo(&[
        ("features/a/definition.yml", ""),
        (
            "config/features.yml",
            "features:\n  - name: a\n    enabled: true\n  - name: \"ghost\"\n    enabled: true\n  - name: ghost\n    enabled: true\n  - name: off\n    enabled: false\n",
        ),
    ]);
    let (stdout, _, findings) = both_modes(repo.path(), &policy(rule), 1);
    assert_eq!(
        stdout,
        "config/features.yml:4:11: [features/listed-in-inventory] \"ghost\" is in inventory but not in defined. List the feature in config/features.yml.\n"
    );
    // The span is the quoted scalar node.
    let start = findings[0]["byteStart"].as_u64().unwrap() as usize;
    let end = findings[0]["byteEnd"].as_u64().unwrap() as usize;
    let content = fs::read_to_string(repo.path().join("config/features.yml")).unwrap();
    assert_eq!(&content[start..end], "\"ghost\"");
}

#[test]
fn an_empty_subset_scope_cannot_be_judged_in_either_mode() {
    let repo = repo(&[("config/features.yml", "features:\n  a: {}\n")]);
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(features()), 2);
    assert_eq!(stdout, "");
    assert!(
        stderr.starts_with("[features/listed-in-inventory] empty consistency scope \"defined\""),
        "{stderr}"
    );
    let repo = self::repo(&[("features/a/definition.yml", "")]);
    let (stdout, stderr, _) = both_modes(repo.path(), &policy(features()), 2);
    assert_eq!(stdout, "");
    assert!(
        stderr.starts_with("[features/listed-in-inventory] empty consistency scope \"inventory\""),
        "{stderr}"
    );
    // An inventory whose path selects nothing is judged and holds no values,
    // so every defined feature is missing from it.
    write(repo.path(), "config/features.yml", "other: {}\n");
    let (stdout, ..) = both_modes(repo.path(), &policy(features()), 1);
    assert_eq!(
        stdout,
        "features/a/definition.yml:1:1: [features/listed-in-inventory] \"a\" is in defined but not in inventory. List the feature in config/features.yml.\n"
    );
}

#[test]
fn malformed_or_unextractable_inputs_cannot_be_judged_in_either_mode() {
    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "config/features.yml",
            "features:\n  a: [\n",
            "config/features.yml: scope \"inventory\": cannot parse as YAML near",
        ),
        (
            "config/features.yml",
            "features:\n  a: {}\n  a: {}\n",
            "duplicate YAML key \"a\" at 3:3",
        ),
        (
            "config/features.yml",
            "base: &b {}\nfeatures:\n  a: *b\n  <<: {}\n",
            "<< merge key",
        ),
        // A path pattern that does not match a file of its scope.
        (
            "features/a/Definition.yml",
            "",
            "features/a/Definition.yml: is in scope \"defined\" but its extract path pattern does not match it",
        ),
    ];
    for (path, content, message) in cases {
        let repo = repo(&[
            ("features/a/definition.yml", ""),
            ("config/features.yml", "features:\n  a: {}\n"),
            (path, content),
        ]);
        let (stdout, stderr, findings) = both_modes(repo.path(), &policy(features()), 2);
        assert_eq!(stdout, "");
        assert_eq!(findings, json!([]));
        assert!(
            stderr.starts_with("rulecheck: [features/listed-in-inventory] "),
            "{stderr}"
        );
        assert!(stderr.contains(message), "{stderr}");
    }

    // A value taken from a mapping is not a scalar.
    let mut rule = features();
    rule["consistency"]["right"]["extract"] =
        json!({ "from": "yaml", "path": [{ "key": "features" }], "take": "value" });
    rule["fixtures"] = json!([{
        "files": [
            { "path": "features/a/definition.yml" },
            { "path": "config/features.yml", "content": "features: a\n" }
        ],
        "expectFindings": []
    }]);
    let repo = repo(&[
        ("features/a/definition.yml", ""),
        ("config/features.yml", "features:\n  a: {}\n"),
    ]);
    let stderr = both_modes(repo.path(), &policy(rule.clone()), 2).1;
    assert!(
        stderr.contains("the extract path selects a mapping at 2:3 where a scalar value is taken"),
        "{stderr}"
    );
    // A YAML extract reads only .yml and .yaml files.
    rule["consistency"]["right"]["paths"] = json!(["config/features.txt"]);
    rule["paths"] = json!(["features/**", "config/features.txt"]);
    rule["fixtures"][0]["files"][1]["path"] = json!("config/features.txt");
    let repo = self::repo(&[
        ("features/a/definition.yml", ""),
        ("config/features.txt", "features: a\n"),
    ]);
    let stderr = both_modes(repo.path(), &policy(rule), 2).1;
    assert!(
        stderr.contains("yaml extracts apply to .yml and .yaml files"),
        "{stderr}"
    );

    // A fixture with a malformed inventory fails instead of passing.
    let mut broken = features();
    broken["fixtures"][0]["files"][1]["content"] = json!("features: [\n");
    let (stdout, stderr) = run(cli(&["test"], &policy(broken), Path::new(ROOT)), 1);
    assert!(
        format!("{stdout}{stderr}").contains("cannot parse as YAML"),
        "{stdout}{stderr}"
    );
}
