import { defineRule } from "@pmdroid/rulecheck";

// Intent: no @ts-ignore directive in TypeScript; @ts-expect-error is the
// allowed escape hatch. A directive starts a comment, so the pattern anchors
// at the comment opener, and ignoreInside skips the same text inside strings.
export default defineRule({
  id: "source/no-ts-ignore",
  kind: "text",
  paths: ["src/**/*.ts", "src/**/*.tsx"],
  pattern: { kind: "regex", value: "(?://|/\\*+)[ \\t]*@ts-ignore\\b" },
  ignoreInside: { language: "typescript", contexts: ["string"] },
  remediation: "Use @ts-expect-error with a reason, or fix the type error.",
  fixtures: [
    { path: "src/a.ts", content: "// @ts-ignore\nconst n: number = value;\n", expect: { line: 1, column: 1 } },
    { path: "src/a.ts", content: "const n = 1; /* @ts-ignore */\n", expect: { line: 1, column: 14 } },
    { path: "src/a.ts", content: "// @ts-expect-error legacy types\nconst n: number = value;\n", expect: null },
    { path: "src/a.ts", content: "const help = \"// @ts-ignore is banned\";\n", expect: null },
    { path: "src/a.ts", content: "// we removed every @ts-ignore here\n", expect: null },
  ],
});
