import { defineRule } from "@pmdroid/rulecheck";

// Intent: every feature flag defined in config/flags.yml has its own page
// docs/flags/<flag>.md. Pages for removed flags are allowed.
export default defineRule({
  id: "docs/flags-documented",
  kind: "consistency",
  paths: ["config/flags.yml", "docs/flags/*.md"],
  consistency: {
    form: "subset",
    left: {
      name: "flags",
      paths: ["config/flags.yml"],
      extract: { from: "yaml", path: [{ key: "flags" }, { each: "mapping" }], take: "key" },
    },
    right: { name: "pages", paths: ["docs/flags/*.md"], extract: { from: "path", pattern: "^docs/flags/([^/]+)\\.md$" } },
  },
  remediation: "Add docs/flags/<flag>.md for every flag in config/flags.yml.",
  fixtures: [
    {
      files: [
        { path: "config/flags.yml", content: "flags:\n  beta-search: {default: false}\n" },
        { path: "docs/flags/beta-search.md" },
        { path: "docs/flags/retired.md" },
      ],
      expectFindings: [],
    },
    {
      files: [
        { path: "config/flags.yml", content: "flags:\n  beta-search: {}\n  fast-export: {}\n" },
        { path: "docs/flags/beta-search.md" },
      ],
      expectFindings: [{ path: "config/flags.yml", line: 3, column: 3 }],
    },
  ],
});
