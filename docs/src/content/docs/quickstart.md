---
title: Quickstart
description: Install the CLI, run two fixtures, and catch your first violation.
---

The npm package `@pmdroid/rulecheck` is the TypeScript authoring SDK, not the CLI. Install the CLI separately as shown below.

## 1. Install the CLI

Install Git and [Rust via rustup](https://rustup.rs/)
on Linux or macOS. Install the CLI from [crates.io](https://crates.io/crates/rulecheck):

```sh
cargo install --locked rulecheck
rulecheck --version
```

Cargo installs two independent executables. `rulecheck` reads TypeScript rules
directly with Oxc in Rust. `rulecheck-evaluator` accepts a JSON policy on stdin.
The installed CLI runs offline with Git alone. It needs no Node.js, npm,
compiler download or generated policy file.

To install without Rust, download a checksummed native archive for Linux x86-64 or
macOS on Apple silicon from a GitHub release, directly or with mise, as described in
[Install from release archives](../install/).

## 2. Try a rule

After adding the CLI to your PATH, try a literal rule in a throwaway Git repository:

```sh
demo=$(mktemp -d)
cd "$demo"
git init -q
mkdir -p .rulecheck/rules config
cat > .rulecheck/rules/no-legacy-mode.rule.ts <<'RULE'
import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/no-legacy-mode",
  kind: "text",
  paths: ["config/*.toml"],
  pattern: { kind: "literal", value: "legacy_mode = true" },
  remediation: "Remove legacy_mode or set it to false.",
  fixtures: [
    { path: "config/app.toml", content: "legacy_mode = false\n", expect: null },
    { path: "config/app.toml", content: "legacy_mode = true\n", expect: { line: 1, column: 1 } },
  ],
});
RULE
printf 'legacy_mode = false\n' > config/app.toml
git add .rulecheck/rules config/app.toml

rulecheck test --strict-fixtures
rulecheck check
printf 'legacy_mode = true\n' > config/app.toml
rulecheck check   # exit 1: config/app.toml:1:1 [config/no-legacy-mode]
```

## 3. Check your repository

Put rules in `.rulecheck/rules/**/*.rule.ts`, stage new candidate files, and run one command from the checkout root:

```bash
git add .rulecheck/rules path/to/file-you-want-to-check
rulecheck test    # run rule fixtures
rulecheck check   # 0 clean, 1 findings, 2 cannot judge
```

A text rule whose `paths` match no tracked file makes `check` exit 2 with `empty text scope`, so stage the files the rule covers before the first check. To type-check rules against the SDK, see [Authoring rules](../authoring/#type-check-rules-in-your-repository).

From another directory, use `rulecheck check --root /path/to/checkout`. A native parser worker passes the policy directly to the evaluator. No `policy.json` is written, and nothing from the checked repository is imported or run, including its package scripts and `node_modules`.

`rulecheck check` reads the working-tree contents of tracked regular files. Pass a full `--commit SHA` to inspect committed blobs instead.

## Common surprises when moving rules over

These come up most when you port checks from a grep script, a lint rule or a CI job into Rulecheck:

- **A new file isn't reported.** `check` scans files in the Git index. Run `git add` first, or pass `--untracked` for a local check before staging. In CI, check the exact commit with `--commit "$(git rev-parse HEAD)"` instead. See [when to pass `--untracked`](../cli/#when-to-pass---untracked).
- **The rule reports its own file.** Rule sources under `.rulecheck/` are scanned like any other file, so a broad scope such as `**/*.ts` finds the rule's pattern and fixture text. Add `exclude: [".rulecheck/**"]` to that rule ([recipe](../cookbook/#rule-sources-in-a-broad-scope)).
- **A JavaScript regex doesn't compile or matches differently.** Patterns use the Rust `regex` dialect, with no look-around or backreferences, Unicode `\d`, `\w` and `\b`, nested character classes, and inline flags instead of `/…/i`. See [Port a JavaScript regex](../authoring/#port-a-javascript-regex) for the differences and rewrites, and add a fixture for each input the old rule caught.
- **Only the first match per file is reported.** That is the v1 default. Pass `--all-matches` to count every text match ([Every match](../cli/#every-match)).
- **A command from these docs isn't installed.** `node tools/build.mjs` and the other `node tools/...` scripts need a Rulecheck source checkout. Cargo and the release archives install only `rulecheck` and `rulecheck-evaluator` ([Installed commands and checkout tools](../cli/#installed-commands-and-checkout-tools)).
