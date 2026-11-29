#!/usr/bin/env node
// Writes the rules described in rules.mts to .rulecheck/rules/generated/, or with
// --check reports missing, stale and unexpected files there without writing.
// Run it from any directory: paths are fixed relative to this file, never taken
// from arguments. Exit codes: 0 up to date or written, 1 out of date (--check),
// 2 usage error or an unsafe output path.
//
// Needs a Node.js release that runs TypeScript by stripping types (22.18 or later).
import { lstatSync, mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { fileName, renderRule } from "./banned-import.mts";
import { rules } from "./rules.mts";

const root = fileURLToPath(new URL("../../", import.meta.url));
const parents = [".rulecheck", ".rulecheck/rules"];
const outDir = ".rulecheck/rules/generated";
const source = "tools/rulecheck/rules.mts";
const regenerate = "run node tools/rulecheck/generate.mjs and commit the result";

class Unsafe extends Error {}

const lstat = (path) => {
  try {
    return lstatSync(root + path);
  } catch (error) {
    if (error.code === "ENOENT") return undefined;
    throw error;
  }
};

// Each parent must be a real directory, so a symlink can't send writes elsewhere.
function directory(path, create) {
  const stat = lstat(path);
  if (stat?.isDirectory()) return true;
  if (stat) throw new Unsafe(`${path}: expected a directory, not a symlink or file`);
  if (create) mkdirSync(root + path);
  return create;
}

function expectedFiles() {
  const files = new Map();
  for (const rule of rules) {
    const name = fileName(rule);
    if (files.has(name)) throw new Unsafe(`${outDir}/${name}: two parameter sets give this file; use distinct IDs`);
    files.set(name, renderRule(rule, source));
  }
  return new Map([...files].sort(([a], [b]) => (a < b ? -1 : 1)));
}

function main(args) {
  if (args.length > 1 || (args.length === 1 && args[0] !== "--check")) {
    console.error("usage: node tools/rulecheck/generate.mjs [--check]");
    return 2;
  }
  const check = args[0] === "--check";
  const expected = expectedFiles();
  const present = parents.every((path) => directory(path, !check)) && directory(outDir, !check);
  const entries = present ? readdirSync(root + outDir, { withFileTypes: true }) : [];
  const unexpected = entries.filter((entry) => !expected.has(entry.name)).map((entry) => entry.name).sort();
  // Judge every path before touching any, so an unsafe entry leaves the folder as it was.
  const outdated = [];
  for (const [name, content] of expected) {
    const path = `${outDir}/${name}`;
    const stat = lstat(path);
    if (stat && !stat.isFile()) throw new Unsafe(`${path}: expected a regular file, not a symlink or directory`);
    if (!stat || readFileSync(root + path, "utf8") !== content) outdated.push([path, content, stat]);
  }
  for (const name of unexpected) {
    const path = `${outDir}/${name}`;
    if (!check && !(lstat(path).isFile() && name.endsWith(".rule.ts"))) {
      throw new Unsafe(`${path}: not a generated rule; move it out of ${outDir}`);
    }
  }

  const problems = [];
  for (const [path, content, stat] of outdated) {
    if (check) problems.push(`${path}: ${stat ? "stale, differs from" : "missing, described in"} ${source}`);
    else writeFileSync(root + path, content);
  }
  for (const name of unexpected) {
    const path = `${outDir}/${name}`;
    if (check) problems.push(`${path}: unexpected, not described in ${source}`);
    else unlinkSync(root + path);
  }
  const written = outdated.length;

  if (check) {
    for (const problem of problems) console.log(problem);
    if (problems.length) {
      console.log(`${problems.length} generated rule file${problems.length === 1 ? " is" : "s are"} out of date; ${regenerate}`);
      return 1;
    }
    console.log(`${expected.size} generated rules are up to date`);
    return 0;
  }
  console.log(`${expected.size} generated rules: ${written} written, ${unexpected.length} removed, `
    + `${expected.size - written} unchanged`);
  return 0;
}

try {
  process.exitCode = main(process.argv.slice(2));
} catch (error) {
  if (!(error instanceof Unsafe)) throw error;
  console.error(`generate: ${error.message}`);
  process.exitCode = 2;
}
