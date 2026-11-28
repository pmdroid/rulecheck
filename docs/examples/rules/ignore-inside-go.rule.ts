import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "go/no-panic",
  kind: "text",
  paths: ["internal/**/*.go"],
  pattern: { kind: "regex", value: "\\bpanic\\(" },
  // Skip a match that lies wholly inside a comment or a string, rune or raw literal.
  ignoreInside: { language: "go", contexts: ["comment", "string"] },
  remediation: "Return an error instead of calling panic.",
  fixtures: [
    // Comments, interpreted and raw strings and struct tags are mentions.
    {
      path: "internal/store/store.go",
      content: "package store\n\n// Never panic(err) here.\ntype Item struct {\n\tName string `doc:\"no panic(x)\"`\n}\n\nconst help = \"panic(x) is banned\"\nconst usage = `multiline\npanic(x)`\n",
      expect: null,
    },
    // A skipped mention does not hide the call after it on the same line.
    {
      path: "internal/store/store.go",
      content: "package store\n\nfunc f(err error) { _ = \"panic(err)\"; panic(err) }\n",
      expect: { line: 3, column: 39 },
    },
    // A directive instructs the toolchain, so it is not a comment and is reported.
    {
      path: "internal/store/gen.go",
      content: "package store\n\n//go:generate sh -c \"panic(1)\"\n",
      expect: { line: 3, column: 22 },
    },
  ],
});
