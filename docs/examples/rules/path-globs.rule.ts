import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/no-machine-specific-files",
  kind: "forbidden-path",
  paths: ["config/*.override.toml", "docker-compose.override.yml", "config/**/{private,local}-[0-9]?.toml"],
  remediation: "Keep machine-specific files out of Git.",
  fixtures: [
    // * matches within one path segment.
    { path: "config/local.override.toml", expect: { line: 1, column: 1 } },
    { path: "config/app.toml", expect: null },
    { path: "config/team/local.override.toml", expect: null },
    // An exact path matches only at the repository root.
    { path: "docker-compose.override.yml", expect: { line: 1, column: 1 } },
    { path: "examples/docker-compose.override.yml", expect: null },
    // ** crosses directories, {a,b} picks one, [0-9] is one digit, ? is one character.
    { path: "config/team/local-1a.toml", expect: { line: 1, column: 1 } },
    { path: "config/private-2b.toml", expect: { line: 1, column: 1 } },
    { path: "config/safe-1a.toml", expect: null },
    { path: "config/team/local-aa.toml", expect: null },
    { path: "config/team/local-1ab.toml", expect: null },
  ],
});
