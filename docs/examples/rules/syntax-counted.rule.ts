import { defineRule } from "@pmdroid/rulecheck";

// matches: "all" lets --all-matches, baselines and expectAll count every
// selected node. The default check still reports the first one per file.
export default defineRule({
  id: "source/count-non-null-assertions",
  kind: "syntax",
  paths: ["src/**/*.ts", "src/**/*.tsx"],
  selector: { language: "typescript", node: "non_null_expression", matches: "all" },
  remediation: "Check for null or undefined instead of asserting with !.",
  fixtures: [
    { path: "src/user.ts", content: "export const name = user?.name ?? \"\";\n", expectAll: [] },
    // The first node, as rulecheck check reports it by default.
    { path: "src/user.ts", content: "const a = user!.name;\nconst b = list[0]!;\n", expect: { line: 1, column: 11 } },
    // Every node, as rulecheck check --all-matches and baselines count them.
    {
      path: "src/user.ts",
      content: "const a = user!.name;\nconst b = list[0]!;\n",
      expectAll: [{ line: 1, column: 11 }, { line: 2, column: 11 }],
    },
    // Nested assertions are two nodes that start at the same place.
    {
      path: "src/user.ts",
      content: "const c = user!.address!;\n",
      expectAll: [{ line: 1, column: 11 }, { line: 1, column: 11 }],
    },
    // Neither != nor a ! prefix is an assertion.
    { path: "src/user.ts", content: "if (a != b && !c) run();\n", expectAll: [] },
  ],
});
