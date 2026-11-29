import { defineRule } from "@pmdroid/rulecheck";

// Intent: adopt a TODO ban on a codebase that already has TODOs. The existing
// ones are recorded in .rulecheck/baseline.json; a change that adds one fails.
export default defineRule({
  id: "source/no-todo",
  kind: "text",
  paths: ["src/**/*.ts"],
  pattern: { kind: "regex", value: "\\bTODO\\b" },
  remediation: "Do the work now, or file an issue instead of a TODO.",
  fixtures: [
    { path: "src/a.ts", content: "// TODO: one\nconst x = 1; // TODO: two\n", expectAll: [{ line: 1, column: 4 }, { line: 2, column: 17 }] },
    { path: "src/a.ts", content: "const todo = 1;\n", expect: null },
  ],
});
