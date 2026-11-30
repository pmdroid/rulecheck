import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/module-version",
  kind: "structured",
  paths: ["**/*.tf"],
  structure: {
    format: "hcl",
    path: [{ key: "module" }, { each: "mapping" }, { each: "sequence" }],
    assert: { kind: "has-key", key: "version" },
  },
  remediation: "Declare a version on this module.",
  fixtures: [
    { path: "main.tf", content: 'module "app" { version = "1" }\n', expectAll: [] },
    { path: "main.tf", content: 'module "app" { source = "./app" }\n', expectAll: [{ line: 1, column: 1 }] },
  ],
});
