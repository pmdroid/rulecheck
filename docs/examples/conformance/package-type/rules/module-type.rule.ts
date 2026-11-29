import { defineRule } from "@pmdroid/rulecheck";

// Intent: typed membership. A package that declares "type" sets it to one of
// the strings "module" or "commonjs". The key is optional. JSON keeps types,
// so `true` or a number is not a member, and neither is a string that only
// contains a member.
export default defineRule({
  id: "packages/module-type",
  kind: "structured",
  paths: ["packages/*/package.json"],
  structure: { format: "json", path: [{ key: "type" }], assert: { kind: "matches", pattern: "^(?:module|commonjs)$" } },
  remediation: "Set \"type\" to \"module\" or \"commonjs\".",
  fixtures: [
    { path: "packages/ui/package.json", content: "{ \"type\": \"module\" }\n", expect: null },
    { path: "packages/ui/package.json", content: "{ \"name\": \"ui\" }\n", expect: null },
    { path: "packages/ui/package.json", content: "{ \"type\": \"esm\" }\n", expect: { line: 1, column: 11 } },
    { path: "packages/ui/package.json", content: "{ \"type\": \"module-ish\" }\n", expect: { line: 1, column: 11 } },
    { path: "packages/ui/package.json", content: "{ \"type\": true }\n", expect: { line: 1, column: 11 } },
  ],
});
