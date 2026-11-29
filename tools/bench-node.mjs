#!/usr/bin/env node
// Measures what an installed `rulecheck` needs Node.js for, and what Node costs
// a check, on a synthetic checkout.
//
//   node tools/bench-node.mjs --bin PATH/TO/rulecheck [--rules N] [--files N] [--runs N]
//
// --bin is a Cargo- or release-archive-installed `rulecheck`; its
// `rulecheck-evaluator` must sit beside it. The script creates a throwaway Git
// repository with N rules (default 24, cycling through literal, regex,
// TypeScript syntax and structured JSON rules) and N clean TypeScript files
// (default 400, about 4 KiB each) plus one package.json per package.
//
// With Node.js on PATH it reports the median wall time (of --runs, default 5) of:
//   - `node -e 0`, the bare start of one Node.js process;
//   - the builder alone (this checkout's tools/build.mjs, which the installed CLI embeds);
//   - `rulecheck validate`, which builds and loads the policy without scanning;
//   - `rulecheck-evaluator check` with the built policy on stdin, the scan alone;
//   - `rulecheck check`, the whole command.
// Then it runs every command with a PATH that holds only git, and reports each
// exit code and the first line of stderr. The compiler cache lives in a
// temporary XDG_CACHE_HOME that is set up once before timing. Every file and
// rule is synthetic.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const checkout = fileURLToPath(new URL("..", import.meta.url));
const builder = join(checkout, "tools", "build.mjs");

function option(name, fallback) {
  const index = process.argv.indexOf(name);
  if (index < 0) return fallback;
  const value = process.argv[index + 1];
  if (typeof fallback === "number") {
    const number = Number(value);
    if (!Number.isInteger(number) || number < 1) throw new Error(`${name} requires a positive integer`);
    return number;
  }
  if (!value) throw new Error(`${name} requires a value`);
  return value;
}

const bin = option("--bin", "");
if (!bin) {
  console.error("usage: node tools/bench-node.mjs --bin PATH/TO/rulecheck [--rules N] [--files N] [--runs N]");
  process.exit(2);
}
const rulecheck = resolve(bin);
const evaluator = join(dirname(rulecheck), "rulecheck-evaluator");
const rules = option("--rules", 24);
const files = option("--files", 400);
const runs = option("--runs", 5);
const packages = 4;

const work = mkdtempSync(join(tmpdir(), "rulecheck-bench-node-"));
const repo = join(work, "repo");
const cache = join(work, "cache");
const noNode = join(work, "no-node-bin");
const env = { ...process.env, XDG_CACHE_HOME: cache };

function run(cmd, args, { input, environment = env, codes = [0] } = {}) {
  const result = spawnSync(cmd, args, { cwd: repo, input, env: environment, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (result.error) throw result.error;
  if (codes && !codes.includes(result.status)) {
    throw new Error(`${cmd} ${args.join(" ")} exited ${result.status}\n${result.stderr}`);
  }
  return result;
}

function write(path, data) {
  mkdirSync(dirname(join(repo, path)), { recursive: true });
  writeFileSync(join(repo, path), data);
}

function rule(n) {
  const pkg = `packages/p${n % packages}`;
  const kinds = [
    `kind: "text", paths: ["${pkg}/src/**/*.ts"], pattern: { kind: "literal", value: "LIT_${n}_" },
  fixtures: [{ path: "${pkg}/src/x.ts", content: "LIT_${n}_\\n", expect: { line: 1, column: 1 } }],`,
    `kind: "text", paths: ["${pkg}/src/**/*.ts"], pattern: { kind: "regex", value: "\\\\bRE_${n}_[0-9]+\\\\b" },
  fixtures: [{ path: "${pkg}/src/x.ts", content: "RE_${n}_1\\n", expect: { line: 1, column: 1 } }],`,
    `kind: "syntax", paths: ["${pkg}/src/**/*.ts"],
  selector: { language: "typescript", node: "comment", inside: { kinds: ["function_declaration"], field: "body" },
    ignore: [{ kind: "literal", value: "keep-${n}" }] },
  fixtures: [{ path: "${pkg}/src/x.ts", content: "function f() {\\n  // c\\n}\\n", expect: { line: 2, column: 3 } }],`,
    `kind: "structured", paths: ["${pkg}/package.json"],
  structure: { format: "json", path: [{ key: "private" }], assert: { kind: "equals", value: true } },
  fixtures: [{ path: "${pkg}/package.json", content: "{ \\"private\\": false }\\n", expect: { line: 1, column: 14 } }],`,
  ];
  return `import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "bench/rule-${String(n).padStart(3, "0")}",
  ${kinds[n % kinds.length]}
  remediation: "Synthetic benchmark rule.",
});
`;
}

function source(n) {
  const lines = [`// File ${n}: synthetic source with no findings.`];
  for (let i = 0; lines.join("\n").length < 4096; i++) {
    lines.push(`export function value${i}(x: number): number {`, `  return x * ${i} + ${n};`, "}");
  }
  return `${lines.join("\n")}\n`;
}

function median(command) {
  const times = [];
  for (let i = 0; i < runs; i++) {
    const start = process.hrtime.bigint();
    command();
    times.push(Number(process.hrtime.bigint() - start) / 1e6);
  }
  times.sort((a, b) => a - b);
  return times[Math.floor(times.length / 2)];
}

try {
  mkdirSync(repo);
  run("git", ["init", "-q"]);
  for (let n = 0; n < rules; n++) write(`.rulecheck/rules/rule-${n}.rule.ts`, rule(n));
  for (let p = 0; p < packages; p++) write(`packages/p${p}/package.json`, `{ "name": "p${p}", "private": true }\n`);
  for (let n = 0; n < files; n++) write(`packages/p${n % packages}/src/file-${n}.ts`, source(n));
  run("git", ["add", "-A"]);

  // One-time compiler setup, outside the timings.
  run(rulecheck, ["validate"]);
  const policy = run(process.execPath, [builder, "--root", repo]).stdout;

  const timings = [
    ["node -e 0 (one Node.js start)", median(() => run(process.execPath, ["-e", "0"]))],
    ["builder alone (tools/build.mjs)", median(() => run(process.execPath, [builder, "--root", repo]))],
    ["rulecheck validate (build and load)", median(() => run(rulecheck, ["validate"]))],
    ["rulecheck-evaluator check (scan only)", median(() => run(evaluator, ["check", "--root", repo], { input: policy }))],
    ["rulecheck check (whole command)", median(() => run(rulecheck, ["check"]))],
  ];

  // A PATH with git and nothing else, so neither node nor npm can be found.
  mkdirSync(noNode);
  const git = spawnSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).stdout.trim();
  symlinkSync(git, join(noNode, "git"));
  const bare = { ...env, PATH: noNode };
  const commands = [["check"], ["baseline"], ["test"], ["list"], ["validate"], ["schema"], ["help"], ["--version"]];
  const without = commands.map((args) => {
    const result = run(rulecheck, args, { environment: bare, codes: null });
    return [args.join(" "), result.status, result.stderr.split("\n")[0]];
  });

  const scoped = run("git", ["ls-files", "-z", "--", "packages"]).stdout.split("\0").filter(Boolean).length;
  console.log(`synthetic checkout: ${rules} rules, ${files} source files, ${scoped} files in scope, ${runs} runs each`);
  console.log("\n| With Node.js on PATH | Median |");
  console.log("| --- | --- |");
  for (const [name, ms] of timings) console.log(`| ${name} | ${ms.toFixed(0)} ms |`);
  console.log("\n| Without Node.js on PATH | Exit | First line of stderr |");
  console.log("| --- | --- | --- |");
  for (const [name, status, line] of without) console.log(`| rulecheck ${name} | ${status} | ${line || "(none)"} |`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
