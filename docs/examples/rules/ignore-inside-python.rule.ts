import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "python/no-eval",
  kind: "text",
  paths: ["app/**/*.py"],
  pattern: { kind: "regex", value: "\\beval\\(" },
  // Skip a match in a # comment or a string literal. Docstrings are strings.
  ignoreInside: { language: "python", contexts: ["comment", "string"] },
  remediation: "Parse the input with ast.literal_eval or json.loads.",
  fixtures: [
    // Comments, docstrings, bytes, raw and triple-quoted strings are mentions.
    {
      path: "app/calc.py",
      content: "\"\"\"Never eval(text) here.\"\"\"\n# eval(text) is banned\nNOTE = b\"eval(x)\" + r'eval(y)' + '''\neval(z)\n'''\n",
      expect: null,
    },
    // An f-string's literal text is a string, but its {...} interpolation is code.
    {
      path: "app/calc.py",
      content: "def show(text):\n    return f\"eval(text) = {eval(text)}\"\n",
      expect: { line: 2, column: 28 },
    },
    // A string nested in an interpolation is still a string.
    {
      path: "app/calc.py",
      content: "def show(name):\n    return f\"{name!r} {'eval(x)'}\"\n",
      expect: null,
    },
  ],
});
