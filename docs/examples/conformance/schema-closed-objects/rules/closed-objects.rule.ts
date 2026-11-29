import { defineRule } from "@pmdroid/rulecheck";

// Intent: every object schema in a request schema, at any depth, sets
// additionalProperties, so unknown fields are a decision and not an accident.
//
// A descendant segment selects every properties mapping, one level below the
// root or nested under properties.<name>.properties at any depth, so a schema
// of any depth needs one rule. A nested object is reported at its own key.
export default defineRule({
  id: "schemas/closed-objects",
  kind: "structured",
  paths: ["schemas/**/*.json"],
  structure: {
    format: "json",
    path: [{ descendant: "properties" }, { each: "mapping", where: { key: "type", equals: "object" } }],
    assert: { kind: "has-key", key: "additionalProperties" },
  },
  remediation: "Set additionalProperties on the object schema.",
  fixtures: [
    {
      path: "schemas/user.json",
      content: "{ \"properties\": { \"address\": { \"type\": \"object\", \"additionalProperties\": false } } }\n",
      expect: null,
    },
    {
      path: "schemas/user.json",
      content: "{ \"properties\": { \"name\": { \"type\": \"string\" }, \"address\": { \"type\": \"object\" } } }\n",
      expect: { line: 1, column: 49 },
    },
    {
      path: "schemas/user.json",
      content:
        "{ \"properties\": { \"a\": { \"type\": \"object\", \"additionalProperties\": false, \"properties\": { \"b\": { \"type\": \"object\" } } } } }\n",
      expect: { line: 1, column: 91 },
    },
  ],
});
