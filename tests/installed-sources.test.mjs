// The test harness uses Node. The standalone binary gets only Git on PATH.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

// Only execute a binary at a known build or Cargo install location. The
// environment selects a test target but cannot supply the command to spawn.
const configured = process.env.RULECHECK_INSTALLED_BIN;
const targets = [
  fileURLToPath(new URL("../target/cli-install/bin/rulecheck", import.meta.url)),
  fileURLToPath(new URL("../target/debug/rulecheck", import.meta.url)),
  fileURLToPath(new URL("../target/release/rulecheck", import.meta.url)),
];
const installed = configured && targets.find((target) => target === resolve(configured));
if (configured && !installed) throw new Error("Install the test CLI with cargo install --path . --root target/cli-install");
const marker = 'import { defineRule } from "@pmdroid/rulecheck";\n';
const rule = marker + [
  'const pattern = { kind: "literal", value: `obsolete` };',
  'export default defineRule({',
  '  id: "demo/no-old", kind: "text", paths: ["*.txt"],',
  '  excludeSets: ["shared/generated"], pattern: pattern,',
  '  remediation: "Remove it.", fixtures: [',
  '    { path: "a.txt", content: "obsolete", expect: { line: 1, column: 1 } },',
  '    { path: "a.txt", content: "clean", expect: null },',
  '  ],',
  '});',
].join("\n");

function setup(t) {
  const dir = mkdtempSync(join(tmpdir(), "rulecheck-native-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const cwd = join(dir, "repo");
  const path = join(cwd, ".rulecheck/rules/a.rule.ts");
  const set = join(cwd, ".rulecheck/sets/shared/generated.set.ts");
  const bin = join(dir, "bin");
  mkdirSync(bin);
  symlinkSync(execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim(), join(bin, "git"));
  mkdirSync(join(cwd, ".rulecheck/rules"), { recursive: true });
  mkdirSync(join(cwd, ".rulecheck/sets/shared"), { recursive: true });
  writeFileSync(path, rule);
  writeFileSync(set, 'import { defineGlobSet } from "@rulecheck/sdk";\nexport default defineGlobSet({ version: 1, globs: ["generated.txt"] });');
  writeFileSync(join(cwd, "a.txt"), "clean");
  writeFileSync(join(cwd, "generated.txt"), "obsolete");
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
  git("init", "-q");
  git("add", ".");
  git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "demo");
  const cache = join(dir, "cache");
  const run = (args, code = 0) => {
    const result = spawnSync(installed, args, {
      cwd, encoding: "utf8", timeout: 15000,
      env: { ...process.env, PATH: bin, XDG_CACHE_HOME: cache },
    });
    assert.ifError(result.error);
    assert.equal(result.status, code, args.join(" ") + result.stderr);
    assert.ok(!existsSync(join(cache, "rulecheck")));
    return result;
  };
  return { path, set, run, sha: git("rev-parse", "HEAD") };
}

test("standalone CLI uses only Git and loads rules and sets from the same snapshot", { skip: !installed }, (t) => {
  const { path, set, run, sha } = setup(t);
  for (const command of ["check", "test", "validate", "list", "baseline", "schema", "help", "--version"]) {
    run([command]);
  }
  const list = ["list", "--format", "json"];
  const inventory = run(list).stdout;
  writeFileSync(set, "invalid");
  writeFileSync(path, "invalid");
  run(["check"], 2);
  run(["check", "--commit", sha]);
  assert.equal(run([...list, "--commit", sha]).stdout, inventory);
});

test("unsupported TypeScript and unsafe sources fail closed", { skip: !installed }, (t) => {
  const { path, run } = setup(t);
  for (const source of [
    rule.replace("pattern: pattern", "pattern: getPattern()"),
    rule.replace("pattern: pattern", "pattern: process.env.PATTERN"),
    rule.replace("pattern: pattern", "pattern: pattern, pattern: pattern"),
    rule.replace("pattern: pattern", "...pattern"),
    rule.replace("const pattern", "let pattern"),
    rule.replace("`obsolete`", "`obsolete${value}`"),
    rule.replace("defineRule }", "defineRule as defineRule }"),
    marker + "export default defineRule({",
    " ".repeat(128 * 1024 + 1),
  ]) {
    writeFileSync(path, source);
    const result = JSON.parse(run(["check", "--format", "json"], 2).stdout);
    assert.match(result.diagnostics[0].message, /a\.rule\.ts:\d+:\d+:/);
  }
  writeFileSync(path, rule.replace("pattern: pattern", "pattern: getPattern()"));
  const [error] = JSON.parse(run(["validate", "--format", "json"], 2).stdout).diagnostics;
  assert.equal(error.file, ".rulecheck/rules/a.rule.ts");
  assert.equal(error.line, 5);
  assert.ok(error.column > 1);
  symlinkSync(path, path + ".link");
  assert.match(run(["validate"], 2).stderr, /regular file or directory/);
});
