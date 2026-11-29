import { defineRule } from "@pmdroid/rulecheck";

// Intent: no container in a Kubernetes manifest runs privileged.
//
// Containers sit at a different depth in each workload kind: spec.containers
// in a Pod, spec.template.spec.containers in a Deployment and
// spec.jobTemplate.spec.template.spec.containers in a CronJob. A descendant
// segment finds securityContext at any depth, so one rule covers every kind,
// containers and initContainers alike. A quoted "privileged: true" inside an
// annotation is a string value, not a key, and never matches.
export default defineRule({
  id: "k8s/no-privileged-containers",
  kind: "structured",
  paths: ["deploy/**/*.yaml"],
  structure: {
    format: "yaml",
    path: [{ descendant: "securityContext" }, { key: "privileged" }],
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
      path: "deploy/app.yaml",
      content:
        "kind: Deployment\nspec:\n  template:\n    spec:\n      containers:\n        - name: app\n          securityContext: {privileged: true}\n",
      expect: { line: 7, column: 41 },
    },
    {
      path: "deploy/pod.yaml",
      content: "kind: Pod\nspec:\n  containers:\n    - name: app\n      securityContext:\n        privileged: false\n",
      expect: null,
    },
  ],
});
