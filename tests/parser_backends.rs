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
fn matching_default_and_explicit_parsers_keep_byte_spans_across_source_modes() {
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path();
    git(cwd, &["init", "-q"]);
    std::fs::write(
        cwd.join("a.tsx"),
        "const s = \"é\"; // TypeScript\nconst q = <p>A & B</p>;\n",
    )
    .unwrap();
    std::fs::write(
        cwd.join("b.py"),
        "def f(value):\n    return f\"é {value}\" # Python\n",
    )
    .unwrap();
    std::fs::write(
        cwd.join("c.go"),
        "package sample\nfunc f() { _ = func() {} /* Go */ }\n",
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
            "parser fixture",
        ],
    );
    let sha = git(cwd, &["rev-parse", "HEAD"]);
    let rules = [
        (
            "rules/typescript-old",
            "a.tsx",
            json!({"language":"typescript","node":"comment","matches":"all"}),
        ),
        (
            "rules/typescript-new",
            "a.tsx",
            json!({"language":"typescript","backend":"oxc","node":"comment","matches":"all"}),
        ),
        (
            "rules/python-new",
            "b.py",
            json!({"language":"python","backend":"ruff","node":"comment","matches":"all"}),
        ),
        (
            "rules/go-old",
            "c.go",
            json!({"language":"go","node":"func_literal","matches":"all"}),
        ),
        (
            "rules/go-new",
            "c.go",
            json!({"language":"go","backend":"gaijin","node":"function_literal","matches":"all"}),
        ),
    ];
    let (code, working) = check(cwd, &rules, &[]);
    assert_eq!(code, 1, "{working}");
    assert_eq!(
        selected(&working, cwd),
        [
            ("rules/typescript-new".into(), "// TypeScript".into()),
            ("rules/typescript-old".into(), "// TypeScript".into()),
            ("rules/python-new".into(), "# Python".into()),
            ("rules/go-new".into(), "func() {}".into()),
            ("rules/go-old".into(), "func() {}".into()),
        ]
    );
    let (code, committed) = check(cwd, &rules, &["--commit", &sha]);
    assert_eq!(code, 1, "{committed}");
    assert_eq!(working["findings"], committed["findings"]);
    let (_, legacy) = check(cwd, &[rules[0].clone(), rules[3].clone()], &[]);
    let legacy_in_mixed: Vec<_> = working["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["ruleId"].as_str().unwrap().ends_with("-old"))
        .cloned()
        .collect();
    assert_eq!(legacy["findings"], json!(legacy_in_mixed));
}

#[test]
fn bad_backend_combinations_and_unsupported_selectors_fail_closed() {
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path();
    git(cwd, &["init", "-q"]);
    for (selector, detail) in [
        (
            json!({"language":"go","backend":"oxc","node":"comment","matches":"all"}),
            "does not support go",
        ),
        (
            json!({"language":"python","backend":"ruff","node":"not_a_node","matches":"all"}),
            "is not supported by backend ruff",
        ),
        (
            json!({"language":"go","backend":"gaijin","node":"type_arguments","matches":"all"}),
            "type_arguments selectors require migration",
        ),
        (
            json!({"language":"typescript","backend":"tree-sitter","node":"string","matches":"all","reference":{"kind":"relative-import","forbid":"src/**"}}),
            "use oxc",
        ),
    ] {
        let (code, output) = check(cwd, &[("rules/bad", "x.ts", selector)], &[]);
        assert_eq!(code, 2, "{output}");
        assert!(output.to_string().contains(detail), "{output}");
    }
}

#[test]
fn default_and_explicit_go_parser_accept_generic_methods() {
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path();
    git(cwd, &["init", "-q"]);
    std::fs::write(
        cwd.join("a.go"),
        "package sample\ntype A struct{}\nfunc (A) F[T any](v T) T { return v }\n",
    )
    .unwrap();
    git(cwd, &["add", "-A"]);
    for (selector, expected) in [
        (
            json!({"language":"go","backend":"gaijin","node":"comment","matches":"all"}),
            0,
        ),
        (json!({"language":"go","node":"comment","matches":"all"}), 0),
    ] {
        let (code, output) = check(cwd, &[("rules/opt-in", "a.go", selector)], &[]);
        assert_eq!(code, expected, "{output}");
    }
}

#[test]
fn recursive_backends_fail_closed_without_killing_the_check() {
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path();
    git(cwd, &["init", "-q"]);
    std::fs::write(
        cwd.join("deep.ts"),
        format!("{}0{};\n", "f(".repeat(200_000), ")".repeat(200_000)),
    )
    .unwrap();
    std::fs::write(
        cwd.join("deep.py"),
        format!("v = {}0{}\n", "(".repeat(200_000), ")".repeat(200_000)),
    )
    .unwrap();
    std::fs::write(cwd.join("normal.go"), "package ordinary\n// visible\n").unwrap();
    git(cwd, &["add", "-A"]);
    let rules = [
        (
            "rules/ts",
            "deep.ts",
            json!({"language":"typescript","backend":"oxc","node":"comment","matches":"all"}),
        ),
        (
            "rules/py",
            "deep.py",
            json!({"language":"python","backend":"ruff","node":"comment","matches":"all"}),
        ),
        (
            "rules/go",
            "normal.go",
            json!({"language":"go","node":"comment","matches":"all"}),
        ),
    ];
    let (code, output) = check(cwd, &rules, &[]);
    assert_eq!(code, 2, "{output}");
    assert_eq!(
        selected(&output, cwd),
        [("rules/go".into(), "// visible".into())]
    );
    assert!(
        output.to_string().contains("parser worker could not judge"),
        "{output}"
    );
}
