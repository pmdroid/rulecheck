import { defineRule } from "@pmdroid/rulecheck";

// The same intent for a pod template one level down, as in a Deployment.
export default defineRule({
  id: "k8s/deployment-not-privileged",
  kind: "structured",
  paths: ["deploy/**/*.yaml"],
  structure: {
    format: "yaml",
    path: [
      { key: "spec" },
      { key: "template" },
      { key: "spec" },
      { key: "containers" },
      { each: "sequence" },
      { key: "securityContext" },
      { key: "privileged" },
    ],
    assert: { kind: "not-equals", value: "true" },
  },
  remediation: "Drop securityContext.privileged, or grant the one capability the container needs.",
  fixtures: [
    {
      path: "deploy/app.yaml",
      content:
        "kind: Deployment\nspec:\n  template:\n    spec:\n      containers:\n        - name: app\n          securityContext: {privileged: true}\n",
      expect: { line: 7, column: 41 },
    },
    {
      path: "deploy/app.yaml",
      content: "kind: Deployment\nspec:\n  template:\n    spec:\n      containers:\n        - name: app\n",
      expect: null,
    },
  ],
});
