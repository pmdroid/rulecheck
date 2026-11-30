import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/literal-acl",
  kind: "structured",
  paths: ["**/*.tf"],
  structure: {
    format: "hcl",
    path: [{ key: "resource" }, { key: "storage_bucket" }, { each: "mapping" }, { each: "sequence" }, { key: "acl" }],
    assert: { kind: "not-equals", value: "public" },
  },
  remediation: "Use a private ACL.",
  fixtures: [
    { path: "main.tf", content: 'resource "storage_bucket" "s" { acl = "private" }\n', expectAll: [] },
    { path: "main.tf", content: 'resource "storage_bucket" "s" { acl = "public" }\n', expectAll: [{ line: 1, column: 39 }] },
  ],
});
