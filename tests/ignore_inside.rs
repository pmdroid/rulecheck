//! Pins `ignoreInside` on text rules: a pattern match that lies wholly inside
//! a parsed TypeScript comment or string is skipped, one match at a time. An
//! ignored occurrence never hides a later match, a match that leaves the
//! context is still reported, and a candidate that cannot be classified (an
//! unparsable file, or a file the grammar does not cover) exits 2 instead of
//! being skipped or reported.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const REMEDIATION: &str = "Parse the input instead of calling eval.";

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
            "--allow-empty",
            "-qm",
            "Rulecheck ignoreInside fixture",
        ],
    );
    git(root, &["rev-parse", "HEAD"])
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    repo
}

fn schema(name: &str) -> Value {
    let text = fs::read_to_string(Path::new(ROOT).join("schema").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// A policy that the published schema accepts.
fn policy(rules: &[Value]) -> Vec<u8> {
    let policy = json!({ "version": 1, "rules": rules });
    let errors = common::violations(&schema("policy-v1.json"), &policy);
    assert!(errors.is_empty(), "{errors:?}");
    serde_json::to_vec(&policy).unwrap()
}

/// `eval(` in `src/` code, but not in comments or strings.
fn no_eval(contexts: Value) -> Value {
    json!({
        "id": "source/no-eval", "kind": "text", "paths": ["src/**"],
        "pattern": { "kind": "regex", "value": "\\beval\\(" },
        "ignoreInside": { "language": "typescript", "contexts": contexts },
        "remediation": REMEDIATION,
        "fixtures": [{ "path": "src/x.ts", "content": "", "expect": null }]
    })
}

fn rule() -> Vec<u8> {
    policy(&[no_eval(json!(["comment", "string"]))])
}

fn finding(path: &str, line: usize, column: usize) -> String {
    format!("{path}:{line}:{column}: [source/no-eval] {REMEDIATION}\n")
}

fn json_check(args: &[&str], policy: &[u8], root: &Path, code: i32) -> Value {
    let (stdout, _) = run(cli(args, policy, root), code);
    let result: Value = serde_json::from_str(&stdout).unwrap();
    let errors = common::violations(&schema("result-v1.json"), &result);
    assert!(errors.is_empty(), "{errors:?}\n{result:#}");
    result
}

/// `(line, column, byteStart)` of each finding, after checking that the
/// working tree and the exact commit agree.
fn agree(root: &Path, policy: &[u8], extra: &[&str], code: i32) -> Vec<(u64, u64, u64)> {
    let sha = commit(root);
    let mut args = vec!["check", "--format", "json"];
    args.extend_from_slice(extra);
    let tree = json_check(&args, policy, root, code);
    args.extend_from_slice(&["--commit", &sha]);
    let committed = json_check(&args, policy, root, code);
    assert_eq!(tree["findings"], committed["findings"]);
    tree["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            (
                finding["line"].as_u64().unwrap(),
                finding["column"].as_u64().unwrap(),
                finding["byteStart"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn an_ignored_occurrence_does_not_hide_a_later_match() {
    let repo = repo();
    let root = repo.path();
    // Every occurrence is in a comment, a string or a template literal part.
    write(
        root,
        "src/clean.ts",
        "// never call eval(input)\n/* eval(a) */\nconst a = \"eval(x)\";\nconst b = 'eval(y)';\nconst c = `eval(${a})`;\n",
    );
    assert_eq!(agree(root, &rule(), &[], 0), []);
    assert_eq!(agree(root, &rule(), &["--all-matches"], 0), []);

    // The comment on line 1 and the string on line 2 are skipped, and the
    // call after them on line 2 is the first finding.
    write(
        root,
        "src/run.ts",
        "// eval(old)\nconst s = \"eval(\"; eval(s);\n",
    );
    // `agree` commits the file first: a working-tree check reads tracked files only.
    assert_eq!(agree(root, &rule(), &[], 1), [(2, 20, 32)]);
    let (stdout, _) = run(cli(&["check"], &rule(), root), 1);
    assert_eq!(stdout, finding("src/run.ts", 2, 20));

    // A substitution in a template string is code: its call is reported,
    // while the template's literal text before it is not.
    write(root, "src/run.ts", "const t = `eval(${eval(code)})`;\n");
    assert_eq!(agree(root, &rule(), &[], 1), [(1, 19, 18)]);

    // --all-matches reports every match outside the contexts, in order.
    write(
        root,
        "src/run.ts",
        "// eval(a)\neval(b); \"eval(c)\"; eval(d);\n/* eval(e) */ eval(f);\n",
    );
    assert_eq!(
        agree(root, &rule(), &["--all-matches"], 1),
        [(2, 1, 11), (2, 21, 31), (3, 15, 54)]
    );
}

#[test]
fn only_the_listed_contexts_are_ignored_and_only_whole_matches() {
    let repo = repo();
    let root = repo.path();
    write(root, "src/a.ts", "// eval(a)\nconst s = \"eval(b)\";\n");
    // Comments only: the string match is reported.
    let comments = policy(&[no_eval(json!(["comment"]))]);
    assert_eq!(agree(root, &comments, &[], 1), [(2, 12, 22)]);
    // Strings only: the comment match is reported.
    let strings = policy(&[no_eval(json!(["string"]))]);
    assert_eq!(agree(root, &strings, &[], 1), [(1, 4, 3)]);

    // A match that starts in a comment and ends in code is not inside it.
    let mut spanning = no_eval(json!(["comment"]));
    spanning["pattern"] = json!({ "kind": "regex", "value": "legacy\\s+call" });
    write(root, "src/a.ts", "// legacy\ncall();\n");
    assert_eq!(agree(root, &policy(&[spanning]), &[], 1), [(1, 4, 3)]);

    // The `string` type keyword is not a string literal.
    let mut keyword = no_eval(json!(["string"]));
    keyword["pattern"] = json!({ "kind": "literal", "value": "string" });
    write(root, "src/a.ts", "let s: string = \"string\";\n");
    assert_eq!(
        agree(root, &policy(&[keyword]), &["--all-matches"], 1),
        [(1, 8, 7)]
    );
}

#[test]
fn requires_still_searches_the_whole_file() {
    let repo = repo();
    let root = repo.path();
    let mut interval = no_eval(json!(["comment"]));
    interval["pattern"] = json!({ "kind": "regex", "value": "\\bsetInterval\\(" });
    interval["requires"] = json!({ "kind": "literal", "value": "clearInterval(" });
    let interval = policy(&[interval]);
    // The trigger in the comment is skipped, the one in code is not, and the
    // requirement counts wherever it appears.
    write(root, "src/a.ts", "// setInterval(f)\nsetInterval(g);\n");
    assert_eq!(agree(root, &interval, &[], 1), [(2, 1, 18)]);
    write(
        root,
        "src/a.ts",
        "// clearInterval(id) on stop\nsetInterval(g);\n",
    );
    assert_eq!(agree(root, &interval, &[], 0), []);
}

#[test]
fn a_candidate_that_cannot_be_classified_cannot_be_judged() {
    let repo = repo();
    let root = repo.path();
    // A file that does not parse is only a problem once the pattern matches
    // in it: without a candidate there is nothing to classify.
    write(root, "src/bad.ts", "function f() {\n  return (;\n}\n");
    commit(root);
    assert_eq!(run(cli(&["check"], &rule(), root), 0).0, "");

    write(
        root,
        "src/bad.ts",
        "// eval(x)\nfunction f() {\n  return (;\n}\n",
    );
    let sha = commit(root);
    for args in [
        vec!["check"],
        vec!["check", "--all-matches"],
        vec!["check", "--commit", &sha],
    ] {
        let (stdout, stderr) = run(cli(&args, &rule(), root), 2);
        assert_eq!(stdout, "");
        assert!(
            stderr.contains(
                "[source/no-eval] src/bad.ts: ignoreInside cannot classify the match: \
                 cannot parse as TypeScript near 3:10; fix the syntax or narrow the path scope"
            ),
            "{stderr}"
        );
    }
    let result = json_check(&["check", "--format", "json"], &rule(), root, 2);
    assert_eq!(result["exitCode"], 2);

    // The grammar covers .ts, .mts, .cts and .tsx only.
    fs::remove_file(root.join("src/bad.ts")).unwrap();
    write(root, "src/a.js", "eval(x);\n");
    commit(root);
    let (_, stderr) = run(cli(&["check"], &rule(), root), 2);
    assert!(
        stderr.contains(
            "[source/no-eval] src/a.js: ignoreInside for typescript classifies \
             .ts, .mts, .cts and .tsx files only; narrow the path scope"
        ),
        "{stderr}"
    );
}

#[test]
fn fixtures_classify_matches_like_a_scan() {
    let mut fixtures = no_eval(json!(["comment", "string"]));
    fixtures["fixtures"] = json!([
        { "path": "src/a.ts", "content": "// eval(a)\nconst s = \"eval(b)\";\n", "expect": null },
        { "path": "src/a.ts", "content": "// eval(a)\neval(b);\n", "expect": { "line": 2, "column": 1 } },
        {
            "path": "src/a.tsx",
            "content": "/* eval(a) */ eval(b); eval(c);\n",
            "expectAll": [{ "line": 1, "column": 15 }, { "line": 1, "column": 24 }]
        }
    ]);
    let (stdout, _) = run(cli(&["test"], &policy(&[fixtures]), Path::new(ROOT)), 0);
    assert_eq!(stdout, "3 fixtures passed\n");

    let mut broken = no_eval(json!(["comment"]));
    broken["fixtures"] = json!([
        { "path": "src/a.ts", "content": "eval(\n", "expect": null }
    ]);
    let (stdout, _) = run(cli(&["test"], &policy(&[broken]), Path::new(ROOT)), 1);
    assert!(
        stdout.starts_with(
            "src/a.ts:1:1: [source/no-eval] fixture 1 cannot be judged: \
             ignoreInside cannot classify the match: cannot parse as TypeScript"
        ),
        "{stdout}"
    );
}

#[test]
fn malformed_ignore_inside_is_rejected() {
    let root = Path::new(ROOT);
    let schema = schema("policy-v1.json");
    let syntax = json!({
        "id": "source/no-comments", "kind": "syntax", "paths": ["src/**/*.ts"],
        "selector": { "language": "typescript", "node": "comment" },
        "ignoreInside": { "language": "typescript", "contexts": ["comment"] },
        "remediation": REMEDIATION,
        "fixtures": [{ "path": "src/x.ts", "content": "", "expect": null }]
    });
    let path = json!({
        "id": "config/no-env", "kind": "forbidden-path", "paths": [".env"],
        "ignoreInside": { "language": "typescript", "contexts": ["comment"] },
        "remediation": REMEDIATION,
        "fixtures": [{ "path": ".env", "expect": { "line": 1, "column": 1 } }]
    });
    for rule in [syntax, path] {
        let document = json!({ "version": 1, "rules": [rule] });
        assert!(!common::violations(&schema, &document).is_empty());
        let (_, stderr) = run(
            cli(&["validate"], &serde_json::to_vec(&document).unwrap(), root),
            2,
        );
        assert!(
            stderr.contains("only text rules take ignoreInside"),
            "{stderr}"
        );
    }

    for (ignore, message) in [
        (
            json!({ "language": "typescript", "contexts": [] }),
            "provide 1 or 2 ignoreInside contexts",
        ),
        (
            json!({ "language": "typescript", "contexts": ["comment", "comment"] }),
            "ignoreInside lists a context twice",
        ),
        (
            json!({ "language": "typescript", "contexts": ["regex"] }),
            "unknown variant `regex`",
        ),
        (
            json!({ "language": "rust", "contexts": ["comment"] }),
            "unknown variant `rust`",
        ),
        (
            json!({ "language": "typescript", "contexts": ["comment"], "nodes": [] }),
            "unknown field `nodes`",
        ),
    ] {
        let mut rule = no_eval(json!(["comment"]));
        rule["ignoreInside"] = ignore;
        let document = json!({ "version": 1, "rules": [rule] });
        let (_, stderr) = run(
            cli(&["validate"], &serde_json::to_vec(&document).unwrap(), root),
            2,
        );
        assert!(stderr.contains(message), "{message}: {stderr}");
    }
}

#[test]
fn a_message_template_reads_the_reported_match() {
    let repo = repo();
    let root = repo.path();
    let mut named = no_eval(json!(["comment"]));
    named["pattern"] = json!({ "kind": "regex", "value": "\\beval\\((?P<arg>\\w+)\\)" });
    named["message"] = json!("{arg} is passed to eval.");
    let named = policy(&[named]);
    // The skipped comment match is never rendered: the message names the call.
    write(root, "src/a.ts", "// eval(old)\neval(input);\n");
    commit(root);
    let (stdout, _) = run(cli(&["check"], &named, root), 1);
    assert_eq!(
        stdout,
        format!("src/a.ts:2:1: [source/no-eval] input is passed to eval. {REMEDIATION}\n")
    );
}

/// `rm -rf` in shell code, but not in comments or quoted strings.
fn no_rm(contexts: Value) -> Vec<u8> {
    policy(&[json!({
        "id": "scripts/no-rm-rf", "kind": "text", "paths": ["scripts/**"],
        "pattern": { "kind": "literal", "value": "rm -rf" },
        "ignoreInside": { "language": "bash", "contexts": contexts },
        "remediation": REMEDIATION,
        "fixtures": [{ "path": "scripts/x.sh", "content": "", "expect": null }]
    })])
}

#[test]
fn bash_comments_and_quoted_strings_are_skipped_and_code_is_not() {
    let both = || json!(["comment", "string"]);
    // Comments, single, ANSI-C and double-quoted strings are mentions.
    let clean = "#!/bin/sh\n# rm -rf build\necho 'rm -rf a' $'rm -rf b' \"rm -rf c\"\n";
    let dir = repo();
    write(dir.path(), "scripts/clean.sh", clean);
    assert_eq!(agree(dir.path(), &no_rm(both()), &["--all-matches"], 0), []);

    // A skipped mention does not hide the command after it, and `$(...)`,
    // `${...}` and `$((...))` inside double quotes are code.
    let mixed =
        "echo \"rm -rf x\"; rm -rf y # rm -rf z\necho \"a $(rm -rf q) ${v:-$(rm -rf w)}\"\n";
    let dir = repo();
    write(dir.path(), "scripts/run.bash", mixed);
    assert_eq!(
        agree(dir.path(), &no_rm(both()), &["--all-matches"], 1),
        [(1, 18, 17), (2, 11, 47), (2, 28, 64)]
    );
    // Only the listed contexts are skipped.
    assert_eq!(
        agree(
            dir.path(),
            &no_rm(json!(["comment"])),
            &["--all-matches"],
            1
        ),
        [(1, 7, 6), (1, 18, 17), (2, 11, 47), (2, 28, 64)]
    );
    assert_eq!(
        agree(dir.path(), &no_rm(json!(["string"])), &["--all-matches"], 1),
        [(1, 18, 17), (1, 29, 28), (2, 11, 47), (2, 28, 64)]
    );

    // A heredoc body is data the script feeds somewhere, so it is never
    // skipped, quoted delimiter or not. Tab-indented `<<-` closes normally.
    let heredoc = "cat <<'EOF'\nrm -rf a # rm -rf b\nEOF\ncat <<-END\n\trm -rf c\n\tEND\n";
    let dir = repo();
    write(dir.path(), "scripts/h.sh", heredoc);
    assert_eq!(
        agree(dir.path(), &no_rm(both()), &["--all-matches"], 1),
        [(2, 1, 12), (2, 12, 23), (5, 2, 48)]
    );

    // `#` inside a word does not start a comment, for bash or the grammar.
    let word = "echo a#rm -rf x\n# a comment ending in \\\n# rm -rf y\n";
    let dir = repo();
    write(dir.path(), "scripts/w.sh", word);
    assert_eq!(
        agree(dir.path(), &no_rm(both()), &["--all-matches"], 1),
        [(1, 8, 7)]
    );
}

#[test]
fn bash_constructs_the_grammar_reads_differently_cannot_be_judged() {
    for (content, message) in [
        // The grammar ends these heredocs at the indented, trailing-space or
        // `;` line and reads the rest of the body as code; bash does not.
        (
            "cat <<EOF\n EOF\n# rm -rf a\nEOF\n",
            "may end this heredoc elsewhere than the bash grammar near 1:5",
        ),
        (
            "cat <<EOF\nx\nEOF \nrm -rf a\nEOF\n",
            "may end this heredoc elsewhere than the bash grammar near 1:5",
        ),
        (
            "cat <<EOF;\nx\nEOF;\nrm -rf a\n",
            "may end this heredoc elsewhere than the bash grammar near 1:5",
        ),
        (
            "cat <<-EOF\n  x\n  EOF\nrm -rf a\nEOF\n",
            "may end this heredoc elsewhere than the bash grammar near 1:5",
        ),
        // A `\`-newline continuation joins `true` and `#`: bash runs `rm`.
        (
            "true\\\n# ; rm -rf a\n",
            "does not start a comment at the # near 2:1",
        ),
        // The grammar reads these as blanks, bash as part of a word.
        (
            "true\r# ; rm -rf a\n",
            "reads a carriage return, vertical tab or form feed as part of a word near 1:5",
        ),
        (
            "echo x\ntrue\u{b}# ; rm -rf a\n",
            "reads a carriage return, vertical tab or form feed as part of a word near 2:5",
        ),
        // Backquotes are one command_substitution node with $(...), but bash
        // re-reads their text, so nested `\`` runs `rm` here.
        (
            "echo `echo \\`rm -rf a\\``\n",
            "re-reads a backquoted `...` substitution with its own quoting rules near 1:6",
        ),
        ("rm -rf a\nif then\n", "cannot parse as Bash near"),
    ] {
        let dir = repo();
        write(dir.path(), "scripts/a.sh", content);
        let sha = commit(dir.path());
        for args in [
            vec!["check"],
            vec!["check", "--all-matches", "--commit", &sha],
        ] {
            let (stdout, stderr) = run(cli(&args, &no_rm(json!(["comment"])), dir.path()), 2);
            assert_eq!(stdout, "", "{content:?}");
            assert!(
                stderr.contains(&format!(
                    "[scripts/no-rm-rf] scripts/a.sh: ignoreInside cannot classify the match: bash {message}"
                )) || stderr.contains(&format!(
                    "[scripts/no-rm-rf] scripts/a.sh: ignoreInside cannot classify the match: {message}"
                )),
                "{content:?}: {stderr}"
            );
        }
    }

    // Without a candidate there is nothing to classify.
    let dir = repo();
    write(dir.path(), "scripts/a.sh", "echo `date`\r\n");
    commit(dir.path());
    assert_eq!(
        run(cli(&["check"], &no_rm(json!(["comment"])), dir.path()), 0).0,
        ""
    );

    // The grammar covers .sh and .bash only.
    write(dir.path(), "scripts/run", "rm -rf a\n");
    commit(dir.path());
    let (_, stderr) = run(cli(&["check"], &no_rm(json!(["comment"])), dir.path()), 2);
    assert!(
        stderr.contains(
            "[scripts/no-rm-rf] scripts/run: ignoreInside for bash classifies .sh and .bash files only; narrow the path scope"
        ),
        "{stderr}"
    );
}

/// A text rule on `paths` that skips matches in `contexts` of `language`.
fn scoped(language: &str, paths: &str, pattern: &str, contexts: Value) -> Vec<u8> {
    policy(&[json!({
        "id": "source/no-call", "kind": "text", "paths": [paths],
        "pattern": { "kind": "literal", "value": pattern },
        "ignoreInside": { "language": language, "contexts": contexts },
        "remediation": REMEDIATION,
        "fixtures": [{ "path": "x", "content": "", "expect": null }]
    })])
}

/// `stderr` of a check that cannot classify a match, in the working tree and
/// at the exact commit.
fn unclassified(root: &Path, policy: &[u8], path: &str, message: &str) {
    let sha = commit(root);
    for args in [
        vec!["check"],
        vec!["check", "--all-matches", "--commit", &sha],
    ] {
        let (stdout, stderr) = run(cli(&args, policy, root), 2);
        assert_eq!(stdout, "");
        assert!(
            stderr.contains(&format!("[source/no-call] {path}: {message}")),
            "{message}: {stderr}"
        );
    }
}

#[test]
fn go_comments_strings_raw_strings_and_struct_tags_are_skipped_and_code_is_not() {
    let both = || json!(["comment", "string"]);
    let go = "// os.Exit(1) is banned\npackage main\n\n/* os.Exit(2) */\ntype T struct {\n\tA int `help:\"os.Exit(3)\"`\n\tB int \"os.Exit(4)\"\n}\n\nfunc f() {\n\ta := \"os.Exit(5)\"\n\tb := `raw\nos.Exit(6)`\n\tos.Exit(7) // os.Exit(8)\n}\n";
    let dir = repo();
    write(dir.path(), "cmd/main.go", go);
    let exit = |contexts| scoped("go", "cmd/**", "os.Exit(", contexts);
    assert_eq!(
        agree(dir.path(), &exit(both()), &["--all-matches"], 1),
        [(14, 2, 175)]
    );
    // Comments only: the struct tags and the strings are reported.
    let lines = |found: Vec<(u64, u64, u64)>| -> Vec<u64> { found.iter().map(|f| f.0).collect() };
    assert_eq!(
        lines(agree(
            dir.path(),
            &exit(json!(["comment"])),
            &["--all-matches"],
            1
        )),
        [6, 7, 11, 13, 14]
    );
    // Strings only: the comments are reported.
    assert_eq!(
        lines(agree(
            dir.path(),
            &exit(json!(["string"])),
            &["--all-matches"],
            1
        )),
        [1, 4, 14, 14]
    );

    // A rune literal is a string; the same character in code is not.
    let dir = repo();
    write(
        dir.path(),
        "cmd/r.go",
        "package main\n\nvar r = '+'\nvar q = '\\''\nvar s = 1 + 2\n",
    );
    assert_eq!(
        agree(
            dir.path(),
            &scoped("go", "cmd/**", "+", json!(["string"])),
            &["--all-matches"],
            1
        ),
        [(5, 11, 49)]
    );
}

#[test]
fn go_directive_comments_are_reported() {
    // Directives instruct the toolchain, so they are never skipped as
    // comments; an ordinary comment that mentions the same text is.
    let go = "//go:build linux\n// +build linux\n\n// linux only\npackage main\n\n//go:generate sh -c \"echo linux\"\n//nolint:linux\n/*line linux.go:1*/\n// go:linux is prose\nvar a = 1\n";
    let dir = repo();
    write(dir.path(), "cmd/d.go", go);
    let lines: Vec<u64> = agree(
        dir.path(),
        &scoped("go", "cmd/**", "linux", json!(["comment", "string"])),
        &["--all-matches"],
        1,
    )
    .iter()
    .map(|finding| finding.0)
    .collect();
    // Line 7's quoted "echo linux" is inside the directive, not a Go string.
    assert_eq!(lines, [1, 2, 7, 8, 9]);
}

#[test]
fn go_files_that_cannot_be_classified_cannot_be_judged() {
    let exit = |contexts| scoped("go", "cmd/**", "os.Exit(", contexts);
    // cgo compiles the comment before `import "C"` as C.
    let dir = repo();
    write(
        dir.path(),
        "cmd/c.go",
        "package main\n\n// void f() { os.Exit(1); }\nimport \"C\"\n",
    );
    unclassified(
        dir.path(),
        &exit(json!(["comment"])),
        "cmd/c.go",
        "ignoreInside cannot classify the match: Go file imports \"C\" near 4:8, and cgo compiles the comment before it as C; narrow the path scope",
    );
    // Strings alone do not depend on the preamble: the comment is reported.
    assert_eq!(
        agree(dir.path(), &exit(json!(["string"])), &[], 1),
        [(3, 15, 28)]
    );

    let dir = repo();
    write(
        dir.path(),
        "cmd/bad.go",
        "package main\n\nfunc f( {\n\tos.Exit(1)\n}\n",
    );
    unclassified(
        dir.path(),
        &exit(json!(["comment"])),
        "cmd/bad.go",
        "ignoreInside cannot classify the match: cannot parse as Go near",
    );

    let dir = repo();
    write(dir.path(), "cmd/main.go.txt", "os.Exit(1)\n");
    unclassified(
        dir.path(),
        &exit(json!(["comment"])),
        "cmd/main.go.txt",
        "ignoreInside for go classifies .go files only; narrow the path scope",
    );
}

#[test]
fn python_comments_strings_and_docstrings_are_skipped_and_f_string_code_is_not() {
    let both = || json!(["comment", "string"]);
    let py = concat!(
        "\"\"\"Module docstring: eval(a)\"\"\"\n",
        "# eval(b)\n",
        "def f(x, y, z):\n",
        "    \"\"\"eval(c)\"\"\"\n",
        "    s = b\"eval(d)\" + rb'eval(e)' + r\"eval(f)\" + u\"eval(g)\" + Rb'''eval(h)'''\n",
        "    t = '''\n",
        "eval(i)\n",
        "'''\n",
        "    u = f\"eval(j) {eval(x)} {x!r:>{eval(y)}} {f'{eval(z)}'} {'eval(k)'} {{eval(l)}}\"\n",
        "    v = rf'eval(m) {eval(x)}' + t'eval(n) {eval(y)}'\n",
        "    w = f\"\"\"{x  # eval(o)\n",
        "    }\"\"\"\n",
        "    return eval(x)  # eval(p)\n",
    );
    let dir = repo();
    write(dir.path(), "app/m.py", py);
    let call = |contexts| scoped("python", "app/**", "eval(", contexts);
    let at = |found: Vec<(u64, u64, u64)>| -> Vec<(u64, u64)> {
        found.iter().map(|f| (f.0, f.1)).collect()
    };
    // Only the interpolations' code and the return are reported. The
    // `{{eval(l)}}` escape is literal text; `'eval(k)'` is a string inside
    // an interpolation; `# eval(o)` is a comment inside one.
    assert_eq!(
        at(agree(dir.path(), &call(both()), &["--all-matches"], 1)),
        [(9, 20), (9, 36), (9, 50), (10, 21), (10, 44), (13, 12)]
    );
    // Comments only: docstrings and every string literal are reported.
    let comments = at(agree(
        dir.path(),
        &call(json!(["comment"])),
        &["--all-matches"],
        1,
    ));
    assert_eq!(
        comments,
        [
            (1, 22),
            (4, 8),
            (5, 11),
            (5, 25),
            (5, 38),
            (5, 51),
            (5, 67),
            (7, 1),
            (9, 11),
            (9, 20),
            (9, 36),
            (9, 50),
            (9, 63),
            (9, 75),
            (10, 12),
            (10, 21),
            (10, 35),
            (10, 44),
            (13, 12)
        ]
    );
    // Strings only: the comments are reported, including one inside an
    // interpolation.
    let strings = at(agree(
        dir.path(),
        &call(json!(["string"])),
        &["--all-matches"],
        1,
    ));
    assert_eq!(
        strings,
        [
            (2, 3),
            (9, 20),
            (9, 36),
            (9, 50),
            (10, 21),
            (10, 44),
            (11, 19),
            (13, 12),
            (13, 23)
        ]
    );

    // CRLF line ends and a UTF-8 coding declaration classify normally.
    let dir = repo();
    write(
        dir.path(),
        "app/w.py",
        "# -*- coding: utf-8 -*-\r\n# eval(a)\r\nx = 'eval(b)'\r\neval(x)\r\n",
    );
    assert_eq!(at(agree(dir.path(), &call(both()), &[], 1)), [(4, 1)]);
}

#[test]
fn python_files_that_cannot_be_classified_cannot_be_judged() {
    let call = || scoped("python", "app/**", "eval(", json!(["comment", "string"]));
    for (path, content, message) in [
        // Python ends the comment at the carriage return and runs the call.
        (
            "app/a.py",
            "x = 1\n# note\reval(x)\n",
            "ignoreInside cannot classify the match: Python reads a carriage return without a newline as a line end near 2:7",
        ),
        // UTF-7 decodes `+AAo-` to a newline, so the call is code.
        (
            "app/a.py",
            "# -*- coding: utf-7 -*-\n# +AAo-eval(x)\n",
            "ignoreInside cannot classify the match: Python decodes this file as utf-7, declared near 1:1, not as UTF-8",
        ),
        (
            "app/a.py",
            "#!/usr/bin/env python\n# vim: set fileencoding=latin-1 :\n# eval(x)\n",
            "ignoreInside cannot classify the match: Python decodes this file as latin-1, declared near 2:1",
        ),
        (
            "app/a.py",
            "def f(:\n    eval(x)\n",
            "ignoreInside cannot classify the match: cannot parse as Python near 1:7",
        ),
        (
            "app/a.pyw",
            "eval(x)\n",
            "ignoreInside for python classifies .py and .pyi files only; narrow the path scope",
        ),
    ] {
        let dir = repo();
        write(dir.path(), path, content);
        unclassified(dir.path(), &call(), path, message);
    }

    // Without a candidate there is nothing to classify.
    let dir = repo();
    write(dir.path(), "app/a.py", "# -*- coding: utf-7 -*-\nx = 1\r");
    commit(dir.path());
    assert_eq!(run(cli(&["check"], &call(), dir.path()), 0).0, "");
}

#[test]
fn go_and_python_fixtures_classify_matches_like_a_scan() {
    let mut rule: Value = serde_json::from_slice::<Value>(&scoped(
        "python",
        "app/**",
        "eval(",
        json!(["comment", "string"]),
    ))
    .unwrap()["rules"][0]
        .clone();
    rule["fixtures"] = json!([
        { "path": "app/a.py", "content": "\"\"\"eval(a)\"\"\"\n# eval(b)\n", "expect": null },
        { "path": "app/a.py", "content": "f\"eval(a) {eval(b)}\"\n", "expect": { "line": 1, "column": 12 } },
        { "path": "app/a.py", "content": "# x\reval(b)\n", "expect": null }
    ]);
    let (stdout, _) = run(cli(&["test"], &policy(&[rule]), Path::new(ROOT)), 1);
    assert!(
        stdout.starts_with(
            "app/a.py:1:1: [source/no-call] fixture 3 cannot be judged: ignoreInside cannot classify the match: Python reads a carriage return"
        ),
        "{stdout}"
    );
    assert!(
        !stdout.contains("fixture 1 ") && !stdout.contains("fixture 2 "),
        "{stdout}"
    );

    let mut rule: Value = serde_json::from_slice::<Value>(&scoped(
        "go",
        "cmd/**",
        "os.Exit(",
        json!(["comment", "string"]),
    ))
    .unwrap()["rules"][0]
        .clone();
    rule["fixtures"] = json!([
        { "path": "cmd/a.go", "content": "package a\n\n// os.Exit(1)\nvar s = `os.Exit(2)`\n", "expect": null },
        {
            "path": "cmd/a.go",
            "content": "package a\n\nfunc f() { os.Exit(1); _ = \"os.Exit(2)\"; os.Exit(3) }\n",
            "expectAll": [{ "line": 3, "column": 12 }, { "line": 3, "column": 42 }]
        }
    ]);
    let (stdout, _) = run(cli(&["test"], &policy(&[rule]), Path::new(ROOT)), 0);
    assert_eq!(stdout, "2 fixtures passed\n");
}

#[test]
fn go_and_python_contexts_are_classified_in_bounded_time() {
    // A wide file and a deeply nested one: the walk is one cursor pass.
    let lines = 4_000;
    let mut wide = String::new();
    let mut deep = String::from("x = ");
    for _ in 0..lines {
        wide.push_str("x = f\"eval(a) {eval(b)}\"  # eval(c)\n");
        deep.push_str("[  # eval(a)\n");
    }
    deep.push_str("'eval(b)'");
    deep.push_str(&"]".repeat(lines));
    deep.push_str("\neval(c)\n");
    let mut go = String::from("package p\n\nfunc f() {\n");
    for _ in 0..lines {
        go.push_str("\tif true { // os.Exit(1)\n\t\t_ = `os.Exit(2)`\n");
    }
    go.push_str("\tos.Exit(3)\n");
    go.push_str(&"\t}\n".repeat(lines));
    go.push_str("}\n");
    let dir = repo();
    write(dir.path(), "app/wide.py", &wide);
    write(dir.path(), "app/deep.py", &deep);
    write(dir.path(), "cmd/deep.go", &go);
    let both = || json!(["comment", "string"]);
    let started = std::time::Instant::now();
    assert_eq!(
        agree(
            dir.path(),
            &scoped("python", "app/**", "eval(", both()),
            &["--all-matches"],
            1
        )
        .len(),
        lines + 1
    );
    assert_eq!(
        agree(
            dir.path(),
            &scoped("go", "cmd/**", "os.Exit(", both()),
            &["--all-matches"],
            1
        )
        .len(),
        1
    );
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}
