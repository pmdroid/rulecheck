import { defineRule } from "@pmdroid/rulecheck";

// Intent: every workflow declares a top-level permissions block, so its jobs
// never run with the repository's default token permissions. A job-level
// block or a comment does not count.
export default defineRule({
  id: "ci/permissions-declared",
  kind: "structured",
  paths: [".github/workflows/*.yml", ".github/workflows/*.yaml"],
  structure: { format: "yaml", path: [{ key: "permissions" }], assert: { kind: "present" } },
  remediation: "Add a top-level permissions block, such as permissions: { contents: read }.",
  fixtures: [
    { path: ".github/workflows/ci.yml", content: "on: push\npermissions:\n  contents: read\njobs: {}\n", expect: null },
    { path: ".github/workflows/ci.yml", content: "on: push\npermissions: {}\n", expect: null },
    {
      path: ".github/workflows/lint.yml",
      content: "on: push\n# permissions: read-all\njobs:\n  lint:\n    permissions:\n      contents: read\n",
      expect: { line: 1, column: 1 },
    },
  ],
});
