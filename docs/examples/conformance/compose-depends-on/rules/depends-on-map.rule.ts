import { defineRule } from "@pmdroid/rulecheck";

// The mapping form of depends_on, which names each dependency by its key:
// depends_on: { db: { condition: service_healthy } }.
export default defineRule({
  id: "compose/depends-on-map",
  kind: "consistency",
  paths: ["docker-compose.yml"],
  consistency: {
    form: "subset",
    left: {
      name: "dependencies",
      paths: ["docker-compose.yml"],
      extract: {
        from: "yaml",
        path: [{ key: "services" }, { each: "mapping" }, { key: "depends_on" }, { each: "mapping" }],
        take: "key",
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
      files: [{ path: "docker-compose.yml", content: "services:\n  db: {}\n  api:\n    depends_on:\n      db: {condition: service_healthy}\n" }],
      expectFindings: [],
    },
    {
      files: [{ path: "docker-compose.yml", content: "services:\n  api:\n    depends_on:\n      db: {condition: service_healthy}\n" }],
      expectFindings: [{ path: "docker-compose.yml", line: 4, column: 7 }],
    },
  ],
});
