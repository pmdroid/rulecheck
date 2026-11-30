import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

export default defineConfig({
  output: "static",
  site: process.env.RULECHECK_DOCS_SITE || undefined,
  base: process.env.RULECHECK_DOCS_BASE || "/",
  integrations: [
    starlight({
      title: "Rulecheck",
      favicon: "/rulecheck.svg",
      customCss: ["./src/styles/docs.css"],
      social: [{ icon: "github", label: "GitHub", href: "https://github.com/pmdroid/rulecheck" }],
      sidebar: [
        { label: "Get started", items: [
          { label: "Quickstart", slug: "quickstart" },
          { label: "Install options", slug: "install" },
        ] },
        { label: "Write rules", items: [
          { label: "Authoring", slug: "authoring" },
          { label: "Choose a check", slug: "capabilities" },
          { label: "Cookbook", slug: "cookbook" },
        ] },
        { label: "Run checks", items: [
          { label: "CLI reference", slug: "cli" },
          { label: "Baselines", slug: "baselines" },
          { label: "CI", slug: "ci" },
        ] },
      ],
    }),
  ],
});
