import { defineRule } from "@pmdroid/rulecheck";

// Every workspace package declares private. present only asks for the key, so
// packages/private-true checks its value.
export default defineRule({
  id: "packages/private-declared",
  kind: "structured",
  paths: ["packages/*/package.json"],
  structure: {
    format: "json",
    path: [{ key: "private" }],
    assert: { kind: "present" },
  },
  remediation: 'Add "private": true to the package manifest.',
  fixtures: [
    { path: "packages/ui/package.json", content: '{ "name": "@acme/ui", "private": true }\n', expect: null },
    // A missing key is reported at the object that lacks it.
    { path: "packages/ui/package.json", content: '{ "name": "@acme/ui" }\n', expect: { line: 1, column: 1 } },
    {
      path: "packages/ui/package.json",
      content: '{\n  "publishConfig": { "private": true }\n}\n',
      expect: { line: 1, column: 1 },
    },
    // A key that is present with the value null is present.
    { path: "packages/ui/package.json", content: '{ "private": null }\n', expect: null },
  ],
});
