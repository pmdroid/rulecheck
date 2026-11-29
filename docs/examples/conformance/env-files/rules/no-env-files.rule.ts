import { defineRule } from "@pmdroid/rulecheck";

// Intent: no environment file is committed anywhere, except the documented
// .env.example templates.
export default defineRule({
  id: "paths/no-env-files",
  kind: "forbidden-path",
  paths: [".env", ".env.*", "**/.env", "**/.env.*"],
  exclude: [".env.example", "**/.env.example"],
  remediation: "Remove the environment file from Git; commit a .env.example template instead.",
  fixtures: [
    { path: ".env", expect: { line: 1, column: 1 } },
    { path: "services/api/.env.local", expect: { line: 1, column: 1 } },
    { path: "services/api/.env.example", expect: null },
    { path: "docs/env.md", expect: null },
  ],
});
