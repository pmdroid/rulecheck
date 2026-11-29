import { defineRule } from "@pmdroid/rulecheck";

// Intent: every package's tsconfig.json turns on compilerOptions.strict.
//
// Partial: tsconfig.json is JSON with comments (JSONC), and the json format is
// strict RFC 8259. A tsconfig.json with a comment or a trailing comma cannot be
// judged, so the check exits 2 instead of passing. Rulecheck has no JSONC parser.
export default defineRule({
  id: "packages/tsconfig-strict",
  kind: "structured",
  paths: ["packages/*/tsconfig.json"],
  structure: { format: "json", path: [{ key: "compilerOptions" }, { key: "strict" }], assert: { kind: "equals", value: true } },
  remediation: "Set \"strict\": true, a boolean, under compilerOptions.",
  fixtures: [
    { path: "packages/ui/tsconfig.json", content: "{ \"compilerOptions\": { \"strict\": true } }\n", expect: null },
    { path: "packages/ui/tsconfig.json", content: "{ \"compilerOptions\": { \"strict\": \"true\" } }\n", expect: { line: 1, column: 34 } },
    { path: "packages/ui/tsconfig.json", content: "{ \"compilerOptions\": { \"strict\": false } }\n", expect: { line: 1, column: 34 } },
  ],
});
