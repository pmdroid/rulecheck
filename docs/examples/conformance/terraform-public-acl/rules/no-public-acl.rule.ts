import { defineRule } from "@pmdroid/rulecheck";

// Intent: no Terraform configuration grants a public canned ACL.
//
// Partial: Rulecheck has no HCL parser, so this is a line-anchored text check.
// It skips # and // line comments, but it also matches inside a /* */ block
// comment or a heredoc, and it cannot see an ACL that comes from a variable or
// a local value: `acl = var.bucket_acl` passes whatever the variable holds.
export default defineRule({
  id: "infra/no-public-acl",
  kind: "text",
  paths: ["infra/**/*.tf"],
  pattern: { kind: "regex", value: "(?m)^[ \\t]*acl[ \\t]*=[ \\t]*\"public-read(?:-write)?\"" },
  remediation: "Use acl = \"private\" and grant access with a bucket policy.",
  fixtures: [
    { path: "infra/main.tf", content: "resource \"x\" \"y\" {\n  acl = \"public-read\"\n}\n", expect: { line: 2, column: 1 } },
    { path: "infra/main.tf", content: "resource \"x\" \"y\" {\n  acl = \"private\"\n}\n", expect: null },
    { path: "infra/main.tf", content: "  # acl = \"public-read\"\n  // acl = \"public-read\"\n", expect: null },
  ],
});
