mod common;

use serde_json::Value;
use sha2::{Digest, Sha256};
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

#[test]
fn installed_cli_shares_captures_and_reports_exact_spans_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    for (name, source) in [
        (
            "handler.rule.ts",
            include_str!("fixtures/operators/handler.rule.ts"),
        ),
        (
            "exports.rule.ts",
            include_str!("fixtures/operators/exports.rule.ts"),
        ),
    ] {
        fs::write(root.join(".rulecheck/rules").join(name), source).unwrap();
    }
    fs::write(
        root.join("src/a.ts"),
        "function probe() { start(); }\nfunction other() { finish(); }\n",
    )
    .unwrap();
    fs::write(root.join("pkg.json"), r#"{"exports":{"./search":false}}"#).unwrap();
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
            "operator fixtures",
        ],
    );
    let sha = String::from_utf8(git(root, &["rev-parse", "HEAD"]).stdout).unwrap();
    let compile = |args: &[&str]| {
        let mut command = Command::new("node");
        command
            .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/build.mjs"))
            .args(["--root"])
            .arg(root)
            .args(args);
        command
    };
    let test_policy = run(&mut compile(&[]), 0).stdout;
    let json: Value = serde_json::from_slice(&test_policy).unwrap();
    let schema: Value = serde_json::from_str(include_str!("../schema/policy-v1.json")).unwrap();
    let violations = common::violations(&schema, &json);
    assert!(violations.is_empty(), "{violations:?}");

    let cli = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rulecheck"));
        command.current_dir(root).args(args);
        let compiler = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("node_modules");
        let cache = root.join("compiler");
        let key = Sha256::digest(
            [
                include_bytes!("../package.json").as_slice(),
                include_bytes!("../package-lock.json").as_slice(),
            ]
            .concat(),
        );
        let cache_entry = cache.join("rulecheck").join(format!("compiler-{key:x}"));
        fs::create_dir_all(&cache_entry).unwrap();
        if !cache_entry.join("node_modules").exists() {
            std::os::unix::fs::symlink(compiler, cache_entry.join("node_modules")).unwrap();
        }
        command.env("XDG_CACHE_HOME", cache);
        command
    };
    run(&mut cli(&["test", "--strict-fixtures"]), 0);

    let mut answers = Vec::new();
    for args in [vec![], vec!["--commit", sha.trim()]] {
        let args = [vec!["check", "--all-matches", "--format", "json"], args].concat();
        let raw = run(&mut cli(&args), 1).stdout;
        let result: Value = serde_json::from_slice(&raw).unwrap();
        let hits = result["findings"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0]["message"],
            "Export search points to the wrong file."
        );
        assert_eq!(hits[0]["column"], 24);
        assert_eq!(
            hits[1]["message"],
            "Handler probe calls start without finish."
        );
        assert_eq!(hits[1]["byteStart"], 0);
        answers.push(result["findings"].clone());
    }
    assert_eq!(answers[0], answers[1]);
    let path = root.join(".rulecheck/rules/exports.rule.ts");
    let broken = fs::read_to_string(&path)
        .unwrap()
        .replace("./dist/{name}", "./dist/{unknown}");
    fs::write(path, broken).unwrap();
    let stderr = run(&mut cli(&["validate"]), 2).stderr;
    assert!(String::from_utf8(stderr).unwrap().contains("{unknown}"));
}
