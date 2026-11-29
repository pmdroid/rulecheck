import { defineRule } from "@pmdroid/rulecheck";

// Intent: UI modules under src/ui/ never import src/db/ by a relative path.
//
// Approach 3 of 3: a syntax rule that selects the source string of each
// import and re-export statement, so comments and unrelated strings never
// match. `ignore` drops bare package names such as "react".
//
// Partial: a selector can drop nodes by their text but not keep only the ones
// that name src/db/, so every relative import is reported, the permitted
// ones too. A literal dynamic import is a call, not an import statement, so
// it passes.
export default defineRule({
  id: "imports/ui-relative-imports",
  kind: "syntax",
  paths: ["src/ui/**/*.ts"],
  selector: {
    language: "typescript",
    node: "string",
    inside: { kinds: ["import_statement", "export_statement"], field: "source" },
    ignore: [{ kind: "regex", value: "^[\"'][^.]" }],
  },
  remediation: "Call src/db through the API layer instead of importing it from UI code.",
  fixtures: [
    { path: "src/ui/a.ts", content: "import { query } from \"../db/client\";\n", expect: { line: 1, column: 23 } },
    { path: "src/ui/a.ts", content: "import React from \"react\";\nconst s = \"../db/client\";\n", expect: null },
    // The known overmatch, pinned: a permitted import is reported.
    { path: "src/ui/a.ts", content: "import { f } from \"../shared/f\";\n", expect: { line: 1, column: 19 } },
  ],
});
