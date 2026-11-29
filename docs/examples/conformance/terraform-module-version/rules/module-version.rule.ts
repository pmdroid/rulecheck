import { defineRule } from "@pmdroid/rulecheck";

// Intent: every module block pins a version, so a plan never pulls a new
// release by surprise.
//
// Partial: `requires` is file-wide. A file with one pinned module and one
// unpinned module passes, because the file contains a version line somewhere.
export default defineRule({
  id: "infra/module-version",
  kind: "text",
  paths: ["infra/**/*.tf"],
  pattern: { kind: "regex", value: "(?m)^module[ \\t]+\"" },
  requires: { kind: "regex", value: "(?m)^[ \\t]+version[ \\t]*=" },
  remediation: "Pin version in every module block.",
  fixtures: [
    { path: "infra/net.tf", content: "module \"vpc\" {\n  source = \"acme/vpc\"\n}\n", expect: { line: 1, column: 1 } },
    { path: "infra/net.tf", content: "module \"vpc\" {\n  source  = \"acme/vpc\"\n  version = \"1.2.0\"\n}\n", expect: null },
  ],
});
