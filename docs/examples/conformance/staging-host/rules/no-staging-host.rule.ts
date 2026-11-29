import { defineRule } from "@pmdroid/rulecheck";

// Intent: source code reads the API host from configuration. Only the
// environment definitions may name the staging host.
export default defineRule({
  id: "source/no-staging-host",
  kind: "text",
  paths: ["src/**/*.ts"],
  exclude: ["src/config/environments/**"],
  pattern: { kind: "literal", value: "staging.internal.example" },
  remediation: "Read the host from the environment configuration in src/config/environments.",
  fixtures: [
    { path: "src/api.ts", content: "export const base = \"https://staging.internal.example/v1\";\n", expect: { line: 1, column: 30 } },
    { path: "src/config/environments/staging.ts", content: "export const host = \"staging.internal.example\";\n", expect: null },
    { path: "src/api.ts", content: "export const base = `https://${env.apiHost}/v1`;\n", expect: null },
  ],
});
