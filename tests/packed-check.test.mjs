import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";

const stock = resolve("target/debug/rulecheck-evaluator");
const scanner = resolve("target/debug/examples/packed_check");

function run(bin, args, cwd, more = {}) {
  return spawnSync(bin, args, { cwd, encoding: "utf8", ...more });
}

test("trusted policy checks a different exact head with Node absent", (t) => {
  const root = mkdtempSync(join(tmpdir(), "packed-rulecheck-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args) => {
    const r = run("git", args, root);
    assert.equal(r.status, 0, r.stderr);
    return r.stdout.trim();
  };
  const commit = () => {
    git("add", "-A");
    git("-c", "user.name=Rulecheck", "-c", "user.email=test@example.invalid", "-c",
      "commit.gpgsign=false", "commit", "-qm", "fixture");
    return git("rev-parse", "HEAD");
  };
  git("init", "-q");
  mkdirSync(join(root, ".rulecheck/rules"), { recursive: true });
  const rule = join(root, ".rulecheck/rules/todo.rule.ts");
  writeFileSync(rule, `import { defineRule } from "@pmdroid/rulecheck";
    export default defineRule({ id: "source/no-todo", kind: "text", paths: ["**/*.txt"],
      pattern: { kind: "literal", value: "TODO" }, remediation: "Remove TODO.",
      fixtures: [{ path: "a.txt", content: "TODO", expect: { line: 1, column: 1 } }] });`);
  const file = join(root, "a.txt");
  writeFileSync(file, "clean");
  const base = commit();
  writeFileSync(file, "TODO");
  const head = commit();
  const packing = run(process.execPath, ["tools/pack-policy.mjs", root, base, stock], process.cwd());
  assert.equal(packing.status, 0, packing.stderr);
  const digest = packing.stderr.trim();
  const bundle = join(root, "bundle");
  writeFileSync(bundle, packing.stdout);

  const withoutNode = join(root, "bin");
  mkdirSync(withoutNode);
  const gitBin = run("sh", ["-c", "command -v git"], root).stdout.trim();
  symlinkSync(gitBin, join(withoutNode, "git"));
  const env = { ...process.env, PATH: withoutNode };
  const checked = run(scanner, [stock, root, head, base, bundle, digest], root, { env });
  assert.equal(checked.status, 1, checked.stderr);
  const regular = run(stock, ["check", "--root", root, "--commit", head, "--format", "json"], root,
    { input: JSON.parse(packing.stdout).policy });
  assert.equal(checked.stdout, regular.stdout);

  const clean = run(scanner, [stock, root, base, base, bundle, digest], root, { env });
  assert.equal(clean.status, 0, clean.stderr);
  const stale = run(scanner, [stock, root, head, head, bundle, digest], root, { env });
  assert.equal(stale.status, 2);
  assert.match(stale.stderr, /different policy commit/);
  writeFileSync(bundle, packing.stdout + " ");
  const corrupted = run(scanner, [stock, root, head, base, bundle, digest], root, { env });
  assert.equal(corrupted.status, 2);
  assert.match(corrupted.stderr, /trusted digest/);
});
