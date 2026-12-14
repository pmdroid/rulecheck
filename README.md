# Rulecheck

Turn repository conventions into deterministic checks. Write rules in TypeScript, prove them with fixtures, and run the same checks locally and in CI.

[Quickstart](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/quickstart.md) · [Rule cookbook](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/cookbook.mdx) · [CLI reference](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/cli.md) · [crates.io](https://crates.io/crates/rulecheck) · [npm SDK](https://www.npmjs.com/package/@pmdroid/rulecheck)

## Quickstart

The native CLI needs Git on Linux or macOS. Install the CLI with Rust/Cargo, or [download a prebuilt archive](https://github.com/pmdroid/rulecheck/releases).

```sh
cargo install --locked rulecheck
rulecheck --version
```

## Try a rule

Run this in a shell to create a throwaway Git checkout:

```sh
demo=$(mktemp -d)
cd "$demo"
git init -q
mkdir -p .rulecheck/rules config
cat > .rulecheck/rules/no-legacy-mode.rule.ts <<'RULE'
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
RULE
printf 'legacy_mode = false\n' > config/app.toml
git add .rulecheck/rules config/app.toml

rulecheck test --strict-fixtures
rulecheck check
printf 'legacy_mode = true\n' > config/app.toml
rulecheck check   # exit 1: config/app.toml:1:1 [config/no-legacy-mode]
```

New candidate files need `git add` before `rulecheck check`, or use `rulecheck check --untracked` locally. The CLI uses Oxc in Rust to read static TypeScript declarations without executing rule files. Checks run offline without Node.js, npm or a compiler cache. It does not write a policy JSON file. The [npm package](https://www.npmjs.com/package/@pmdroid/rulecheck) is optional for CLI use and provides types for authoring rules.

## What to check

- **Text and paths:** forbid a pattern or path, require companion text in the same file, or exclude generated files.
- **Structured config:** check YAML, strict JSON, or static HCL without evaluating Terraform.
- **Syntax and imports:** check source nodes or relative TypeScript import boundaries.
- **Cross-file consistency:** compare extracted values or require referenced files to exist.

Use [Choose a check](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/capabilities.md) for examples and limits, [Baselines](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/baselines.md) to adopt rules on existing code, and [CI](https://github.com/pmdroid/rulecheck/blob/main/docs/src/content/docs/ci.md) to check an exact commit. Exit codes: `0` clean, `1` violations, `2` unable to fully judge. Exit `2` is never a pass, even if verified partial findings are returned.

## Development

Node.js and npm are used for SDK development, the reference builder, and compatibility tests.

```sh
npm ci --ignore-scripts
npm run typecheck
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
cargo build --locked
node --test tests/cookbook.test.mjs
```

## Releasing the Rust CLI

In the [crate settings on crates.io](https://crates.io/crates/rulecheck/settings),
add a GitHub Actions trusted publisher for **`pmdroid/rulecheck`**, workflow
**`crates-publish.yml`**, with no environment. No long-lived token belongs in
GitHub. After the first successful OIDC release, enable **Trusted Publishing Only**
in the crate settings and revoke any bootstrap token you no longer need.

Bump the version in `Cargo.toml` and update `Cargo.lock` in a PR. After it
merges, push a `rust-v<version>` tag at the version commit on `main` and create
a stable draft GitHub Release for that tag. Run **Stage CLI archives** on
`main` with the release tag as input. Publish the draft after the workflow
succeeds and the draft shows both archives, their checksum files, and
`SHA256SUMS`. GitHub locks the tag and assets at publication, and the existing
workflow publishes the crate to crates.io. Publish an `sdk-v` release to stage
the SDK on npm.

## Documentation

Build or preview the [Astro Starlight docs](docs/) with Node.js 24.17 or later:

```sh
npm ci --prefix docs --ignore-scripts
npm run build --prefix docs
npm run preview --prefix docs
```

Set `RULECHECK_DOCS_SITE` to the intended site origin and `RULECHECK_DOCS_BASE` to its path prefix when building for a subpath. The build output is in `docs/dist/`.
