import { defineRule } from "@pmdroid/rulecheck";

// Intent: Dependabot updates the pinned GitHub Actions, so the updates list has
// an entry for the github-actions ecosystem. Other entries are fine.
export default defineRule({
  id: "ci/dependabot-covers-actions",
  kind: "structured",
  paths: [".github/dependabot.yml"],
  structure: {
    format: "yaml",
    path: [{ key: "updates" }, { each: "sequence", where: { key: "package-ecosystem", equals: "github-actions" } }],
    assert: { kind: "present" },
  },
  remediation: "Add an updates entry with package-ecosystem: github-actions.",
  fixtures: [
    {
      path: ".github/dependabot.yml",
      content: "version: 2\nupdates:\n  - package-ecosystem: npm\n    directory: /\n  - package-ecosystem: github-actions\n    directory: /\n",
      expect: null,
    },
    {
      path: ".github/dependabot.yml",
      content: "version: 2\nupdates:\n  - package-ecosystem: npm\n    directory: /github-actions # github-actions\n",
      // Reported at the first entry of the updates list, the deepest node the path reached.
      expect: { line: 3, column: 3 },
    },
  ],
});
