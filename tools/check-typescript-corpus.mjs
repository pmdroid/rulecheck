// Compare the same published sources on every run. Compile nothing and execute
// nothing from a corpus checkout: only the pinned TypeScript syntax parser reads it.
import { execFileSync } from "node:child_process";
import { lstatSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const sources = [
  {
    id: "typescript",
    repo: "https://github.com/microsoft/TypeScript.git",
    commit: "c63de15a992d37f0d6cec03ac7631872838602cb",
    paths: ["src/compiler", "src/services"],
  },
  {
    id: "tanstack-query",
    repo: "https://github.com/TanStack/query.git",
    commit: "e7916a9e2eb695531fe3aa7bc9983e3bc734889a",
    paths: ["packages", "examples"],
  },
];

const root = fileURLToPath(new URL("..", import.meta.url));
const temp = mkdtempSync(join(tmpdir(), "rulecheck-typescript-corpus-"));
const manifest = [];
const git = (cwd, ...args) =>
  execFileSync("git", ["-c", "core.hooksPath=/dev/null", ...args], {
    cwd,
    encoding: "utf8",
    maxBuffer: 4 * 1024 * 1024,
  });

try {
  for (const source of sources) {
    const cwd = join(temp, source.id);
    mkdirSync(cwd);
    git(cwd, "init", "-q");
    git(cwd, "fetch", "--no-tags", "--depth=1", source.repo, source.commit);
    if (git(cwd, "rev-parse", "FETCH_HEAD").trim() !== source.commit) {
      throw Error(`Unexpected corpus commit for ${source.id}`);
    }
    git(cwd, "checkout", "--detach", "-q", source.commit);
    const paths = git(cwd, "ls-files", "-z", "--", ...source.paths)
      .split("\0")
      .filter((path) => /\.(?:ts|tsx|mts|cts)$/.test(path));
    let accepted = 0;
    let tsx = 0;
    for (const path of paths) {
      const file = join(cwd, path);
      if (!lstatSync(file).isFile()) continue;
      const tree = ts.createSourceFile(
        path,
        readFileSync(file, "utf8"),
        ts.ScriptTarget.Latest,
        false,
        path.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
      );
      if (tree.parseDiagnostics.length) continue;
      manifest.push({ id: `${source.id}/${path}`, file });
      accepted++;
      if (path.endsWith(".tsx")) tsx++;
    }
    if (accepted === 0 || (source.id === "tanstack-query" && tsx === 0)) {
      throw Error(`Empty parser corpus for ${source.id}`);
    }
    console.log(`${source.id} ${source.commit.slice(0, 12)}: ${accepted}/${paths.length} syntax-valid files (${tsx} TSX)`);
  }
  const path = join(temp, "manifest.json");
  writeFileSync(path, JSON.stringify(manifest));
  execFileSync(
    "cargo",
    ["test", "--locked", "--bin", "rulecheck-evaluator", "syntax::corpus::public_typescript_corpus", "--", "--exact", "--ignored", "--nocapture"],
    { cwd: root, env: { ...process.env, RULECHECK_TS_CORPUS_MANIFEST: path }, stdio: "inherit" },
  );
} finally {
  rmSync(temp, { recursive: true, force: true });
}
