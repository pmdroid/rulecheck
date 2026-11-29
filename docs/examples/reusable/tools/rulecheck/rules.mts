// The parameter sets. Each one becomes one generated .rule.ts file.
import { bannedImport } from "./banned-import.mts";

export const rules = [
  bannedImport({
    id: "web/no-legacy-http",
    paths: ["packages/web/src/**/*.ts", "packages/web/src/**/*.tsx"],
    module: "legacy-http",
    replacement: "@acme/http",
    sample: "packages/web/src/api.ts",
    outside: "packages/legacy-http/src/index.ts",
  }),
  bannedImport({
    id: "api/no-old-logger",
    paths: ["services/api/**/*.ts"],
    module: "old-logger",
    replacement: "@acme/log",
    sample: "services/api/routes/users.ts",
    outside: "scripts/migrate.ts",
  }),
];
