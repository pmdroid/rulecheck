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
    let compiler = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("node_modules");
    let cache = root.join(".compiler");
    let key = Sha256::digest(
        [
            include_bytes!("../package.json").as_slice(),
            include_bytes!("../package-lock.json").as_slice(),
        ]
        .concat(),
    );
    let entry = cache.join("rulecheck").join(format!("compiler-{key:x}"));
    fs::create_dir_all(&entry).unwrap();
    if !entry.join("node_modules").exists() {
        std::os::unix::fs::symlink(compiler, entry.join("node_modules")).unwrap();
    }
    run(
        Command::new(env!("CARGO_BIN_EXE_rulecheck"))
            .current_dir(root)
            .env("XDG_CACHE_HOME", cache)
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
fn bans_resolved_relative_imports_in_ts_and_tsx() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let rule = ".rulecheck/rules/imports.rule.ts";
    fs::create_dir_all(root.join(".rulecheck/rules")).unwrap();
    fs::create_dir_all(root.join("src/ui/deep")).unwrap();
    fs::write(
        root.join(rule),
        include_str!("fixtures/reference/imports.rule.ts"),
    )
    .unwrap();
    let text = r#"import { q } from '../../db/query';
export * from '../../db/types';
const load = import(/* comment */ '../../db/lazy', { with: { type: 'json' } });
import '\u002e\u002e/../db/unicode';
import('../../db/' + computed);
import('./db/local');
const value = "../../db/query";
import(name, "../../db/not-the-specifier");
import("../../../../src/db/outside");
import Legacy = require("../../db/legacy");
const typed = load<typeof import("../../db/typed")>();
"#;
    fs::write(root.join("src/ui/deep/view.tsx"), text).unwrap();
    let head = commit(root);
    check_policy(root);
    cli(root, &["test", "--strict-fixtures"], 0);
    let run_check = |extra: &[&str]| -> Value {
        let args = [
            vec!["check", "--all-matches", "--format", "json"],
            extra.to_vec(),
        ]
        .concat();
        serde_json::from_slice(&cli(root, &args, 1).stdout).unwrap()
    };
    let work = run_check(&[]);
    assert_eq!(
        work["findings"],
        run_check(&["--commit", &head])["findings"]
    );
    let hits = work["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 6, "{hits:?}");
    assert_eq!(hits[0]["column"], 19);
    assert_eq!(hits[1]["column"], 15);
    assert_eq!(hits[2]["line"], 3);
    assert_eq!(
        hits[3]["message"],
        "Forbidden reference ../../db/unicode resolves to src/db/unicode."
    );
    for (hit, target) in hits
        .iter()
        .zip(["query", "types", "lazy", "unicode", "legacy", "typed"])
    {
        let start = hit["byteStart"].as_u64().unwrap() as usize;
        let end = hit["byteEnd"].as_u64().unwrap() as usize;
        assert!(text[start..end - 1].ends_with(target));
    }
}
