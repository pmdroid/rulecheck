import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "source/finish-handler",
  kind: "syntax",
  paths: ["src/**/*.ts"],
  selector: {
    language: "typescript",
    node: "function_declaration",
    matches: "all",
    condition: {
      when: { node: "call_expression", field: "function", equals: "start" },
      require: { node: "call_expression", field: "function", equals: "finish" },
      stopAt: ["arrow_function", "function_expression", "method_definition", "generator_function_declaration", "generator_function"],
      captureField: "name",
      message: "Handler {node} calls start without finish.",
    },
  },
  remediation: "Finish in this handler.",
  fixtures: [
    { path: "src/a.ts", content: "function a() { start(); finish(); }", expectAll: [] },
    { path: "src/a.ts", content: "function a() { start(); }\nfunction b() { finish(); }", expectAll: [{ line: 1, column: 1 }] },
    { path: "src/a.ts", content: "function a() { start(); /* finish() */ const hint = 'finish()'; const next = () => finish(); function nested() { finish(); } }", expectAll: [{ line: 1, column: 1 }] },
    { path: "src/a.ts", content: "function a() { const next = () => start(); const hint = 'start()'; }", expectAll: [] },
  ],
});
