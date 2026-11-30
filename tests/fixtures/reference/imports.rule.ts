import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "architecture/relative-import",
  kind: "syntax",
  paths: ["src/ui/**/*.ts", "src/ui/**/*.tsx"],
  selector: {
    language: "typescript",
    node: "string",
    matches: "all",
    reference: {
      kind: "relative-import",
      forbid: "src/db/**",
      message: "Forbidden reference {specifier} resolves to {target}.",
    },
  },
  remediation: "Import through the public boundary.",
  fixtures: [
    {
      path: "src/ui/deep/query.ts",
      content: "const typed = load<typeof import('../../db/typed')>();",
      expectAll: [{ line: 1, column: 34 }],
    },
    {
      path: "src/ui/deep/view.tsx",
      content: "import { q } from '../../db/query';\nexport * from '../../db/types';\nconst load = import(/* chunk */ '../../db/lazy');\n",
      expectAll: [{ line: 1, column: 19 }, { line: 2, column: 15 }, { line: 3, column: 33 }],
    },
    {
      path: "src/ui/deep/view.ts",
      content: "// import '../../db/query'\nconst s = '../../db/query';\nimport('./db/query');\nimport('../../db/' + q);\nimport('@org/db');\nimport('../../../../outside');\n",
      expectAll: [],
    },
  ],
});
