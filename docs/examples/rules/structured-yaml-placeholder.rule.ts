import { defineRule } from "@pmdroid/rulecheck";

// A deployed service must not ship with the template's placeholder in its
// database URL. Only that value is read: a comment, the service's notes and
// other keys may mention the token.
export default defineRule({
  id: "config/no-placeholder-url",
  kind: "structured",
  paths: ["deploy/*.yml"],
  structure: {
    format: "yaml",
    path: [{ key: "services" }, { each: "mapping" }, { key: "database-url" }],
    assert: { kind: "not-matches", pattern: "\\bCHANGE_ME\\b" },
  },
  remediation: "Set database-url to the service's real connection string.",
  fixtures: [
    // The finding points at the token inside the value.
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: postgres://CHANGE_ME@db/api\n",
      expect: { line: 3, column: 30 },
    },
    // Quotes and a literal block keep the token's own location.
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: \"postgres://CHANGE_ME@db/api\"\n",
      expect: { line: 3, column: 31 },
    },
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: |\n      postgres://db/api\n      ?user=CHANGE_ME\n",
      expect: { line: 5, column: 13 },
    },
    // A folded block or an escape changes the text, so the finding points at
    // the whole value instead of guessing where the token is.
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: >\n      postgres://db/api\n      ?user=CHANGE_ME\n",
      expect: { line: 3, column: 19 },
    },
    // Each service is judged on its own; a mapping where the URL belongs is
    // reported because it can't be read as one value.
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: postgres://app@db/api\n  jobs:\n    database-url: {user: app}\n",
      expect: { line: 5, column: 19 },
    },
    // A comment, another key and the notes aren't the value.
    {
      path: "deploy/prod.yml",
      content:
        "services:\n  api:\n    database-url: postgres://app@db/api # was CHANGE_ME\n    notes: replace CHANGE_ME before launch\n    password: CHANGE_ME\n",
      expect: null,
    },
    // A service without the key selects nothing; pair with a present rule to require it.
    { path: "deploy/prod.yml", content: "services:\n  api:\n    image: api:1\n", expect: null },
    // The pattern is a whole word, so a longer name passes.
    {
      path: "deploy/prod.yml",
      content: "services:\n  api:\n    database-url: postgres://CHANGE_ME_LATER_ok@db/api\n",
      expect: null,
    },
  ],
});
