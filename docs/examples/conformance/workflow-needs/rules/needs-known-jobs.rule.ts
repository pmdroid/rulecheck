import { defineRule } from "@pmdroid/rulecheck";

// Intent: every job a workflow job needs is a job of the same workflow.
//
// Partial: a consistency rule compares the values of every file in a scope
// together. With two workflows, a need that names a job of the other workflow
// passes. The sequence path also skips the scalar form `needs: build`.
export default defineRule({
  id: "ci/needs-known-jobs",
  kind: "consistency",
  paths: [".github/workflows/*.yml"],
  consistency: {
    form: "subset",
    left: {
      name: "needed",
      paths: [".github/workflows/*.yml"],
      extract: {
        from: "yaml",
        path: [{ key: "jobs" }, { each: "mapping" }, { key: "needs" }, { each: "sequence" }],
        take: "value",
      },
    },
    right: {
      name: "jobs",
      paths: [".github/workflows/*.yml"],
      extract: { from: "yaml", path: [{ key: "jobs" }, { each: "mapping" }], take: "key" },
    },
  },
  remediation: "Name a job of this workflow in needs, or add the job.",
  fixtures: [
    {
      files: [{ path: ".github/workflows/ci.yml", content: "jobs:\n  build: {}\n  test:\n    needs: [build]\n" }],
      expectFindings: [],
    },
    {
      files: [{ path: ".github/workflows/ci.yml", content: "jobs:\n  build: {}\n  deploy:\n    needs: [build, package]\n" }],
      expectFindings: [{ path: ".github/workflows/ci.yml", line: 4, column: 20 }],
    },
  ],
});
