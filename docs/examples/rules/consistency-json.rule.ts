import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "services/registered",
  kind: "consistency",
  // The selected inventory: every service definition and the JSON registry.
  paths: ["services/*/service.yml", "config/services.json"],
  consistency: {
    form: "subset",
    // Each service is named by its directory: services/<name>/service.yml. The file is not read.
    left: {
      name: "defined",
      paths: ["services/*/service.yml"],
      extract: { from: "path", pattern: "^services/([^/]+)/service\\.yml$" },
    },
    // Each registered service is a key of the services object in config/services.json.
    right: {
      name: "registry",
      paths: ["config/services.json"],
      extract: { from: "json", path: [{ key: "services" }, { each: "mapping" }], take: "key" },
    },
  },
  remediation: "Register the service under services in config/services.json.",
  fixtures: [
    // Every defined service is registered. The extra legacy-cron key is allowed, and
    // "search" decodes to the key "search".
    {
      files: [
        { path: "services/search/service.yml" },
        { path: "services/billing/service.yml" },
        {
          path: "config/services.json",
          content: '{\n  "services": {\n    "billing": { "port": 8080 },\n    "sea\\u0072ch": {},\n    "legacy-cron": {}\n  }\n}\n',
        },
      ],
      expectFindings: [],
    },
    // A service the registry does not list is reported at its definition file. A key nested
    // under another object does not count.
    {
      files: [
        { path: "services/search/service.yml" },
        { path: "services/export/service.yml" },
        { path: "config/services.json", content: '{ "services": { "search": {} }, "retired": { "export": {} } }\n' },
      ],
      expectFindings: [{ path: "services/export/service.yml", line: 1, column: 1 }],
    },
  ],
});
