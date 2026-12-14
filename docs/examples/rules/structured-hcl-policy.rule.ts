import { defineRule } from "@pmdroid/rulecheck";

// This repository writes Action as a list. The final each checks every item.
export default defineRule({
  id: "infra/no-wildcard-action",
  kind: "structured",
  paths: ["infra/**/*.tf"],
  structure: {
    format: "hcl",
    path: [
      { key: "resource" }, { key: "aws_iam_role_policy" },
      { each: "mapping" }, { each: "sequence" },
      { key: "policy" }, { key: "Statement" },
      { each: "sequence", where: { key: "Effect", equals: "Allow" } },
      { key: "Action" }, { each: "sequence" },
    ],
    assert: { kind: "not-equals", value: "*" },
  },
  remediation: "List the actions this role needs.",
  fixtures: [
    {
      path: "infra/role.tf",
      content: 'locals { actions = ["*"] }\nresource "aws_iam_role_policy" "logs" {\n  policy = jsonencode({ Statement = [{ Effect = "Allow", Action = local.actions, Resource = var.arn }] })\n}\n',
      expect: { line: 1, column: 21 },
    },
    {
      path: "infra/role.tf",
      content: 'resource "aws_iam_role_policy" "logs" {\n  policy = jsonencode({ Statement = [{ Effect = "Allow", Action = concat(["s3:GetObject"], ["s3:ListBucket"]) }, { Effect = "Deny", Action = ["*"] }] })\n}\n',
      expect: null,
    },
  ],
});
