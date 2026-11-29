import { defineRule } from "@pmdroid/rulecheck";

// Intent: every object schema in a request schema, at any depth, sets
// additionalProperties, so unknown fields are a decision and not an accident.
//
// Partial: a structure path has a fixed depth. This rule checks the object
// properties one level below the root; an object nested deeper, under
// properties.<name>.properties, is not visited. Each extra level needs another
// rule, and the depth of a schema has no fixed bound.
export default defineRule({
  id: "schemas/closed-objects",
  kind: "structured",
  paths: ["schemas/**/*.json"],
  structure: {
    format: "json",
    path: [{ key: "properties" }, { each: "mapping", where: { key: "type", equals: "object" } }],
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
  ],
});
