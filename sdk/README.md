# Rulecheck TypeScript SDK

`@pmdroid/rulecheck` provides authoring types and the `defineRule` helper. **It is not the CLI.** The CLI parses rules as static data and checks the repository with its Rust evaluator.

## Quickstart

1. Install Git and Node.js 20+ with npm on Linux or macOS. Install the CLI with `cargo install --locked rulecheck` or [download a prebuilt archive](https://github.com/pmdroid/rulecheck/releases).
2. In a Git repo, install the SDK and TypeScript:

   ```sh
   npm install -D @pmdroid/rulecheck typescript
   mkdir -p .rulecheck/rules
   ```

3. Save this as `.rulecheck/rules/no-legacy-mode.rule.ts`:

```ts
import { defineRule } from "@pmdroid/rulecheck";

export default defineRule({
  id: "config/no-legacy-mode",
  kind: "text",
  paths: ["config/*.toml"],
  pattern: { kind: "literal", value: "legacy_mode = true" },
  remediation: "Remove legacy_mode or set it to false.",
  fixtures: [
    { path: "config/app.toml", content: "legacy_mode = false\n", expect: null },
    { path: "config/app.toml", content: "legacy_mode = true\n", expect: { line: 1, column: 1 } },
  ],
});
```

4. Check the types, run the fixtures, and check a file:

   ```sh
   mkdir -p config
   printf 'legacy_mode = false\n' > config/app.toml
   git add .rulecheck/rules config/app.toml
   npx tsc --noEmit --strict --module nodenext .rulecheck/rules/no-legacy-mode.rule.ts
   rulecheck test --strict-fixtures
   rulecheck check
   ```

Change the value in the example file to `true` and rerun `rulecheck check` to see the finding. In an existing TypeScript project, you can add `.rulecheck/rules/**/*.rule.ts` to your tsconfig and run `npx tsc --noEmit` instead.

[Full quickstart](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/quickstart.md) · [Authoring guide](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/authoring.md) · [Rule cookbook](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/cookbook.mdx)

## Releases

Increment the version in `sdk/package.json` in a reviewed PR. After merging, create
and publish a GitHub Release from that commit on `main` with a matching tag, such as
`sdk-v0.1.1`. **Stage npm SDK** runs automatically for stable SDK releases, not for
drafts, prereleases, bare tag pushes, or Rust releases. Approve the staged version
in npm with 2FA to make it public.

For the first release only, a maintainer of the npm scope signs in locally and runs
`npm stage publish ./sdk --access public` with npm 11.15 or newer, then reviews
and approves the stage. No CI token is needed. Once the package exists, configure
a [trusted publisher](https://docs.npmjs.com/trusted-publishers/) under the npm package settings:

- Provider: GitHub Actions
- Owner: `pmdroid`
- Repository: `rulecheck`
- Workflow: `npm-sdk.yml`
- Environment: leave blank
- Allowed operation: stage only

Set up the trusted publisher when the next version is ready to stage, since new
connections must be validated within two days. Never add an npm token to GitHub Actions.
