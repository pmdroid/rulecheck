import { defineRule } from "@pmdroid/rulecheck";

// Intent: UI modules under src/ui/ never import src/db/ by a relative path.
// They may import src/shared/ and their own src/ui/db/.
//
// Approach 1 of 3: a text regex on the `from` clause, one rule per directory
// depth, so that the number of `../` steps resolves to src/db/. ignoreInside
// skips the same text in comments and inside other strings.
//
// Partial: `import("../db/client")` has no `from` clause and passes, and each
// deeper directory needs another rule. This rule covers files in src/ui/.
export default defineRule({
  id: "imports/ui-no-db-depth-1",
  kind: "text",
  paths: ["src/ui/*.ts"],
  pattern: { kind: "regex", value: "\\bfrom\\s*[\"']\\.\\./db[/\"']" },
  ignoreInside: { language: "typescript", contexts: ["comment", "string"] },
  remediation: "Call src/db through the API layer instead of importing it from UI code.",
  fixtures: [
    { path: "src/ui/a.ts", content: "import { query } from \"../db/client\";\n", expect: { line: 1, column: 18 } },
    { path: "src/ui/a.ts", content: "export * from '../db';\n", expect: { line: 1, column: 10 } },
    { path: "src/ui/a.ts", content: "import { rows } from \"./db/rows\";\nimport { f } from \"../shared/f\";\n", expect: null },
    { path: "src/ui/a.ts", content: "// from \"../db/client\"\nconst s = 'from \"../db/client\"';\n", expect: null },
  ],
});
