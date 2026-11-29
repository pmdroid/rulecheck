import { defineRule } from "@pmdroid/rulecheck";

// Intent: every workspace package has a README beside its package.json. A
// README in a subdirectory does not count. Both sides are read from paths only.
export default defineRule({
  id: "packages/readme-present",
  kind: "consistency",
  paths: ["packages/*/package.json", "packages/*/README.md"],
  consistency: {
    form: "subset",
    left: {
      name: "packages",
      paths: ["packages/*/package.json"],
      extract: { from: "path", pattern: "^packages/([^/]+)/package\\.json$" },
    },
    right: {
      name: "readmes",
      paths: ["packages/*/README.md"],
      extract: { from: "path", pattern: "^packages/([^/]+)/README\\.md$" },
    },
  },
  remediation: "Add packages/<name>/README.md beside the package's package.json.",
  fixtures: [
    {
      files: [{ path: "packages/ui/package.json" }, { path: "packages/ui/README.md" }],
      expectFindings: [],
    },
    {
      files: [{ path: "packages/ui/package.json" }, { path: "packages/ui/README.md" }, { path: "packages/cli/package.json" }],
      expectFindings: [{ path: "packages/cli/package.json", line: 1, column: 1 }],
    },
  ],
});
