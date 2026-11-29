import { defineRule } from "@pmdroid/rulecheck";

// Intent, with engines-node-range.rule.ts: every workspace package declares
// the Node.js versions it supports as an engines.node string.
export default defineRule({
  id: "packages/engines-node-present",
  kind: "structured",
  paths: ["packages/*/package.json"],
  structure: { format: "json", path: [{ key: "engines" }, { key: "node" }], assert: { kind: "present" } },
  remediation: "Declare the supported Node.js range in engines.node.",
  fixtures: [
    { path: "packages/ui/package.json", content: "{ \"engines\": { \"node\": \">=24\" } }\n", expect: null },
    { path: "packages/ui/package.json", content: "{ \"engines\": { \"npm\": \">=10\" } }\n", expect: { line: 1, column: 14 } },
    { path: "package.json", content: "{}\n", expect: null },
  ],
});
