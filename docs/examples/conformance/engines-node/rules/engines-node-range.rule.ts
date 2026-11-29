import { defineRule } from "@pmdroid/rulecheck";

// A present engines.node must be a non-empty string. JSON keeps types, so null,
// a number or an empty string is reported at the value.
export default defineRule({
  id: "packages/engines-node-range",
  kind: "structured",
  paths: ["packages/*/package.json"],
  structure: { format: "json", path: [{ key: "engines" }, { key: "node" }], assert: { kind: "matches", pattern: "\\S" } },
  remediation: "Set engines.node to a version range string such as \">=24\".",
  fixtures: [
    { path: "packages/ui/package.json", content: "{ \"engines\": { \"node\": \">=24\" } }\n", expect: null },
    { path: "packages/ui/package.json", content: "{ \"engines\": { \"node\": null } }\n", expect: { line: 1, column: 24 } },
    { path: "packages/ui/package.json", content: "{ \"engines\": { \"node\": 24 } }\n", expect: { line: 1, column: 24 } },
  ],
});
