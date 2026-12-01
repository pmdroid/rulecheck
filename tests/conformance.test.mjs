// Runs the capability matrix in docs/examples/conformance: every exact and
// partial intent's rules, fixtures and cases through the public commands, and
// checks that docs/src/content/docs/capabilities.md labels each intent the same
// way. With RULECHECK_INSTALLED_BIN it drives an installed `rulecheck`;
// otherwise it builds with tools/build.mjs and pipes to the evaluator
// (RULECHECK_BIN, default target/debug/rulecheck-evaluator).
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

// Per-rule status is presentation; these fixtures pin findings and diagnostics.
const diagnostics = (stderr) => stderr.replace(/^(?:PASS(?: \(within baseline\))?|FAIL|ERROR|NOT CHECKED) \[[^\n]+\]\n/gm, "");

const root = fileURLToPath(new URL("../", import.meta.url));
const corpus = join(root, "docs/examples/conformance");
const page = readFileSync(join(root, "docs/src/content/docs/capabilities.md"), "utf8");
const matrix = JSON.parse(readFileSync(join(corpus, "matrix.json"), "utf8"));
const installed = process.env.RULECHECK_INSTALLED_BIN && resolve(process.env.RULECHECK_INSTALLED_BIN);
const evaluator = resolve(process.env.RULECHECK_BIN ?? join(root, "target/debug/rulecheck-evaluator"));
// RULECHECK_CONFORMANCE_OUT=FILE appends each case's actual result to FILE as
// one JSON line, for checking by hand before it goes into matrix.json.
const record = process.env.RULECHECK_CONFORMANCE_OUT;

const EXIT = { clean: 0, violation: 1, incomplete: 2 };
const STATUSES = ["exact", "partial", "unsupported"];
const COVERS = ["presence", "absence", "scoped-exception", "conditional", "collection", "relation",
  "text-extraction", "path-extraction", "malformed", "existing-debt"];
const FORMATS = ["paths", "code", "yaml", "json", "hcl", "multi-file"];
const PROPOSALS = ["selector-text-filter", "where-contains", "extract-skips-comments", "document-local-subset",
  "static-hcl", "jsonc-parser", "finding-level-baseline", "relative-reference",
  "derived-expected-value", "collection-assertions"];
const intents = matrix.intents;
const runnable = intents.filter(({ status }) => status !== "unsupported");
// An intent's rules are in <dir>/rules, or in <dir>/<rules> when several
// approaches to one intent share the same trees.
const rulesOf = ({ dir, rules = "rules" }) => `${dir}/${rules}`;

function run(bin, args, { cwd, input, env } = {}) {
  const result = spawnSync(bin, args, { cwd, input, env, encoding: "utf8", timeout: 120_000 });
  assert.ifError(result.error);
  return result;
}

test("matrix shape", () => {
  assert.equal(matrix.matrixVersion, 1);
  const ids = intents.map(({ id }) => id);
  assert.deepEqual([...new Set(ids)], ids, "intent IDs are unique");
  for (const intent of intents) {
    const where = intent.id;
    assert.ok(STATUSES.includes(intent.status), `${where}: status`);
    assert.ok(intent.intent && intent.tool, `${where}: intent and tool`);
    for (const tag of intent.covers) assert.ok(COVERS.includes(tag), `${where}: unknown cover ${tag}`);
    for (const format of intent.formats) assert.ok(FORMATS.includes(format), `${where}: unknown format ${format}`);
    if (intent.status === "unsupported") {
      // Nothing runs, so nothing can pass: the matrix names the gap and the tool to use.
      assert.equal(intent.tool, "none", `${where}: an unsupported intent has no Rulecheck tool`);
      assert.equal(intent.dir, undefined, `${where}: an unsupported intent has no corpus`);
      assert.equal(intent.cases, undefined, `${where}: an unsupported intent has no cases`);
      assert.ok(intent.gap && intent.use, `${where}: an unsupported intent names its gap and the tool to use`);
      assert.ok(intent.proposal === undefined || PROPOSALS.includes(intent.proposal), `${where}: proposal ${intent.proposal}`);
      continue;
    }
    assert.ok(existsSync(join(corpus, rulesOf(intent))), `${where}: ${rulesOf(intent)}`);
    const names = intent.cases.map(({ name }) => name);
    assert.deepEqual([...new Set(names)], names, `${where}: case names are unique`);
    for (const { name, overlays, intended, actual } of intent.cases) {
      assert.ok(intended in EXIT, `${where} ${name}: intended`);
      assert.ok(actual === undefined || (actual in EXIT && actual !== intended),
        `${where} ${name}: actual is set only where it differs from intended`);
      for (const overlay of overlays) assert.ok(existsSync(join(corpus, intent.dir, overlay)), `${where} ${name}: ${overlay}`);
    }
    const gaps = intent.cases.filter(({ actual }) => actual);
    if (intent.status === "exact") {
      // An exact intent has a clean case and a violation case, and Rulecheck agrees with every case.
      assert.equal(gaps.length, 0, `${where}: an exact intent has no gap case`);
      assert.ok(names.includes("pass") && names.includes("violation"), `${where}: pass and violation cases`);
      assert.equal(intent.gap, undefined, `${where}: an exact intent has no gap`);
    } else {
      // A partial intent pins at least one case where Rulecheck's answer differs from the intent.
      assert.ok(gaps.length > 0, `${where}: a partial intent pins its gap in a case`);
      assert.ok(intent.gap, `${where}: a partial intent describes its gap`);
      assert.ok(PROPOSALS.includes(intent.proposal), `${where}: proposal ${intent.proposal}`);
    }
  }
  // Every corpus directory belongs to an intent.
  const dirs = readdirSync(corpus, { withFileTypes: true }).filter((entry) => entry.isDirectory()).map(({ name }) => name);
  assert.deepEqual(dirs.sort(), [...new Set(runnable.map(({ dir }) => dir))].sort());
  // The corpus covers every situation and format the guide promises.
  for (const tag of COVERS) assert.ok(intents.some(({ covers }) => covers.includes(tag)), `no intent covers ${tag}`);
  for (const format of FORMATS) assert.ok(intents.some(({ formats }) => formats.includes(format)), `no intent covers ${format}`);
  for (const status of STATUSES) assert.ok(intents.some((intent) => intent.status === status), `no ${status} intent`);
});

test("the guide labels every intent as the matrix does", () => {
  // Starlight's heading anchors: lowercase, punctuation dropped, spaces to hyphens.
  const headings = [...page.matchAll(/^### (.+)$/gm)]
    .map(([, text]) => text.toLowerCase().replace(/[^a-z0-9 -]/g, "").trim().replace(/ /g, "-"));
  const rows = [...page.matchAll(/^\| `([^`]+)` \| (exact|partial|unsupported) \|/gm)].map(([, id, status]) => [id, status]);
  assert.deepEqual(rows, intents.map(({ id, status }) => [id, status]));
  for (const proposal of PROPOSALS) {
    assert.ok(headings.includes(proposal), `capabilities.md has no ### heading for ${proposal}`);
    assert.ok(intents.some((intent) => intent.proposal === proposal), `no intent needs ${proposal}`);
  }
  for (const intent of intents.filter(({ proposal }) => proposal)) {
    assert.ok(page.includes(`(#${intent.proposal})`), `${intent.id}: the guide links its proposal`);
  }
});

// An installed CLI sets up its compiler on the first run and says so on
// stderr. Do that here, so the cases below compare only the expected diagnostics.
test("installed CLI is set up", { skip: !installed }, (t) => {
  const repo = checkout(t, rulesOf(runnable[0]), []);
  const result = cli(repo, "validate", [], rulesOf(runnable[0]));
  assert.equal(result.status, 0, result.stderr);
});

for (const rules of [...new Set(runnable.map(rulesOf))]) {
  test(`${rules} fixtures pass with strict coverage`, (t) => {
    const repo = checkout(t, rules, []);
    const result = cli(repo, "test", ["--strict-fixtures"], rules);
    assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
    assert.match(result.stdout, /every selected rule has a positive fixture/);
  });
}

for (const intent of runnable) {
  for (const kase of intent.cases) {
    test(`${intent.id} ${kase.name}`, (t) => {
      const repo = checkout(t, rulesOf(intent), kase.overlays.map((overlay) => `${intent.dir}/${overlay}`));
      const args = intent.args ?? [];
      const outcome = kase.actual ?? kase.intended;
      const scan = (extra = []) => {
        const result = cli(repo, "check", [...args, ...extra], rulesOf(intent));
        if (record) {
          const { status, stdout, stderr } = result;
          appendFileSync(record, `${JSON.stringify({ id: intent.id, case: kase.name, status, stdout, stderr })}\n`);
        }
        assert.equal(result.status, EXIT[outcome], `${result.stdout}\n${result.stderr}`);
        assert.equal(result.stdout, lines(kase.stdout));
        assert.equal(diagnostics(result.stderr), lines(kase.stderr));
        return result;
      };
      scan();
      if (kase.commit) {
        // The exact commit judges the same tree the same way.
        git(repo, "-c", "user.name=Rulecheck", "-c", "user.email=rulecheck@example.invalid",
          "-c", "commit.gpgsign=false", "commit", "-qm", kase.name);
        scan(["--commit", git(repo, "rev-parse", "HEAD").trim()]);
      }
    });
  }
}

const lines = (list = []) => list.map((line) => `${line}\n`).join("");

function git(cwd, ...args) {
  const result = run("git", args, { cwd });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout;
}

// A fresh repository with a rules directory of the corpus in .rulecheck/rules
// and the overlay directories copied in order, every file staged.
function checkout(t, rules, overlays) {
  const repo = realpathSync(mkdtempSync(join(tmpdir(), "rulecheck-conformance-")));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  git(repo, "init", "-q");
  mkdirSync(join(repo, ".rulecheck"));
  cpSync(join(corpus, rules), join(repo, ".rulecheck/rules"), { recursive: true });
  for (const overlay of overlays) cpSync(join(corpus, overlay), repo, { recursive: true });
  git(repo, "add", "-f", "-A");
  return repo;
}

// Runs from the repository root; `test` takes no --root in the evaluator. The
// installed CLI builds the policy on every run. Without it, the policy of each
// rules directory is built once, since every case that uses it has the same rules.
const policies = new Map();
function cli(repo, command, args, rules) {
  if (installed) return run(installed, [command, ...args], { cwd: repo });
  if (!policies.has(rules)) {
    const build = run(process.execPath, [join(root, "tools/build.mjs"), "--root", repo], { cwd: repo });
    assert.equal(build.status, 0, build.stderr);
    policies.set(rules, build.stdout);
  }
  return run(evaluator, [command, ...args], { cwd: repo, input: policies.get(rules) });
}
