use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn check(cwd: &Path, selectors: &[(&str, &str, Value)], args: &[&str]) -> (i32, Value) {
    let rules: Vec<_> = selectors
        .iter()
        .map(|(id, path, selector)| {
            json!({
                "id": id, "kind": "syntax", "paths": [path], "selector": selector,
                "remediation": "Review this selection.",
                "fixtures": [{"path":path, "content":"", "expect":null}]
            })
        })
        .collect();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rulecheck-evaluator"))
        .current_dir(cwd)
        .args(["check", "--format", "json", "--all-matches"])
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
        .write_all(
            &serde_json::to_vec(&json!({
                "version":1, "rules":rules
            }))
            .unwrap(),
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let result = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
    (output.status.code().unwrap(), result)
}

fn selected(result: &Value, cwd: &Path) -> Vec<(String, String)> {
    result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            let path = hit["path"].as_str().unwrap();
            let src = std::fs::read_to_string(cwd.join(path)).unwrap();
            let start = hit["byteStart"].as_u64().unwrap() as usize;
            let end = hit["byteEnd"].as_u64().unwrap() as usize;
            (
                hit["ruleId"].as_str().unwrap().into(),
                src[start..end].to_owned(),
            )
        })
        .collect()
}
#[test]
fn retained_go_aliases_preserve_selector_ranges_and_separate_increment_from_decrement() {
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path();
    git(cwd, &["init", "-q"]);
    std::fs::write(
        cwd.join("rules.go"),
        "package sample\nfunc f() {\n\tx := 0\n\tif y := x; y == 0 { x++ } else { x-- }\n\t_ = func() {}\n\tcheck(x)\n}\n",
    )
    .unwrap();
    git(cwd, &["add", "-A"]);
    git(
        cwd,
        &[
            "-c",
            "user.name=Rulecheck Test",
            "-c",
            "user.email=rulecheck@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "Go selector compatibility fixture",
        ],
    );
    let rules = &[
        (
            "go/old-func",
            "rules.go",
            json!({"language":"go","node":"func_literal","matches":"all"}),
        ),
        (
            "go/old-arguments",
            "rules.go",
            json!({"language":"go","node":"argument_list","matches":"all"}),
        ),
        (
            "go/old-init",
            "rules.go",
            json!({"language":"go","node":"short_var_declaration","inside":{"kinds":["if_statement"],"field":"initializer"},"matches":"all"}),
        ),
        (
            "go/old-inc",
            "rules.go",
            json!({"language":"go","node":"inc_statement","inside":{"kinds":["if_statement"],"field":"consequence"},"matches":"all"}),
        ),
        (
            "go/old-dec",
            "rules.go",
            json!({"language":"go","node":"dec_statement","inside":{"kinds":["if_statement"],"field":"alternative"},"matches":"all"}),
        ),
    ];
    let mut expected = vec![
        ("go/old-func".to_owned(), "func() {}".to_owned()),
        ("go/old-arguments".to_owned(), "(x)".to_owned()),
        ("go/old-init".to_owned(), "y := x".to_owned()),
        ("go/old-inc".to_owned(), "x++".to_owned()),
        ("go/old-dec".to_owned(), "x--".to_owned()),
    ];
    expected.sort_unstable();
    let head = git(cwd, &["rev-parse", "HEAD"]);
    for source in [&[][..], &["--commit", head.as_str()][..]] {
        let (status, result) = check(cwd, rules, source);
        assert_eq!(status, 1, "{result:#}");
        let mut spans = selected(&result, cwd);
        spans.sort_unstable();
        assert_eq!(spans, expected);
    }
}
