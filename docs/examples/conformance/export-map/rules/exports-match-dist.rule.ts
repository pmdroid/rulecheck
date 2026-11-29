import { defineRule } from "@pmdroid/rulecheck";

// Intent: key-derived values. In every package's exports map, the entry for
// "./<name>" points at "./dist/<name>.js": the expected value comes from the
// key.
//
// Partial: Rulecheck has no expected value built from a capture. This rule
// compares the set of entry names with the set of dist file names, so an
// entry whose target is missing or misnamed is reported, but two entries that
// swap their targets pass. The regexes read the manifest as text: a
// `from: "json"` extract would take the whole key "./button" and the whole
// value "./dist/button.js", which never compare equal without a capture.
export default defineRule({
  id: "packages/exports-match-dist",
  kind: "consistency",
  paths: ["packages/*/package.json"],
  consistency: {
    form: "same-values",
    left: { name: "entries", paths: ["packages/*/package.json"], extract: "(?m)^\\s*\"\\./([a-z-]+)\"\\s*:" },
    right: { name: "targets", paths: ["packages/*/package.json"], extract: "\"\\./dist/([a-z-]+)\\.js\"" },
  },
  remediation: "Point each \"./<name>\" export at \"./dist/<name>.js\".",
  fixtures: [
    {
      files: [{ path: "packages/ui/package.json", content: "{\n  \"exports\": {\n    \"./button\": \"./dist/button.js\"\n  }\n}\n" }],
      expectFindings: [],
    },
    {
      files: [{ path: "packages/ui/package.json", content: "{\n  \"exports\": {\n    \"./modal\": \"./dist/dialog.js\"\n  }\n}\n" }],
      expectFindings: [
        { path: "packages/ui/package.json", line: 3, column: 8 },
        { path: "packages/ui/package.json", line: 3, column: 24 },
      ],
    },
  ],
});
