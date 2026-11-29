import { defineRule } from "@pmdroid/rulecheck";

// Intent: every error code the source throws has a section in docs/errors.md.
// Documented codes that are no longer thrown are allowed.
//
// Partial: a text extract reads comments too, so a commented-out throw is
// treated as a thrown code and reported when it is undocumented.
export default defineRule({
  id: "docs/error-codes-documented",
  kind: "consistency",
  paths: ["src/**/*.ts", "docs/errors.md"],
  exclude: ["src/**/*.test.ts"],
  consistency: {
    form: "subset",
    left: { name: "thrown", paths: ["src/**/*.ts"], extract: "new AppError\\(\"([A-Z][A-Z0-9_]*)\"" },
    right: { name: "documented", paths: ["docs/errors.md"], extract: "(?m)^## ([A-Z][A-Z0-9_]*)$" },
  },
  remediation: "Add a ## <CODE> section to docs/errors.md for every error code the source throws.",
  fixtures: [
    {
      files: [
        { path: "src/a.ts", content: "throw new AppError(\"E_AUTH\");\n" },
        { path: "docs/errors.md", content: "## E_AUTH\n\n## E_RETIRED\n" },
      ],
      expectFindings: [],
    },
    {
      files: [
        { path: "src/a.ts", content: "throw new AppError(\"E_AUTH\");\nthrow new AppError(\"E_QUOTA\");\n" },
        { path: "docs/errors.md", content: "## E_AUTH\n" },
      ],
      expectFindings: [{ path: "src/a.ts", line: 2, column: 21 }],
    },
  ],
});
