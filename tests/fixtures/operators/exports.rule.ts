import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/export-destination",
  kind: "structured",
  paths: ["pkg.json"],
  structure: {
    format: "json",
    path: [{ key: "exports" }, { each: "mapping" }],
    assert: {
      kind: "equals-key-template",
      keyPattern: "^\\./(?P<name>[a-z]+)$",
      valueTemplate: "./dist/{name}.js",
      message: "Export {name} points to the wrong file.",
    },
  },
  remediation: "Point this export at its namesake.",
  fixtures: [
    { path: "pkg.json", content: '{"exports":{"./search":"./dist/search.js",".":false}}', expectAll: [] },
    { path: "pkg.json", content: '{"exports":{"./search":"./dist/list.js","./list":"./dist/search.js"}}', expectAll: [{ line: 1, column: 24 }, { line: 1, column: 50 }] },
    { path: "pkg.json", content: '{"exports":{"./search":false}}', expectAll: [{ line: 1, column: 24 }] },
  ],
});
