import { defineRule } from "@pmdroid/rulecheck";

// Intent: filtered presence. At least one deploy target is enabled. A missing
// or empty targets list has no enabled target either.
export default defineRule({
  id: "deploy/enabled-target",
  kind: "structured",
  paths: ["deploy/targets.yml"],
  structure: {
    format: "yaml",
    path: [{ key: "targets" }, { each: "sequence", where: { key: "enabled", equals: "true" } }],
    assert: { kind: "present" },
  },
  remediation: "Enable at least one target in deploy/targets.yml.",
  fixtures: [
    { path: "deploy/targets.yml", content: "targets:\n  - name: eu\n    enabled: true\n", expect: null },
    { path: "deploy/targets.yml", content: "targets:\n  - name: eu\n    enabled: false\n", expect: { line: 2, column: 3 } },
    { path: "deploy/targets.yml", content: "targets: []\n", expect: { line: 1, column: 10 } },
    { path: "deploy/targets.yml", content: "regions: [eu]\n", expect: { line: 1, column: 1 } },
  ],
});
