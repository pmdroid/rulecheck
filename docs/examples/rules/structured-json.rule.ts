import { defineRule } from "@pmdroid/rulecheck";

// A workspace package must never be published by accident, so private is the
// JSON boolean true. JSON keeps types: the string "true", false and null are
// all findings. A package without the key passes here; the companion rule
// packages/private-declared reports it.
export default defineRule({
  id: "packages/private-true",
  kind: "structured",
  paths: ["packages/*/package.json"],
  structure: {
    format: "json",
    path: [{ key: "private" }],
    assert: { kind: "equals", value: true },
  },
  remediation: 'Set "private": true, a boolean, in the package manifest.',
  fixtures: [
    { path: "packages/ui/package.json", content: '{ "name": "@acme/ui", "private": true }\n', expect: null },
    // The string "true" is not the boolean, and the finding points at the value.
    {
      path: "packages/ui/package.json",
      content: '{ "name": "@acme/ui", "private": "true" }\n',
      expect: { line: 1, column: 34 },
    },
    { path: "packages/ui/package.json", content: '{\n  "private": false\n}\n', expect: { line: 2, column: 14 } },
    // null is a value, not a missing key.
    { path: "packages/ui/package.json", content: '{\n  "private": null\n}\n', expect: { line: 2, column: 14 } },
    // Keys compare after decoding escapes, and columns count Unicode scalars.
    {
      path: "packages/ui/package.json",
      content: '{ "name": "ünïcode", "priv\\u0061te": "yes" }\n',
      expect: { line: 1, column: 38 },
    },
    // Only the top-level key counts.
    {
      path: "packages/ui/package.json",
      content: '{ "publishConfig": { "private": false }, "private": true }\n',
      expect: null,
    },
    { path: "packages/ui/package.json", content: '{ "name": "@acme/ui" }\n', expect: null },
  ],
});
