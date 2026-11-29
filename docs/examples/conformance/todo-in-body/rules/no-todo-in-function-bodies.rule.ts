import { defineRule } from "@pmdroid/rulecheck";

// Intent: TODO comments must not sit inside function bodies; a module-level
// TODO that plans the file is fine.
//
// Partial: a text rule can skip strings but cannot keep only matches inside a
// function body, and a syntax rule can select body comments but cannot keep
// only the ones whose text says TODO. This rule takes the text route, so it
// also reports a module-level TODO comment.
export default defineRule({
  id: "source/no-todo-in-function-bodies",
  kind: "text",
  paths: ["src/**/*.ts"],
  pattern: { kind: "regex", value: "\\bTODO\\b" },
  ignoreInside: { language: "typescript", contexts: ["string"] },
  remediation: "Do the work now, or move the TODO to an issue and link it from the module header.",
  fixtures: [
    { path: "src/a.ts", content: "export function f() {\n  // TODO: cache\n  return 1;\n}\n", expect: { line: 2, column: 6 } },
    { path: "src/a.ts", content: "export function f() {\n  return \"TODO\";\n}\n", expect: null },
    // The known gap, pinned: the intent allows this comment.
    { path: "src/a.ts", content: "// TODO: split this module\nexport const x = 1;\n", expect: { line: 1, column: 4 } },
  ],
});
