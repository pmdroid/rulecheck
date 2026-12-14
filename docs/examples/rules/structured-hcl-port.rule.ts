import { defineRule } from "@pmdroid/rulecheck";

// Only public listeners must use 443. Other listeners can use a different port.
export default defineRule({
  id: "infra/public-port",
  kind: "structured",
  paths: ["infra/**/*.tfvars", "infra/**/*.hcl"],
  structure: {
    format: "hcl",
    path: [
      { key: "listeners" },
      { each: "sequence", where: { key: "public", equals: true } },
      { key: "port" },
    ],
    assert: { kind: "equals", value: 443 },
  },
  remediation: "Set the public listener port to 443.",
  fixtures: [
    {
      path: "infra/prod.tfvars",
      content: 'listeners = [{ public = true, port = 80 }]\n',
      expect: { line: 1, column: 38 },
    },
    {
      path: "infra/service.hcl",
      content: 'listeners = [{ public = true, port = 400 + 43 }, { public = false, port = 80 }]\n',
      expect: null,
    },
  ],
});
