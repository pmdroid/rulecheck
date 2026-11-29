import { defineRule } from "@pmdroid/rulecheck";

// Intent: UI modules under src/ui/ never import src/db/ by a relative path.
//
// Approach 2 of 3: a text regex for any quoted relative path that ends in
// db/, in every file under src/ui/, skipping comments. It finds static
// imports, re-exports and literal dynamic imports at any depth.
//
// Partial: it overmatches. It doesn't resolve the path, so `../db/rows` from
// src/ui/widgets/, which is src/ui/db/, is reported. ignoreInside can't skip
// other strings, because the import source is a string too, so an unrelated
// string that quotes the path is reported.
export default defineRule({
  id: "imports/ui-no-db-path",
  kind: "text",
  paths: ["src/ui/**/*.ts"],
  pattern: { kind: "regex", value: "[\"'](?:\\.\\./)+db[/\"']" },
  ignoreInside: { language: "typescript", contexts: ["comment"] },
  remediation: "Call src/db through the API layer instead of importing it from UI code.",
  fixtures: [
    { path: "src/ui/a.ts", content: "export const load = () => import(\"../db/client\");\n", expect: { line: 1, column: 34 } },
    { path: "src/ui/a.ts", content: "import { rows } from \"./db/rows\";\n// \"../db/client\"\n", expect: null },
    // The known overmatch, pinned: this resolves to src/ui/db/rows.
    { path: "src/ui/widgets/a.ts", content: "import { rows } from \"../db/rows\";\n", expect: { line: 1, column: 22 } },
  ],
});
