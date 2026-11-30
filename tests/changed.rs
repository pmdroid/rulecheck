mod common;

use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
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
            "changed line fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn check(root: &Path, args: &[&str], code: i32) -> Output {
    let policy = json!({"version": 1, "rules": [{
        "id": "source/no-todo",
        "kind": "text",
        "paths": ["**/*.txt"],
        "pattern": {"kind": "literal", "value": "TODO"},
        "remediation": "Remove TODO.",
        "fixtures": [{"path": "a.txt", "content": "TODO", "expect": {"line": 1, "column": 1}}]
    }]});
    let mut child = Command::new(env!("CARGO_BIN_EXE_rulecheck-evaluator"))
        .current_dir(root)
        .arg("check")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(policy.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    output
}

#[test]
fn detects_edits_to_existing_findings_but_not_line_shifts_or_deletions() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-q"]);
    // Pathspec magic characters are literal repository paths.
    let f = root.join("notes [draft].txt");
    std::fs::write(&f, "TODO existing\nhello\nTODO keep\nremove this line\n").unwrap();
    let base = commit(root);
    std::fs::write(&f, "new header\nTODO existing\nhello\nTODO keep\n").unwrap();
    let shift = commit(root);
    let args = [
        "--commit",
        &shift,
        "--changed-since",
        &base,
        "--format",
        "json",
    ];
    let result: Value = serde_json::from_slice(&check(root, &args, 0).stdout).unwrap();
    assert!(result["findings"].as_array().unwrap().is_empty());
    assert_eq!(result["source"]["changedSince"], base);
    let schema = serde_json::from_str(include_str!("../schema/result-v1.json")).unwrap();
    assert!(common::violations(&schema, &result).is_empty());

    std::fs::write(&f, "new header\nTODO existing\nhello\nTODO edited\n").unwrap();
    let changed = commit(root);
    let args = [
        "--commit",
        &changed,
        "--changed-since",
        &base,
        "--format",
        "json",
    ];
    let result: Value = serde_json::from_slice(&check(root, &args, 1).stdout).unwrap();
    let findings = result["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["line"], 4);

    std::fs::rename(f, root.join("moved.txt")).unwrap();
    let moved = commit(root);
    let args = [
        "--commit",
        &moved,
        "--changed-since",
        &changed,
        "--format",
        "json",
    ];
    let result: Value = serde_json::from_slice(&check(root, &args, 1).stdout).unwrap();
    assert_eq!(result["findings"].as_array().unwrap().len(), 2);
    assert_eq!(result["findings"][0]["path"], "moved.txt");

    check(root, &["--changed-since", &base], 2);
    check(
        root,
        &[
            "--commit",
            &changed,
            "--changed-since",
            &base,
            "--baseline",
            "no",
        ],
        2,
    );
}
