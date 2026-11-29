import { defineRule } from "@pmdroid/rulecheck";

// Intent: exact cardinality. Exactly one backend is the default.
//
// Partial: `present` with a `where` filter proves at least one default, so a
// list with none is reported. Nothing counts the kept entries, so a second
// default passes. A collection assertion would report it at the second
// default entry.
export default defineRule({
  id: "config/one-default-backend",
  kind: "structured",
  paths: ["config/backends.yml"],
  structure: {
    format: "yaml",
    path: [{ key: "backends" }, { each: "sequence", where: { key: "default", equals: "true" } }],
    assert: { kind: "present" },
  },
  remediation: "Mark exactly one backend with default: true.",
  fixtures: [
    { path: "config/backends.yml", content: "backends:\n  - name: a\n    default: true\n  - name: b\n", expect: null },
    { path: "config/backends.yml", content: "backends:\n  - name: a\n  - name: b\n    default: false\n", expect: { line: 2, column: 3 } },
  ],
});
