import { defineRule } from "@pmdroid/rulecheck";

// The same `from` clause for files one directory deeper, where src/db/ is
// two steps up. `../db/` from here is src/ui/db/, which is allowed.
export default defineRule({
  id: "imports/ui-no-db-depth-2",
  kind: "text",
  paths: ["src/ui/*/*.ts"],
  pattern: { kind: "regex", value: "\\bfrom\\s*[\"']\\.\\./\\.\\./db[/\"']" },
  ignoreInside: { language: "typescript", contexts: ["comment", "string"] },
  remediation: "Call src/db through the API layer instead of importing it from UI code.",
  fixtures: [
    { path: "src/ui/widgets/a.ts", content: "import { query } from \"../../db/client\";\n", expect: { line: 1, column: 18 } },
    { path: "src/ui/widgets/a.ts", content: "import { rows } from \"../db/rows\";\n", expect: null },
  ],
});
