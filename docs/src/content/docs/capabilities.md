---
title: Choose a check
description: Pick paths, text, syntax, structured data or consistency for a rule, and see which intents Rulecheck covers exactly, partly or not at all.
---

Start from what the rule should guarantee, not from a regex. This page helps you pick the check that states that guarantee most directly. Its capability matrix records, for a set of synthetic intents, whether Rulecheck covers each one exactly, partly or not at all.

The matrix is a sample of common intents. It does not measure how much of any real repository's policy Rulecheck can express. An intent that isn't listed has not been judged.

## Pick the check

Answer these in order and stop at the first yes.

1. **Is the rule about a file existing, not what it contains?** Use a [forbidden-path rule](../cookbook/#forbidden-path) to ban a path. To require one file per directory or per entry, compare paths with a [consistency rule](../authoring/#consistency-rules) that uses `from: "path"`.
2. **Is it about a key or value in YAML or JSON?** Use a [structured rule](../authoring/#structured-yaml-rules). It reads the parsed document, so comments, quoting, key order and flow style don't change the result, and a `present` assertion can report a missing key, which a text rule can't do.
3. **Is it about where code text sits: in a comment, a string or a function body?** Use a [syntax rule](../authoring/#syntax-rules) to select nodes, or a text rule with [`ignoreInside`](../authoring/#skip-matches-in-comments-and-strings) to skip matches in strings or comments.
4. **Must two files, or two parts of the tree, agree?** Use a [consistency rule](../authoring/#consistency-rules): `subset` for "every declared X is listed", `same-values` for two lists that must match, `path-exists` for references to files.
5. **Is it an exact spelling or a line shape in any text file?** Use a [text rule](../cookbook/#literal-text) with a literal, or a regex when spacing varies. Add `requires` when the rule only applies to files that also contain something else.
6. **Does the repository already break the rule?** Write the rule as above and adopt it with a [baseline](../baselines/), so existing findings are allowed and new ones fail.

If the answer depends on types, values that flow between functions, rendered templates, Git history or another repository, Rulecheck can't decide it. The [unsupported intents](#capability-matrix) name a better tool.

## What the labels mean

- **exact**: the rules in the corpus decide the intent. A clean case passes, a violation case reports the expected findings at their exact locations, and confounders that look like violations pass. Where it matters, the same cases run with `--commit` and report the same result. An input the rule can't read makes the check exit 2.
- **partial**: the rules catch the violation case, but at least one pinned case shows where Rulecheck's answer differs from the intent, whether a miss, a false finding or an exit 2 on input the intent would judge. The gap and the capability that would close it are written down.
- **unsupported**: Rulecheck can't decide the intent, so the corpus has no rule for it. A rule that only looks like the intent would pass code that breaks it.

Exit codes keep a violation apart from a run that could not judge: 0 is clean, 1 is a violation, and 2 means some file in scope could not be judged. A malformed file is never a pass.

## The corpus

Each intent with rules lives in its own directory under [`docs/examples/conformance/`](https://github.com/pmdroid/rulecheck/tree/main/docs/examples/conformance). `rules/` holds the `.rule.ts` files. Every other directory is a set of repository files, such as `pass/`, `violation/`, `malformed/` or `gap/`. [`matrix.json`](https://github.com/pmdroid/rulecheck/blob/main/docs/examples/conformance/matrix.json) lists each intent with its label and cases. A case names the directories it copies, in order, so `["pass", "violation"]` starts from the clean tree and adds the violation. It also gives the outcome the intent calls for (`intended`), the outcome Rulecheck gives today when that differs (`actual`), and the exact stdout and stderr of `rulecheck check`.

`node --test tests/conformance.test.mjs` runs the whole corpus. For each intent it builds the rules into a fresh Git repository and runs `test --strict-fixtures`. For each case it runs `check`, and compares the exit code, stdout and stderr. It also checks that the table below gives each intent the same label as the matrix. CI runs it against this checkout's evaluator and against the installed CLI.

To add an intent, add a directory and an entry to `matrix.json`, run the test with `RULECHECK_CONFORMANCE_OUT=results.jsonl` to record the actual output, check every line by hand against what the intent predicts, and then copy it into the case. Add a row below.

## Capability matrix

| Intent | Label | Check | What the corpus shows |
| --- | --- | --- | --- |
| `paths/no-env-files` | exact | forbidden path | `.env` files anywhere fail; `.env.example` templates and docs that name `.env` pass. |
| `packages/readme-present` | exact | consistency, path extracts | A package without `packages/<name>/README.md` fails at its `package.json`; a README in a subdirectory doesn't count. |
| `source/no-staging-host` | exact | text literal, `exclude` | The staging host in `src/` fails; the environment definitions and docs may name it. |
| `source/no-ts-ignore` | exact | text regex, `ignoreInside` | A `@ts-ignore` comment fails; the same text in strings, a mention later in a comment and `@ts-expect-error` pass; a file that doesn't parse exits 2. |
| `source/no-todo-in-function-bodies` | partial | text regex, `ignoreInside` | A TODO comment in a function body fails, but so does a module-level TODO the intent allows. See [selector text filter](#selector-text-filter). |
| `ci/permissions-declared` | exact | structured YAML, `present` | A workflow without top-level `permissions` fails at 1:1; job-level blocks and comments don't count; a duplicate key exits 2. |
| `ci/dependabot-covers-actions` | exact | structured YAML, `where` + `present` | `updates` without a `github-actions` entry fails; a comment or a directory named `github-actions` doesn't count. |
| `ci/self-hosted-timeout` | partial | structured YAML, `where` + `has-key` | `runs-on: self-hosted` without `timeout-minutes` fails, but `runs-on: [self-hosted, linux]` passes unchecked. See [where contains](#where-contains). |
| `packages/engines-node` | exact | structured JSON, two rules | A missing `engines.node` fails at `engines`; `null` fails at the value; the root manifest is out of scope; a trailing comma exits 2. |
| `packages/tsconfig-strict` | partial | structured JSON, typed `equals` | `"strict": false` fails, but a `tsconfig.json` with a comment exits 2. See [JSONC parser](#jsonc-parser). |
| `schemas/closed-objects` | partial | structured JSON, `where` + `has-key` | An object property without `additionalProperties` fails one level down; a deeper one passes unchecked. See [named-key descendant](#named-key-descendant). |
| `docs/error-codes-documented` | partial | consistency, text extracts | A thrown code without a `## CODE` section fails at the throw, but a commented-out throw fails too. See [extract skips comments](#extract-skips-comments). |
| `docs/flags-documented` | exact | consistency, YAML key and path extracts | A flag without `docs/flags/<flag>.md` fails at its key; the same name under another key doesn't count; an alias on the path exits 2. |
| `ci/needs-known-jobs` | partial | consistency, YAML extracts | An unknown job in `needs` fails, but a job of another workflow satisfies it, and scalar `needs: job` is skipped. See [document-local subset](#document-local-subset). |
| `compose/depends-on-defined` | exact | consistency, two rules | An undefined service in either `depends_on` form fails at its entry; one exact file scope makes the comparison document-local. |
| `k8s/no-privileged-containers` | partial | structured YAML, one rule per kind | A privileged Deployment container fails, but a privileged CronJob container passes unchecked. See [named-key descendant](#named-key-descendant). |
| `infra/no-public-acl` | partial | text regex | `acl = "public-read"` fails, but so does the same line in a `/* */` comment, and `acl = var.bucket_acl` passes. See [static HCL](#static-hcl). |
| `infra/module-version` | partial | text regex, `requires` | A file whose only module has no `version` fails, but one pinned module excuses an unpinned one in the same file. See [static HCL](#static-hcl). |
| `source/no-new-todo` | exact | text regex, baseline | The recorded TODOs pass; a third in the same file, or one in a new file, fails with every finding of that file and the count. |
| `source/no-replaced-todo` | partial | text regex, baseline | Fixing one recorded TODO and adding another in the same file passes, because a baseline stores counts. See [finding-level baseline](#finding-level-baseline). |
| `imports/ui-not-db-from-clause` | partial | text regex, one rule per depth | Static imports and re-exports of `src/db/` fail at the `from` clause, and comments and other strings pass, but `import("../db/client")` passes and each directory depth needs its own rule. See [relative reference](#relative-reference). |
| `imports/ui-not-db-quoted-path` | partial | text regex | Every form, at any depth, fails, but `../db/rows` from `src/ui/widgets/`, which is `src/ui/db/`, fails too, and so does an unrelated string that quotes the path. See [relative reference](#relative-reference). |
| `imports/ui-not-db-syntax` | partial | syntax selector | Only real import and re-export sources are selected, but every relative import fails, the permitted ones too, and a dynamic import passes. See [selector text filter](#selector-text-filter). |
| `packages/module-type` | exact | structured JSON, `matches` | `"type": "esm"` and `"type": true` fail at the value; a missing `type`, a description that names both values and the root manifest pass. |
| `packages/exports-match-dist` | partial | consistency, text extracts | An exports entry whose target has another name fails at both, but two entries that swap their targets pass. See [derived expected value](#derived-expected-value). |
| `config/one-default-backend` | partial | structured YAML, `where` + `present` | A list with no default fails at its first entry, but a second default passes. See [collection assertions](#collection-assertions). |
| `deploy/enabled-target` | exact | structured YAML, `where` + `present` | No enabled target fails at the first entry, an empty list fails at `[]`, and a comment or a quoted `"false"` doesn't count as enabled. |
| `dataflow/no-untrusted-sql` | unsupported | none | Needs whole-program taint tracking across calls and modules. Use a dataflow analyzer with taint tracking, such as CodeQL or Semgrep's taint mode. |
| `types/no-floating-promises` | unsupported | none | Needs inferred types across files. Use a type-aware linter, such as typescript-eslint's `no-floating-promises`. |
| `history/no-secret-ever-committed` | unsupported | none | Rulecheck judges one tree, never the history behind it. Use a secret scanner that walks Git history, and rotate the credential. |
| `rendered/helm-image-pinned` | unsupported | none | The value exists only after rendering, and Rulecheck never renders templates. Render the chart in CI and check the output. |
| `cross-repo/service-registered` | unsupported | none | Rulecheck reads one checkout and has no network access. Check in the catalogue repository, or in a CI job with both checkouts. |
| `config/unique-service-names` | unsupported | none | Nothing compares selected values with each other. Key the services by name, so a repeat is a duplicate key and exits 2, or use a schema with `uniqueItems`. See [collection assertions](#collection-assertions). |
| `imports/aliases-cycles-dependencies` | unsupported | none | Needs alias and package resolution and a dependency graph. Use a dependency analyzer, such as dependency-cruiser or eslint-plugin-import. |

The three `imports/` rows are separate approaches to one intent, run on the same trees: a `pass` tree with a permitted `../shared` import, `./db/rows` and `../db/rows` imports that resolve inside `src/ui/`, the path in a comment and in an unrelated string, and `src/api/` importing `src/db/` outside the scope; then one violation each for a static import, a re-export, a literal dynamic import and a deeper `../../db/` path. Each case in `matrix.json` has a `note` where the exit code agrees with the intent for the wrong reason.

`packages/module-type` and `packages/exports-match-dist` are kept apart on purpose. Typed membership compares one value with a fixed set, and the current JSON checks decide it. A value derived from its own key needs an expected value built from a capture, which Rulecheck doesn't have.

The corpus covers presence and absence, scoped exceptions, conditional rules, collections and cross-file relations, text and path extraction, malformed input and adopting a rule over existing findings, in YAML, strict JSON, TypeScript, HCL-shaped text and multi-file trees.

## Try structured and syntax checks before a regex

A regex sees characters, so it can't tell a key from a comment, a mapping from a list, or code from a string. Before you write one, check whether an existing check already decides the intent:

- **A YAML or JSON key or value.** `ci/permissions-declared` needs a key to be present. A text rule can only report text that is there, so it can't report a missing block. A structured `present` assertion can, and comments and job-level blocks don't fool it. `packages/engines-node` uses JSON types: `"node": null` fails, which a regex for `"node":` would accept.
- **A condition on a sibling key.** `ci/self-hosted-timeout` keeps jobs by `runs-on` and checks each job's `timeout-minutes`. A regex can't tie the two keys to the same job.
- **Text in code.** `source/no-ts-ignore` keeps the regex short and lets `ignoreInside` skip strings and template strings, which the TypeScript grammar finds and a regex can't. A file that doesn't parse exits 2 instead of being guessed at.
- **One entry per declaration.** `docs/flags-documented` and `compose/depends-on-defined` read YAML keys with a consistency extract instead of a line regex, so a key of another mapping with the same name doesn't count.

Rulecheck's regex dialect has no look-around and no backreferences. The [porting guide](../authoring/#port-a-javascript-regex) shows rewrites. When an intent seems to need a look-ahead, a structured or syntax check usually states it directly. Rulecheck will not add a second regex engine.

## Scope, select, filter, assert

Every rule runs the same four stages, even though the fields have different names in each rule kind:

1. **Scope** picks the files: `paths`, `exclude`, `excludeSets`, then `skipIfContent`.
2. **Select** picks what to look at in each file: a text `pattern`, a syntax `selector.node` with `inside`, a structured `path`, or a consistency `extract`.
3. **Filter** drops some of the selected items: `ignoreInside`, selector `ignore`, and `where`.
4. **Assert or compare** decides what is a finding: every remaining text match or syntax node, a structured `assert`, a consistency `form`, and `requires`.

| Field | Rule kinds | Stage | Unit it acts on | What it reads | Polarity | When it can't decide |
| --- | --- | --- | --- | --- | --- | --- |
| `skipIfContent` | text, syntax | scope | a whole file | the first `firstBytes` bytes, as a literal or regex | drops the file on a match | A file that can't be read is never skipped; the bytes count toward the text budget. |
| `ignoreInside` | text | filter | one pattern match | the pinned grammar of its `language` | drops a match wholly inside a comment or string | A match in a file that doesn't parse, or in a construct the grammar would misread, exits 2. |
| selector `ignore` | syntax | filter | one selected node | the node's source text, as a literal or regex | drops the node on a match | The file must already parse, or the rule exits 2. |
| `where` | structured, YAML extracts | filter | one entry of an `each` segment | a direct child key's scalar, by `equals` or `matches` | keeps the entry on a match | An entry without the key, or with a collection there, is left out, and so are its findings. |
| `requires` | text | assert | a whole file, after matching | the file's whole text, as a literal or regex | keeps the findings only when the text is absent | A file that isn't UTF-8 exits 2 and doesn't count as meeting it. |

The differences matter more than the shared shape:

- **Granularity.** `skipIfContent` and `requires` judge a file. `ignoreInside` judges a match, `ignore` a node, and `where` an entry. A file-level field can't say anything about one match, which is why `infra/module-version` stays partial.
- **Polarity.** `where` keeps what matches. `ignore`, `ignoreInside` and `skipIfContent` drop what matches. `requires` drops every finding of the file when it matches.
- **Context.** `ignoreInside` reads a grammar that the rule didn't ask to select by; `ignore` and `where` read the selected item's own text or a child of it.
- **Failure.** `ignoreInside` exits 2 when the grammar can't classify a match. `where` never exits 2 by itself: an entry it can't read is left out. That is a silent narrowing, so pair a `where` path with a `present` rule when the kept set must not be empty, as `deploy/enabled-target` does.

A shared vocabulary fits only where the behavior is the same. Two places qualify:

- **Text tests.** `pattern`, `requires`, `skipIfContent` and selector `ignore` already share `{ kind: "literal" | "regex", value }` and one regex dialect with the same limits. A new filter that tests text should take the same shape.
- **Keep and drop by the selected item's own text.** Selector `ignore` drops a node by its text. The proposed [selector text filter](#selector-text-filter) would keep a node by its text. They are the same test with opposite polarity on the same unit, so they should share a shape and differ only in the field name.

`where` and `ignoreInside` are not equivalent to either. `where` reads a child key, not the item's own text, and `ignoreInside` reads grammar context, not text. Giving them a common name would hide those differences. No field is renamed by this page.

## Proposed capabilities

These proposals come from the partial intents above. None of them is implemented. Each one is either a **new parser**, which reads a new file format into the existing structured model, or a **new rule operation**, which works on formats Rulecheck already parses. A narrow filter is a small operation that reuses the existing regex dialect. Every proposal keeps evaluation static and bounded: nothing runs, renders or fetches, and input that can't be judged exits 2.

### Selector text filter

**Kind:** narrower filter on syntax selectors (rule operation). **Intent:** `source/no-todo-in-function-bodies`.

A selector already has `ignore`, which drops nodes whose text matches. The opposite, keeping only the nodes whose text matches a literal or a regex, would decide the intent with one syntax rule: comments inside function bodies whose text contains `TODO`. Other uses: `eslint-disable` comments inside a class body, `unsafe` blocks in Rust whose preceding comment lacks `SAFETY:`, or Python string literals in a function that name a banned host.

Expected behavior: the filter applies after `inside`, uses the same dialect and limits as `ignore`, and a node is reported at its own location. Without the filter, nothing changes.

### Where contains

**Kind:** rule operation on the structured model. **Intent:** `ci/self-hosted-timeout`.

`where` compares one scalar key, so an entry whose key holds a sequence is left out. A `where` that keeps an entry when its key holds a scalar equal to the value, or a sequence with a scalar item equal to it, would cover `runs-on: [self-hosted, linux]`. Other uses: Kubernetes containers whose `args` list contains `--privileged`, Compose services whose `profiles` contain `debug`, and JSON package entries whose `keywords` contain a marker.

Expected behavior: a sequence of mappings never matches, a scalar behaves as today, and JSON keeps types as `equals` does.

### Extract skips comments

**Kind:** rule operation on consistency extracts. **Intent:** `docs/error-codes-documented`.

A text extract reads every byte of the file, so a value in a comment counts. Letting an extract take `ignoreInside`, with the grammars text rules use, would skip comments or strings before extracting. Other uses: environment variables a script reads that must be documented, feature names a source file registers that must have a page, and SQL migration names a test lists.

Expected behavior: the same grammars and contexts as `ignoreInside`. A file the grammar can't parse, or a Bash construct the grammar reads differently, exits 2 when the extract matches in it.

### Document-local subset

**Kind:** rule operation on consistency (set comparison within one document). **Intents:** `ci/needs-known-jobs`, with `compose/depends-on-defined` as the single-file case that works today.

A consistency rule collects each scope's values from all of its files and compares the two sets once. When the declaration and the reference must sit in the same document, values from other files are noise. A `subset` that compares two extracts per document would decide the intent. Other uses: GitHub Actions `needs` against job keys, Compose `depends_on` against `services` keys across several Compose files, a JSON schema's `required` list against its `properties` keys, and OpenAPI tag references against the declared `tags`.

Expected behavior:

- Both sides use structure paths in the same format, and each document of a `---`-separated file is its own comparison.
- An unmatched value is reported at its own location, and extra values on the right pass.
- A document where the left side selects nothing has nothing to check and passes. A document where the right side selects nothing reports every left value.
- A value repeated on the left is reported once, at its first occurrence in the document, as `subset` reports it now.
- A selected mapping or sequence where a scalar is taken can't be judged and exits 2, as for extracts today. Values are compared as text in YAML and by type in JSON.
- The same scan limits apply. Exact-commit runs give the same result.
- No expressions, joins across documents, captures in expected values, sorting or aggregation.

### Named-key descendant

**Kind:** rule operation on the structured model (YAML and JSON). **Intents:** `k8s/no-privileged-containers`, `schemas/closed-objects`.

A structure path has a fixed depth. When the same key can appear at any depth, such as `containers` in each Kubernetes workload kind, or `properties` in a nested JSON schema, each depth needs its own rule and an unknown shape passes. A segment such as `{ descendant: "containers" }` that selects every value under a key of that name at any depth below the current node would decide both intents with one rule each. Other uses: `privileged` anywhere in a Helm values file, `$ref` values anywhere in an OpenAPI document, and `uses` in nested composite action steps.

Expected behavior: the segment names one exact key, with no wildcards or recursive patterns, and no JSONPath. It walks the parsed tree in source order and yields each match once, including a match nested inside another match. Findings stay distinct and ordered by location. Aliases and merge keys can't be judged, as today, and the walk counts against the existing parse and traversal bounds. A walk that reaches a bound exits 2 instead of passing on what it saw. Fixed paths keep their current meaning.

### Static HCL

**Kind:** new parser for the structured model. **Intents:** `infra/no-public-acl`, `infra/module-version`.

A text rule can't tell an attribute from a comment, and `requires` can't tie a `version` line to its own `module` block. A static HCL adapter that reads `.tf` files into the shared model would let structured rules select blocks by type and labels and check their attributes: `has-key version` on each `module` block, or `not-equals "public-read"` on an `acl` attribute. Other uses: variables without a `description`, providers without a version constraint, and resources missing required tags.

Expected behavior:

- Blocks map to mappings keyed by block type, then by labels. Repeated blocks with the same type and labels need a defined, documented mapping, and duplicate attribute names can't be judged.
- Literal strings, numbers, booleans, null, lists and objects map to scalars and collections. An attribute whose value is an expression, a variable or local reference, a function call or an interpolated template is reported as unsupported and exits 2. It is never evaluated, and it is never compared as if it were a scalar. `acl = var.bucket_acl` exits 2 under such a rule, where the text rule passes it today.
- Comments are never part of a value. Malformed files and files over the parse limits exit 2 with their position, in the working tree and with `--commit` alike.
- Terraform never runs, and no module, provider or variable file is fetched or read.

The [PAS-2764 design](https://github.com/pmdroid/rulecheck/tree/main/docs/examples/hcl) checks these expectations against synthetic `.tf` files with a throwaway `hcl-edit` spike. Blocks map to `type`, one mapping per label, then a sequence of bodies, so a repeated block is another item. Expressions become an opaque node that exits 2 the way a YAML alias does. Both `infra/` intents would become exact. The design recommends a build scope but no change to the priority below.

### JSONC parser

**Kind:** new parser. **Intent:** `packages/tsconfig-strict`.

`format: "json"` is strict RFC 8259, so a `tsconfig.json`, `.vscode/settings.json` or `devcontainer.json` with comments or trailing commas exits 2. That is the right result for strict JSON, but it means those files can't be checked at all. A separate `format: "jsonc"` that also accepts `//` and `/* */` comments and trailing commas, and keeps the strict mode's typing, duplicate-key and location rules, would close the gap. It should be added only when real demand shows up, not bundled with another format.

### Relative reference

**Kind:** rule operation, deferred to the [PAS-2766](https://linear.app/kyku/issue/PAS-2766/design-reusable-rulecheck-operations-for-selection-collections-and) design. **Intents:** `imports/ui-not-db-from-clause`, `imports/ui-not-db-quoted-path`, with `imports/ui-not-db-syntax`.

The three approaches each get one part right. The syntax selector finds real import and re-export sources. The quoted-path regex finds every form at any depth, including a literal `import("...")`. The per-depth regex resolves `../` against the file's directory. None of them does all three, so each one misses or overmatches. Deciding the intent needs one operation that selects real references, resolves each one lexically against its file, as `path-exists` already does, and applies a path condition such as "not under `src/db/`".

Expected behavior: only literal strings in import, re-export and `import()` call positions are references. A template string or a computed specifier can't be resolved, so it exits 2 when it is in scope. Resolution is lexical, with the same escaping rules as `path-exists`, and never reads `tsconfig.json`, `package.json` or the file system. Aliases, packages, cycles and type-only distinctions stay with a [dependency analyzer](#capability-matrix). This page builds no such operator.

### Derived expected value

**Kind:** rule operation, parked. **Intent:** `packages/exports-match-dist`.

An expected value built from a capture of the same entry, such as `./dist/<name>.js` from the key `./<name>`, would decide the intent. The current workaround captures the names with text regexes and compares the two sets, so it misses a swap. A `from: "json"` extract doesn't help here: it takes the whole key `./button` and the whole value `./dist/button.js`, and those never compare equal. PAS-2766 parks capture substitution until the matrix shows a separate recurring need. One intent isn't that, so this stays a gap.

### Collection assertions

**Kind:** rule operation on the structured model. **Intents:** `config/one-default-backend`, `config/unique-service-names`, with `deploy/enabled-target` as the case that works today.

`present` with `where` already proves filtered presence: at least one entry is kept. Two other collection intents need an assertion over the kept entries as a group:

- **Exact cardinality**, such as exactly one default backend. Filtering comes first, then counting. An empty selection, including a missing or empty list, is reported where `present` reports it today: at the deepest node the path reached. Too many is reported at each kept entry after the allowed count, so the second default is the finding.
- **Uniqueness by a selected value**, such as distinct service names. The collection is one sequence or mapping in one document. The value is a scalar selected relative to each entry. Each repeat after the first is reported at its own value. A value repeated in another file, another document or under another key is out of scope and passes. An entry where the value is missing or isn't a scalar can't be compared and exits 2.

These are assertions about one collection. Each failing entry is one finding, so they don't change how `--all-matches` or baselines count. The count they compare is never a finding count. YAML compares text after unquoting, and JSON compares by type, as `equals` does.

### Finding-level baseline

**Kind:** rule operation on baselines. **Intent:** `source/no-replaced-todo`.

A baseline stores counts per rule and path, so fixing one finding and adding another in the same file keeps the count and passes. A baseline that records each finding's identity, such as its matched text and enclosing context, would catch the replacement. It is worth adding only when a real adoption needs it, and it must still fail closed on renames, changed rules and partial scans.

## Priority after the matrix

Every proposal above stays behind its own evidence gate. The matrix only says which gap shows up in more than one independent example.

- **Static HCL** ([PAS-2764](https://linear.app/kyku/issue/PAS-2764/design-a-bounded-static-hcl-adapter-for-the-shared-matcher)) has two intents, `infra/no-public-acl` and `infra/module-version`. Both come from one ecosystem, Terraform. No other infrastructure format in the corpus needs HCL.
- **Named-key descendant** ([PAS-2763](https://linear.app/kyku/issue/PAS-2763/evaluate-and-add-bounded-named-key-traversal-for-structured-rules)) has two independent intents: Kubernetes manifests in YAML and nested JSON schemas.
- **Document-local subset** ([PAS-2762](https://linear.app/kyku/issue/PAS-2762/support-bounded-set-comparisons-within-a-structured-document)) has one partial intent, GitHub Actions `needs`. Compose `depends_on` shows the same shape working only because its scope is one file.

The infrastructure examples don't show more demand for HCL than for the other two, so the HCL design spike isn't moved ahead of them. Named-key descendant and document-local subset keep their existing gates. This matrix is synthetic, so it can show a pattern but can't stand in for pilot evidence.

## Cookbook inventory

This continues the [PAS-2765](https://linear.app/kyku/issue/PAS-2765/rethink-and-prune-one-off-rules-and-cookbook-examples) review without reopening it. Each documented example in `docs/examples/rules` is listed with the intent it proves and the tests that run it. Every example also runs its fixtures in `tests/result.rs` (`shipped_rules_and_recipes_match_the_policy_schema`) and scans a real checkout in `tests/cookbook.test.mjs`. **Consolidate** names a merge that keeps every negative, boundary and exact-location case of both examples. No example is removed or merged on this page.

| Example | Intent it proves | Also run by | Recommendation |
| --- | --- | --- | --- |
| `literal` | ban an exact spelling | `tools/test-sdk.sh` | keep: the first recipe and the SDK smoke test |
| `regex` | ban a line shape that varies in spacing | | keep: the regex counterpart of `literal` |
| `message` | name the matched text in each finding | `tests/message.rs` | keep: the only message template |
| `regex-backreference`, `regex-lookahead`, `regex-lookbehind` | port a JavaScript regex feature | `tests/regex_dialect.rs` (docs blocks) | keep: one rewrite each. The look-behind finding is at `2:10`, one column before `parseInt` at column 11, because the rewrite consumes the character before the name; the runner asserts it and the docs say so. |
| `path` | ban one path glob | | consolidate into `path-globs`, which also bans a single glob and adds exact paths and glob syntax |
| `path-globs` | ban exact paths and glob forms | `tests/result.rs` (recipe scan) | keep |
| `path-anchors` | exit 2 when the guarded area moves | | keep |
| `scope` | an out-of-scope negative control | | consolidate into `multi-scope`, which has the same negative control, or keep as the simplest first scope example |
| `multi-scope` | several scopes, exact Unicode columns | `tests/result.rs` (recipe scan) | keep |
| `exclude` | drop files from a broad scope | | keep |
| `exclusion-sets` | shared sets and a generated-file header | | keep |
| `rule-sources` | the v1 rule-source scan contract | | keep |
| `all-matches` | count every text match | | keep |
| `requires` | a conditional text rule | | keep |
| `ignore-inside`, `ignore-inside-bash` | skip comments and strings; Bash refusals | | keep: different grammars and failure modes |
| `syntax` | TypeScript and TSX comments in bodies | `tests/syntax.rs` | keep |
| `syntax-rust`, `syntax-go`, `syntax-python` | the same intent per language | `tests/syntax.rs` | keep: each pins a grammar quirk |
| `syntax-reuse` | reuse a selector for another node | `tests/syntax.rs` | consolidate with `syntax-counted`, which selects the same `non_null_expression` and adds `matches: "all"`, keeping the reuse point and both precise locations |
| `syntax-counted` | count syntax findings | | see `syntax-reuse` |
| `structured-yaml`, `structured-yaml-value`, `structured-yaml-steps` | `has-key` per entry, `not-equals`, `where` + `has-path` | `tests/structured.rs` | keep: three operations |
| `structured-yaml-placeholder` | `not-matches` on a value | `tests/structured_not_matches.rs` | keep |
| `structured-json`, `structured-json-present` | a typed JSON value that must be present | `tests/structured_json.rs` | keep both files, consolidate their two cookbook sections into one, since the intent takes both rules |
| `consistency-same-values`, `consistency-subset`, `consistency-path-exists` | the three consistency forms | | keep |
| `tags` | tag coverage | `tests/tags.rs` | keep |

The function-comment and legacy-setting examples overlap in subject but not in capability. Each function-comment example pins a different grammar, and `literal`, `regex` and `message` each teach a different pattern feature, so they stay. The active `.rulecheck/rules/no-legacy-mode` rule is policy, not an example, and stays.
