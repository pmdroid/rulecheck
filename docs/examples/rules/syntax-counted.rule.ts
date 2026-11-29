import { defineRule } from "@pmdroid/rulecheck";

// The same function-body selector as the comment recipe, with a different
// node kind. No evaluator change is needed for a new syntax rule.
const functionBody = {
  kinds: [
    "function_declaration",
    "function_expression",
    "generator_function_declaration",
    "generator_function",
    "arrow_function",
    "method_definition",
  ],
  field: "body",
};

// matches: "all" lets --all-matches, baselines and expectAll count every
// selected node. The default check still reports the first one per file.
export default defineRule({
  id: "source/no-non-null-assertion",
  kind: "syntax",
  paths: ["src/**/*.ts", "src/**/*.tsx"],
  selector: { language: "typescript", node: "non_null_expression", inside: functionBody, matches: "all" },
  remediation: "Check for null or undefined instead of asserting with !.",
  fixtures: [
    { path: "src/app.ts", content: "function f(m: Map<string, number>) {\n  return m.get(\"a\")!;\n}\n", expect: { line: 2, column: 10 } },
    { path: "src/app.tsx", content: "export const App = (p: { n?: string }) => <p>{p.n!}</p>;\n", expect: { line: 1, column: 47 } },
    // The first node, as rulecheck check reports it by default.
    { path: "src/user.ts", content: "function f() {\nconst a = user!.name;\nconst b = list[0]!;\n}\n", expect: { line: 2, column: 11 } },
    // Every node, as rulecheck check --all-matches and baselines count them.
    {
      path: "src/user.ts",
      content: "function f() {\nconst a = user!.name;\nconst b = list[0]!;\n}\n",
      expectAll: [{ line: 2, column: 11 }, { line: 3, column: 11 }],
    },
    // Nested assertions are two nodes that start at the same place.
    {
      path: "src/user.ts",
      content: "function f() {\nconst c = user!.address!;\n}\n",
      expectAll: [{ line: 2, column: 11 }, { line: 2, column: 11 }],
    },
    // An assertion outside every function body isn't selected.
    { path: "src/user.ts", content: "const a = user!.name;\nconst b = list[0]!;\n", expectAll: [] },
    { path: "src/user.ts", content: "export const name = user?.name ?? \"\";\n", expectAll: [] },
    // Neither !=, !== nor a ! prefix is an assertion, and neither is a ! in a comment, a string or a definite-assignment field.
    { path: "src/user.ts", content: "function f() {\n  if (a != b && !c) run();\n}\n", expectAll: [] },
    { path: "src/app.ts", content: "function f(a: number, b: number) {\n  return a !== b && !a;\n}\n", expect: null },
    { path: "src/app.ts", content: "function f() {\n  // value!\n  return \"done!\";\n}\n", expect: null },
    { path: "src/app.ts", content: "class A {\n  name!: string;\n}\n", expect: null },
  ],
});
