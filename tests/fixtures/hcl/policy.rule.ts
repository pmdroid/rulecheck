import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/no-allow-all",
  kind: "structured",
  paths: ["**/*.tf"],
  structure: {
    format: "hcl",
    path: [
      { key: "policy" },
      { key: "Statement" },
      { each: "sequence", where: { key: "Effect", equals: "Allow" } },
      { key: "Action" },
    ],
    assert: { kind: "not-equals", value: "*" },
  },
  remediation: "Name the actions this statement needs.",
  fixtures: [
    {
      path: "main.tf",
      content: 'policy = jsonencode({ Statement = [\n  { Effect = "Allow", Action = "*", Resource = var.target }\n] })\n',
      expect: { line: 2, column: 32 },
    },
    {
      path: "main.tf",
      content: 'policy = jsonencode({ Statement = [\n  { Effect = "Deny", Action = "*" },\n  { Effect = "Allow", Action = "s3:${var.action}" }\n] })\n',
      expect: null,
    },
  ],
});
