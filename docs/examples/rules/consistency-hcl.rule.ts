import { defineRule } from "@pmdroid/rulecheck";

// Scope both sides to the same Terraform module.
export default defineRule({
  id: "infra/declared-inputs",
  kind: "consistency",
  paths: ["infra/*.tf", "infra/*.tfvars"],
  consistency: {
    form: "subset",
    left: {
      name: "supplied",
      paths: ["infra/*.tfvars"],
      extract: { from: "hcl", path: [{ each: "mapping" }], take: "key" },
    },
    right: {
      name: "declared",
      paths: ["infra/*.tf"],
      extract: { from: "hcl", path: [{ key: "variable" }, { each: "mapping" }], take: "key" },
    },
  },
  remediation: "Correct the input name or declare the variable.",
  fixtures: [
    {
      files: [
        { path: "infra/variables.tf", content: 'variable "region" { type = string }\n' },
        { path: "infra/prod.tfvars", content: 'region = "eu-west-1"\n' },
      ],
      expectFindings: [],
    },
    {
      files: [
        { path: "infra/variables.tf", content: 'variable "region" { type = string }\n' },
        { path: "infra/prod.tfvars", content: 'regoin = "eu-west-1"\n' },
      ],
      expectFindings: [{ path: "infra/prod.tfvars", line: 1, column: 1 }],
    },
  ],
});
