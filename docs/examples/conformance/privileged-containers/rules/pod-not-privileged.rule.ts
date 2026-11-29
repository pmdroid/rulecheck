import { defineRule } from "@pmdroid/rulecheck";

// Intent, with deployment-not-privileged.rule.ts: no container in a Kubernetes
// manifest runs privileged.
//
// Partial: containers sit at a different depth in each workload kind, and a
// structure path has a fixed depth. These two rules cover a Pod and a
// Deployment; a CronJob (spec.jobTemplate.spec.template.spec.containers) and
// any kind without its own rule pass unchecked. This rule covers a Pod.
export default defineRule({
  id: "k8s/pod-not-privileged",
  kind: "structured",
  paths: ["deploy/**/*.yaml"],
  structure: {
    format: "yaml",
    path: [{ key: "spec" }, { key: "containers" }, { each: "sequence" }, { key: "securityContext" }, { key: "privileged" }],
    assert: { kind: "not-equals", value: "true" },
  },
  remediation: "Drop securityContext.privileged, or grant the one capability the container needs.",
  fixtures: [
    {
      path: "deploy/pod.yaml",
      content: "kind: Pod\nspec:\n  containers:\n    - name: app\n      securityContext:\n        privileged: true\n",
      expect: { line: 6, column: 21 },
    },
    {
      path: "deploy/pod.yaml",
      content: "kind: Pod\nspec:\n  containers:\n    - name: app\n      securityContext:\n        privileged: false\n",
      expect: null,
    },
  ],
});
