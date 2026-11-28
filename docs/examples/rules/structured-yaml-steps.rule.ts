import { defineRule } from "@pmdroid/rulecheck";

// A checkout step must not leave the job's token in the local Git config, so
// every step that uses actions/checkout sets with.persist-credentials.
export default defineRule({
  id: "ci/checkout-credentials",
  kind: "structured",
  paths: [".github/workflows/*.yml", ".github/workflows/*.yaml"],
  structure: {
    format: "yaml",
    // Each step of each job, keeping only the steps whose uses names checkout.
    path: [
      { key: "jobs" },
      { each: "mapping" },
      { key: "steps" },
      { each: "sequence", where: { key: "uses", matches: "^actions/checkout@" } },
    ],
    // Walked from each kept step on its own.
    assert: { kind: "has-path", path: [{ key: "with" }, { key: "persist-credentials" }] },
  },
  remediation: "Set with.persist-credentials: false on the checkout step.",
  fixtures: [
    // The finding points at the step. Other steps are out of scope.
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  build:\n    steps:\n      - run: make\n      - uses: actions/checkout@v4\n",
      expect: { line: 5, column: 9 },
    },
    {
      path: ".github/workflows/ci.yml",
      content:
        "jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v4\n        with:\n          persist-credentials: false\n      - run: make\n",
      expect: null,
    },
    // A with block without the key is missing the leaf.
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v4\n        with:\n          fetch-depth: 0\n",
      expect: { line: 4, column: 9 },
    },
    // Every matching step is checked on its own: one passing step doesn't excuse another.
    {
      path: ".github/workflows/ci.yml",
      content:
        "jobs:\n  a:\n    steps:\n      - uses: actions/checkout@v4\n        with: {persist-credentials: false}\n  b:\n    steps:\n      - uses: 'actions/checkout@v4' # pinned\n",
      expectAll: [{ line: 8, column: 9 }],
    },
    // The pattern tests the value only: a comment or another field doesn't make a step match.
    {
      path: ".github/workflows/ci.yml",
      content: "jobs:\n  build:\n    steps:\n      - uses: actions/cache@v4 # actions/checkout@v4\n        name: actions/checkout@v4\n",
      expect: null,
    },
  ],
});
