import { defineRule } from "@pmdroid/rulecheck";

// Intent: a job on a self-hosted runner sets timeout-minutes, because a hung
// job holds the machine. Jobs on hosted runners may rely on the default.
//
// Partial: `where` compares one scalar, so it keeps `runs-on: self-hosted` but
// leaves out a label list such as `runs-on: [self-hosted, linux]`. Those jobs
// are not checked.
export default defineRule({
  id: "ci/self-hosted-timeout",
  kind: "structured",
  paths: [".github/workflows/*.yml"],
  structure: {
    format: "yaml",
    path: [{ key: "jobs" }, { each: "mapping", where: { key: "runs-on", equals: "self-hosted" } }],
    assert: { kind: "has-key", key: "timeout-minutes" },
  },
  remediation: "Set timeout-minutes on every job that runs on a self-hosted runner.",
  fixtures: [
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  hosted:\n    runs-on: ubuntu-latest\n  build:\n    runs-on: self-hosted\n",
      // Reported at the job key.
      expect: { line: 4, column: 3 },
    },
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  build:\n    runs-on: self-hosted\n    timeout-minutes: 30\n",
      expect: null,
    },
    // The known gap, pinned: a label list is left out by `where`.
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  build:\n    runs-on: [self-hosted, linux]\n",
      expect: null,
    },
  ],
});
