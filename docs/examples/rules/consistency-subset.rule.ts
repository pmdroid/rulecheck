import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "features/listed-in-inventory",
  kind: "consistency",
  // The selected inventory: every feature definition and the inventory file.
  paths: ["features/*/definition.yml", "config/features.yml"],
  consistency: {
    form: "subset",
    // Each feature is named by its directory: features/<name>/definition.yml. The file is not read.
    left: {
      name: "defined",
      paths: ["features/*/definition.yml"],
      extract: { from: "path", pattern: "^features/([^/]+)/definition\\.yml$" },
    },
    // Each listed feature is a key of the features mapping in config/features.yml.
    right: {
      name: "inventory",
      paths: ["config/features.yml"],
      extract: { from: "yaml", path: [{ key: "features" }, { each: "mapping" }], take: "key" },
    },
  },
  remediation: "List the feature under features in config/features.yml.",
  fixtures: [
    // Every defined feature is listed. The extra retired-export key is allowed.
    {
      files: [
        { path: "features/search/definition.yml" },
        { path: "features/billing/definition.yml" },
        { path: "config/features.yml", content: "features:\n  billing: {}\n  search:\n    owner: search-team\n  retired-export: {}\n" },
      ],
      expectFindings: [],
    },
    // A feature the inventory does not list is reported at its definition file.
    {
      files: [
        { path: "features/search/definition.yml" },
        { path: "features/export/definition.yml" },
        { path: "config/features.yml", content: "features:\n  search: {}\n" },
      ],
      expectFindings: [{ path: "features/export/definition.yml", line: 1, column: 1 }],
    },
  ],
});
