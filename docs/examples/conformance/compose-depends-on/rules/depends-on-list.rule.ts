import { defineRule } from "@pmdroid/rulecheck";

// Intent, with depends-on-map.rule.ts: every service a Compose service depends
// on is defined in the same docker-compose.yml. The scope is one exact file,
// so comparing every value of the scope is the same as comparing within the
// document. This rule reads the list form, depends_on: [db].
export default defineRule({
  id: "compose/depends-on-list",
  kind: "consistency",
  paths: ["docker-compose.yml"],
  consistency: {
    form: "subset",
    left: {
      name: "dependencies",
      paths: ["docker-compose.yml"],
      extract: {
        from: "yaml",
        path: [{ key: "services" }, { each: "mapping" }, { key: "depends_on" }, { each: "sequence" }],
        take: "value",
      },
    },
    right: {
      name: "services",
      paths: ["docker-compose.yml"],
      extract: { from: "yaml", path: [{ key: "services" }, { each: "mapping" }], take: "key" },
    },
  },
  remediation: "Define the service in docker-compose.yml or drop it from depends_on.",
  fixtures: [
    {
      files: [{ path: "docker-compose.yml", content: "services:\n  db: {}\n  api:\n    depends_on: [db]\n" }],
      expectFindings: [],
    },
    {
      files: [{ path: "docker-compose.yml", content: "services:\n  api:\n    depends_on: [db]\n" }],
      expectFindings: [{ path: "docker-compose.yml", line: 3, column: 18 }],
    },
  ],
});
