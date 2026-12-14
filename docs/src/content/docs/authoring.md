---
title: Authoring rules
description: Define, test, and retire a rule safely.
---

1. Copy a tested rule from the Rule cookbook into `.rulecheck/rules/`. Nested directories work. Files must end in `.rule.ts`.
2. Choose a stable lowercase ID such as `config/no-debug-true`, repository-relative `paths` globs, an optional `exclude` list or [`excludeSets`](#reusable-exclusion-sets-and-content-skips) for files to leave out, and a concrete remediation. A forbidden-path rule for a path inside a directory that could move should also list [`anchors`](../cookbook/#forbidden-path-with-an-anchor), so the rule exits 2 instead of passing when the directory disappears. Optionally link the review finding that led to the rule with [`provenance`](#record-where-a-rule-came-from), and give a regex rule a [per-finding `message`](#per-finding-messages).
3. Add at least one fixture that finds the bug and one that passes. `expect` takes the first finding's exact one-based line and column; `null` means no finding. A text fixture can use `expectAll: [{ line, column }, ...]` instead, to assert every match that `check --all-matches` reports, in ascending order ([example](../cookbook/#count-every-match)). Add a fixture outside the scope if the scope matters.
   Fixtures are virtual: `rulecheck test` checks each fixture's `content` as if it lived at its `path`, without reading the working tree or the Git index. The fixture `path` is matched against the rule's `paths`, so a fixture at an out-of-scope path with `expect: null` proves the scope excludes it.
4. Type-check against the SDK, validate the built policy, and run the fixtures. Inspect findings in a representative checkout before making a rule authoritative.

```bash
rulecheck validate
rulecheck test
```

A fixture mismatch exits 1 and prints one line per failing fixture on stdout. The line starts with the fixture path and the location found, or the expected location when nothing was found, and names the fixture by its one-based position:

```text
src/lib/math.ts:2:3: [source/no-console-log] fixture 1 expected a violation at 2:4, found a violation at 2:3. Use the logger instead. Update the rule or fixture.
```

An `expectAll` mismatch starts with the first position where the lists differ and shows both lists, up to 16 positions each:

```text
src/lib/math.ts:4:3: [source/no-console-log] fixture 2 expected 1 violation at 2:3, found 2 violations at 2:3, 4:3. Use the logger instead. Update the rule or fixture.
```

## Pair a positive and a negative fixture

Give every rule at least two fixtures: a positive one that expects a violation, and a negative one that expects none. The positive fixture proves the rule catches the bug. The negative fixture proves it leaves the fixed code alone. Either one alone can pass for the wrong reason. A rule with only negative fixtures passes `rulecheck test` even if its pattern, selector or path globs can never match anything.

```ts
fixtures: [
  // Positive: the bug is reported at its exact place.
  { path: "config/app.toml", content: "name = \"app\"\nlegacy_mode = true\n", expect: { line: 2, column: 1 } },
  // Negative: the fixed setting is clean.
  { path: "config/app.toml", content: "legacy_mode = false\n", expect: null },
],
```

The pair applies to every rule kind. A forbidden-path rule pairs a fixture at a forbidden path, `expect: { line: 1, column: 1 }`, with one at an allowed path, `expect: null`. A syntax rule pairs content with the node, such as a comment, with content that has none. An `expectAll` fixture counts as positive when it lists at least one location; `expectAll: []` is negative.

### Strict fixture coverage

`--strict-fixtures` on `test` or `validate` fails any selected rule that has no positive fixture:

```bash
rulecheck test --strict-fixtures
```

```text
4 fixtures passed
config/app.toml:1:1: [config/no-debug-true] has no positive fixture: its only fixture expects no violation, so the rule would pass even if it never matched. Add a fixture that expects a violation.
```

Each line names the rule's first fixture path. The command exits 1 when a rule has no positive fixture, and prints `every selected rule has a positive fixture` when all have one. `--id-prefix` limits the check to the selected rules. A rule with only positive fixtures passes; add a negative one anyway. A rule with no fixtures is not a coverage gap: the policy loader rejects it in every mode, and the command exits 2.

The flag is opt-in, so existing callers are unaffected. Plain `rulecheck test` and `rulecheck validate`, their output and their exit codes are the same as before, and the policy format does not change. To adopt it, run `rulecheck test --strict-fixtures` locally, add a positive fixture to each rule it reports, then add the flag to your CI step. Shadow CI (`tools/check-ci.mjs`) still runs plain `test`.

Fixture coverage and [baselines](../baselines/) are separate. A baseline allows existing findings in the repository; it never counts fixtures, and `--strict-fixtures` never reads a baseline. A rule with a baseline allowance still needs its own positive fixture.

## Require text in the same file

A text rule with `requires` reports its `pattern` matches only in files where the `requires` text appears nowhere:

```ts
export default defineRule({
  id: "source/interval-needs-clear",
  kind: "text",
  paths: ["src/**/*.ts"],
  pattern: { kind: "regex", value: "\\bsetInterval\\(" },
  requires: { kind: "literal", value: "clearInterval(" },
  remediation: "Keep the interval handle and call clearInterval when the work stops.",
  // ...
});
```

Give such a rule fixtures for all three cases: no trigger (`expect: null`), the trigger with its requirement (`expect: null`), and the trigger without it (`expect` at the first trigger). Findings always point at the trigger. Default checks report the first trigger and `--all-matches` reports every trigger. `rulecheck check` and `rulecheck check --commit` judge the same file contents the same way. The [cookbook recipe](../cookbook/#require-text-in-the-same-file) runs both.

`requires` is a `{ kind: "literal" | "regex", value }` object, like `pattern`. The builder rejects it on syntax and forbidden-path rules at the rule file's line and column. The evaluator rejects a regex requirement that can match empty text, because every file would meet it. The baseline `matcher` digest includes `requires`, so changing the requirement invalidates that rule's recorded counts. Rulecheck releases from before `requires` reject a policy that uses it as an unknown field (exit 2), so update every evaluator that checks the repository, including the trusted base tools in CI, before you use it.

## Skip matches in comments and strings

A text rule with `ignoreInside` skips a `pattern` match that lies wholly inside a parsed comment or string:

```ts
export default defineRule({
  id: "source/no-eval",
  kind: "text",
  paths: ["src/**/*.ts", "src/**/*.tsx"],
  pattern: { kind: "regex", value: "\\beval\\(" },
  ignoreInside: { language: "typescript", contexts: ["comment", "string"] },
  remediation: "Parse the input instead of calling eval.",
  // ...
});
```

The filter applies to each match, not to the file. A skipped match never hides a later one, in the default first-match check, with `--all-matches` and in fixtures. `language` is `"typescript"`, `"bash"`, `"go"` or `"python"`. With `"typescript"`, Oxc parses `.ts`, `.mts`, `.cts` and `.tsx` files. With `"bash"`, `.sh` and `.bash` files parse with the pinned Bash grammar; see [Shell scripts](#shell-scripts) below. With `"go"`, `.go` files parse with the pinned Go grammar, and with `"python"`, `.py` and `.pyi` files parse with Ruff, the same parsers as syntax rules; see [Go and Python](#go-and-python) below. `contexts` lists `"comment"`, `"string"` or both, each once. A string context is a quoted string or the literal text of a template string, not a `${...}` substitution. With `requires`, only the `pattern` matches are filtered.

The file is parsed only when the pattern matches in it. If it can't be classified, because it doesn't parse or the grammar doesn't cover its extension, `check` exits 2 and `test` reports the fixture as one that cannot be judged. Rulecheck never guesses whether such a match counts. Narrow `paths` to the files the grammar covers. Only text rules take `ignoreInside`. The builder rejects it on syntax and forbidden-path rules, and the baseline `matcher` digest includes it. Rulecheck releases from before `ignoreInside` reject a policy that uses it as an unknown field (exit 2), so update every evaluator that checks the repository, including the trusted base tools in CI, before you use it. The [cookbook recipe](../cookbook/#skip-matches-in-comments-and-strings) runs it.

### Shell scripts

With `language: "bash"`, `"comment"` covers `#` comments and `"string"` covers `'...'`, `$'...'` and the literal text of `"..."`. Inside double quotes, `$x`, `${...}`, `$((...))` and `$(...)` are code, so a match there is reported. A heredoc body is data the script passes to a command, so it is never a comment or a string, whether or not its delimiter is quoted. A `#` inside a word, as in `a#b` or `x=#y`, does not start a comment.

The pinned grammar, tree-sitter-bash 0.25.1, mostly reads a script the way bash does, but it doesn't in a few places. In each one, the grammar can read code that bash runs as a comment or string. A file that has one of these constructs can't be classified, and `check` exits 2 once the pattern matches in it:

- A heredoc that isn't closed by a line that is exactly its delimiter, after tabs only for `<<-`. The grammar also ends a heredoc at ` EOF`, `EOF ` or `EOF;`, then reads the rest of the body as code. The delimiter must be letters, digits and `_`, bare, `\`-escaped or in one pair of quotes.
- A `#` that bash doesn't treat as the start of a word, such as one right after a `\`-newline continuation. For bash, `true\` followed by `# ; rm x` on the next line runs `rm x`. The grammar reads it as a comment.
- A carriage return, vertical tab or form feed anywhere in the file. The grammar reads them as blanks, but bash reads them as part of a word, so `true` followed by a carriage return and `# ; rm x` runs `rm x`. Convert CRLF scripts to LF.
- A backquoted `` `...` `` substitution. The grammar parses it into the same `command_substitution` node as `$(...)`, but bash re-reads backquoted text with its own escaping, so nested `` \` `` runs a command that the grammar reads as a word. Write `$(...)` instead.

A string is skipped even when it holds code that a command runs later, as in `sh -c '...'`, `eval "..."` or `ssh host '...'`. The grammar can't tell which arguments a command executes, so `"string"` suits rules whose quoted mentions really are just text.

Rulecheck also looked at classifying which command segment a match is in: the command name or its arguments, or the stage of a pipeline or list. The grammar gives each of these its own node (`command_name`, `command`, `pipeline`, `list`, `command_substitution`, `subshell`), so finding the segment is deterministic. Skipping by segment would not be fail-closed. Whether an argument runs depends on the command (`sudo rm`, `xargs rm`, `env rm`, `find -exec rm`), and nothing in the parse tree shows that. Backquoted and `$(...)` substitutions also share one node kind. So `ignoreInside` offers no segment contexts.

### Go and Python

With `language: "go"`, `"comment"` covers `//` and `/* */` comments, and `"string"` covers interpreted `"..."`, raw `` `...` `` (multiline included) and rune `'x'` literals. A struct tag such as `` `json:"name"` `` is a string literal, so it is a string, and so is an import path. Go has no interpolation.

A Go directive is an instruction to the toolchain, not a comment, so a match in one is always reported. Directives follow go/ast: `//go:build`, `//go:generate`, `//go:embed`, `//go:linkname` and any other `//name:arg` with no space after `//` (lowercase letters and digits before the colon, as in `//nolint:errcheck`), `//line `, `/*line `, `//export ` and `//extern `, plus the legacy `// +build` constraint. `// go:build` with a space is prose.

The comment right before `import "C"` is a cgo preamble, which cgo compiles as C. Rulecheck doesn't parse embedded C, so with `"comment"`, a `.go` file that imports `"C"` can't be classified and `check` exits 2 once the pattern matches in it. `"string"` alone still works in such a file.

With `language: "python"`, `"comment"` covers `#` comments. `"string"` covers every string literal: any prefix (`b`, `r`, `u`, `rb`, `Rb`, ...), single, double and triple quotes, multiline strings, and implicitly concatenated parts one at a time. **A docstring is a string.** Python stores it as a string constant, so `"string"` skips matches in it, including doctest `>>>` examples, which Rulecheck doesn't parse as code. List only `"comment"` to keep reporting docstring matches.

An f-string or t-string (`f"..."`, `rf'...'`, `t"..."`, any case) is carved: only its literal text is a string. Each `{...}` interpolation, its `!r` conversion and its `:...` format spec, nested `{...}` included, is code, and a string or comment inside one is classified on its own. In `f"{eval(x)} {'eval(y)'} {{eval(z)}}"`, `eval(x)` is reported, while `'eval(y)'` is a string and `{{eval(z)}}` is escaped literal text. Rulecheck never classifies a whole f-string as a string.

The pinned Python grammar reads a few files differently from Python. They can't be classified, and `check` exits 2 once the pattern matches in them:

- A carriage return not followed by a newline. Python ends the line there, but the grammar keeps the rest of the line in the `#` comment, so `# note`, a carriage return and `run()` runs `run()`. LF and CRLF files classify normally.
- A PEP 263 coding declaration (`# -*- coding: ... -*-` or `# vim: set fileencoding=...`) on line 1 or 2 for an encoding other than UTF-8. Python decodes the bytes with it, and UTF-7, for example, turns `+AAo-` into a newline, so text that looks like a comment becomes code.

## Record where a rule came from

A rule can name the review finding that led to it:

```ts
export default defineRule({
  id: "config/no-legacy-mode",
  // ...
  provenance: { finding: "https://github.com/acme/app/pull/42#discussion_r1234" },
  remediation: "Remove legacy_mode or set it to false.",
  // ...
});
```

`provenance` is optional and holds exactly one key, `finding`: an `https://` URL of at most 2048 characters, with no spaces or control characters. The builder rejects a non-https URL, an over-long URL, an empty object or any other key at the rule file's line and column. The evaluator rejects the same policy with exit 2 and names the rule.

Matching ignores `provenance`. A rule finds the same files and lines with or without it, fixtures run the same way, and findings in human or `--format json` output don't include it. It is still part of the rule, so the policy bytes and the shadow workflow's policy digest change when you add or edit it, and the rule is listed as changed in `effectivePolicyDiff`. Policies without `provenance` build exactly as before.

Rulecheck releases from before `provenance` reject a policy that uses it as an unknown field (exit 2). Before you add it, make sure every evaluator that checks the repository, including the trusted base tools in CI, is a release that supports it.

## Tag rules for coverage

A rule can carry stable tags, such as the architecture decision record it enforces or the domain it guards:

```ts
export default defineRule({
  id: "billing/no-float-amounts",
  // ...
  tags: ["adr/0007", "domain/billing"],
  remediation: "Parse amounts as integer cents (ADR 0007).",
  // ...
});
```

`tags` is optional. It holds 1 to 16 distinct tags. Each tag is at most 64 characters and is shaped like a rule ID: lowercase letters, digits and hyphens in parts joined by `/`. A tag is a label, not a link, so keep the same spelling for the same decision or domain across rules and repositories. The builder rejects an empty list, a non-string, a malformed tag or a repeated tag at the rule file's line and column. The schema (`uniqueItems`) and the evaluator reject the same policy with exit 2 and name the rule.

Matching ignores tags, as it ignores `provenance`. A rule finds the same files and lines with or without them, fixtures run the same way, findings in human or `--format json` output don't include them, and the baseline `matcher` digest leaves them out, so recorded counts stay valid. Tags are still part of the rule, so the policy bytes and the shadow workflow's policy digest change when you add, remove or reorder them. `rulecheck list` prints the same rule IDs as before. `rulecheck list --format json` prints each rule's tags, sorted, in the [rule inventory](../cli/#rule-inventory), and the [coverage recipe](../cookbook/#tag-coverage) reports which required tags have a rule.

Rulecheck releases from before `tags` reject a policy that uses them as an unknown field (exit 2). Before you add them, make sure every evaluator that checks the repository, including the trusted base tools in CI, is a release that supports them.

## Reusable exclusion sets and content skips

A rule can leave files out in three ways. They run in this order, in `rulecheck check` and `rulecheck test` alike:

1. `paths` puts a file in scope.
2. `exclude` and `excludeSets` take it out by path. Rulecheck doesn't open a file excluded this way, so an excluded file can't make the scan fail.
3. `skipIfContent` takes out a file that is still in scope, based on its first bytes.

### Named exclusion sets

Put a list of exclusion globs that several rules share in `.rulecheck/sets/<name>.set.ts`:

```ts
import { defineGlobSet } from "@pmdroid/rulecheck";

export default defineGlobSet({
  version: 1,
  globs: ["**/__generated__/**", "**/*.pb.ts"],
  include: ["third-party"],
});
```

The file name is the set's name: `generated.set.ts` is `generated`, and `web/vendor.set.ts` is `web/vendor`. Names use lowercase letters, digits and hyphens. A rule adds a set's globs to its `exclude` with `excludeSets: ["generated"]`. `include` adds the globs of other sets. A path matching any resolved glob is out of scope. Lists have no order or precedence, so a later set can't put a file back in scope.

Set files follow the same static subset as rule files: one import of `defineGlobSet`, literal `const` declarations and one `export default defineGlobSet({...})`. The builder parses them without running them, and a rule can't `import` a set. With `--commit`, the builder reads sets and rules from the same commit tree. A working-tree build reads both from the checkout. A set added only to the working tree is unknown to a commit build, which fails at the `excludeSets` entry that names it. The builder also rejects a `.rulecheck/sets` that is a symlink or a nested repository. `version: 1` is the only set version.

Limits, checked when the policy loads (exit 2):

| Limit | Value |
| --- | --- |
| `paths` and `exclude` globs per rule | 1 to 64 each (16 before sets) |
| Globs per set | up to 256, each up to 256 bytes |
| Sets per policy | 64 |
| Names in `excludeSets` or `include` | 1 to 16, no duplicates |
| Include depth | 4 levels, counting the set a rule names |
| Include cycles | rejected, with the cycle path |
| Distinct exclusion globs per rule after resolving sets | 256 |
| `paths` plus resolved exclusion globs over all rules | 4096 |

Every set is checked even when no rule uses it. Shared globs and a set reached twice count once. The caps come from timing `globset` on 200,000 synthetic paths: matching cost grows about linearly with the glob count, from 0.16 µs per path at 16 globs to 0.28 µs at 64 and 0.86 µs at 256. The policy-wide total bounds the work per path.

### Skip files by content

`skipIfContent` skips an in-scope file whose first `firstBytes` bytes contain a `literal` or match a Rust `regex`, for example a generated-file header:

```ts
skipIfContent: { kind: "regex", value: "^// @generated", firstBytes: 64 },
```

- Only text and syntax rules accept it, because forbidden-path rules never read content.
- `firstBytes` is required, from 1 to 65536. Rulecheck checks the predicate against those bytes only. A match must end inside them, and the cut can fall inside a multi-byte character.
- A syntax rule skips the file before parsing it, so a generated file that doesn't parse is skipped instead of failing.
- Fixtures go through the same check. A fixture whose `content` starts with the header expects `null`.
- The predicate only sees content that Rulecheck has read. A file in scope that can't be read still can't be judged and the check exits 2, even if its header would match. That covers a symlink, a file over 1 MiB and a file that isn't UTF-8. A file read for the predicate also counts toward `check --text-budget`: when it would exceed the budget, the scan stops before the predicate runs and reports the rule as not evaluated.
- A skipped file counts as out of scope. A text rule whose every in-scope file is skipped has an empty scope, and the check exits 2.

Policies without `excludeSets`, `skipIfContent` or set files build exactly as before. Releases from before these fields reject them as unknown (exit 2). Before you use them, make sure every evaluator that checks the repository supports them, including the trusted base tools in CI.

## Per-finding messages

A regex text rule can add a `message` template that tells each finding what it matched. The template is plain text with `{name}` references to the pattern's named groups:

```ts
export default defineRule({
  id: "config/no-legacy-settings",
  kind: "text",
  paths: ["config/*.toml"],
  pattern: { kind: "regex", value: "(?m)^(?<key>legacy_[a-z_]+) = (?<value>[^\\n]*)" },
  message: "{key} is set to {value}.",
  remediation: "Remove legacy_* settings; the defaults replace them.",
  // ...
});
```

A finding on `legacy_port = 8080` reads `legacy_port is set to 8080. Remove legacy_* settings; the defaults replace them.` The fixed `remediation` is always reported too, so the message carries the detail and the remediation says what to do. Write the message as a sentence. Human output prints it, a space, then the remediation.

The rules for a template:

- Only `kind: "text"` rules with a `regex` pattern can have one. A literal pattern has no groups to reference, so the builder and the evaluator reject `message` on literal, forbidden-path and syntax rules.
- A reference is `{name}`, where the name starts with a letter or underscore and continues with letters, digits or underscores. Every reference must name a group of the pattern, written `(?<name>...)` or `(?P<name>...)`. Numbered references such as `{1}` are not supported. Write `{{` or `}}` for a literal brace.
- A template is a single line of at most 512 bytes, with no control characters, and references 1 to 16 groups.
- The evaluator checks every reference when the policy loads and exits 2 with the rule ID on an unknown name, an unclosed `{` or a stray `}`.

How a message renders:

- Each reference is replaced by the text its group captured in that match. A group that did not take part in the match, such as an optional `(?<note> #old)?`, renders as empty text, the same as a group that matched nothing.
- Control characters in captured text (newlines, tabs, carriage returns, terminal escapes, DEL and C1) and the invisible Unicode format characters that reorder or hide text (bidirectional controls, zero-width characters, the BOM) are written as `\n`, `\r`, `\t` or `\u{hex}`. A finding stays one line and shows what is really in the file.
- Each captured value keeps at most 64 characters after escaping and ends with `…` when cut, without splitting an escape. The whole message is cut to 1024 bytes the same way.
- Rendering is a plain copy. Captured text that looks like a reference, `$1`, or regex syntax stays literal text, and neither the template nor the captured text is evaluated or compiled as a regex.

`message` does not change what matches. Fixtures, `expectAll` and the baseline matcher digest are the same with or without it. Rules without `message` produce exactly the output they did before. Rulecheck releases from before `message` reject a policy that uses it as an unknown field (exit 2), so update every evaluator that checks the repository, including the trusted base tools in CI, before you add one.
## Consistency rules

A rule with `kind: "consistency"` takes a `consistency` block instead of a `pattern` or `selector` and relates files of its inventory (`paths`, `exclude` and `excludeSets`) to each other. `form: "same-values"` compares the values that two named scopes, `left` and `right`, extract. `form: "subset"` takes the same two scopes and reports only the values of `left` that `right` lacks. `form: "path-exists"` checks that every reference a `source` scope extracts names a regular file of the inventory, resolved from the repository root (`base: "root"`) or the referencing file's directory (`base: "file"`). Each scope has a `name`, its own `paths` and optional `exclude` inside the inventory, and an `extract`: a regex over the file's text with exactly one capture group, `{ from: "path", pattern }` for a capture from the file's repository-relative path, `{ from: "yaml", path, take: "key" | "value" }` for the keys or scalar values a [structure path](#structured-yaml-rules) selects, or `{ from: "json", path, take: "key" | "value" }` for the keys or strings it selects in [strict JSON](#json-extracts). Any form takes any extract. The cookbook shows [each form](../cookbook/#keep-two-files-in-step) with its normalization, traversal and limit rules, [the `subset` recipe](../cookbook/#every-entry-needs-an-inventory-key) shows path and YAML extracts, and [a JSON registry recipe](../cookbook/#every-entry-needs-a-json-key) shows a JSON extract.

Fixtures for consistency rules list a synthetic inventory instead of one file:

```ts
fixtures: [
  {
    files: [
      { path: "docs/flags.md", content: "- `beta_search`\n" },
      { path: "config/flags/a.json", content: "{ \"beta_search\": true }\n" },
    ],
    expectFindings: [],
  },
],
```

Files in a scope that reads text, YAML, HCL or JSON need `content`; files in a `from: "path"` scope and other files only need a `path`. `expectFindings` lists every finding as `{ path, line, column }`, ordered by path, then location. A fixture in which a scope matches no file fails, because the check could not judge it either. The baseline `matcher` digest includes the `consistency` block. Releases from before consistency rules reject `kind: "consistency"` (exit 2), and releases from before JSON extracts reject `from: "json"` the same way, so update every evaluator that checks the repository, including the trusted base tools in CI, before you add one.

### JSON extracts

A `from: "json"` scope reads each of its files as [strict JSON](#structured-json-rules), with the same parser, limits and failure cases as a `format: "json"` structured rule, and walks `path` with the same segments. `take: "key"` takes the object member keys that selected each node, so the path ends in a `key`, `each: "mapping"` or `descendant` segment. `take: "value"` takes each selected JSON string.

```ts
extract: { from: "json", path: [{ key: "services" }, { each: "mapping" }], take: "key" }
```

Every extract gives text, and consistency compares text byte for byte. The cross-format value policy keeps the existing comparisons and refuses anything that would need a conversion:

| Source | Values it gives |
| --- | --- |
| Regex over text, `from: "path"` | The capture, trimmed; an empty capture is dropped. |
| `from: "yaml"` | A scalar's text after unquoting, trimmed. YAML scalars are untyped here, so `true`, `"true"` and `'true'` are all the text `true`. |
| `from: "hcl"` | [Static HCL](#compare-hcl-files) keys or complete string values. |
| `from: "json"`, `take: "key"` | Each member key, decoded (`"sea\u0072ch"` is `search`), not trimmed. |
| `from: "json"`, `take: "value"` | Each selected JSON string, decoded, not trimmed. |

A JSON extract makes `check` exit 2, in the working tree and with `--commit` alike, instead of comparing when:

- the path selects a boolean, `null` or a number with `take: "value"`. Rulecheck doesn't turn them into text, so JSON `true` never equals the string `"true"` or a YAML `true`, and `1.0` never equals `"1"`. Select strings or keys instead;
- the path selects an object or array where a value is taken;
- a taken key or string is empty or has surrounding whitespace. Other extracts trim, so `" search"` would otherwise silently become `search`;
- the file can't be judged as strict JSON: malformed input, comments (JSONC), a duplicate key after decoding, too deep or too large, or a name that doesn't end in `.json`.

**Missing and `null` differ.** A member that is missing selects nothing and adds no value. A member set to `null` still has its key, so `take: "key"` takes it, but `take: "value"` on it exits 2. `where` filters keep JSON types, as in structured JSON rules: `{ key: "enabled", equals: true }` keeps only entries whose `enabled` is the boolean `true`, not the string `"true"`. A `from: "yaml"` scope still takes string `equals` values only.

**A JSON extract with `subset` proves key membership, not field values.** `subset` checks that each left value appears somewhere in the right scope. It doesn't check what the member under that key holds, and it can't derive an expected value from a key. Take a package `exports` map whose convention is that every `src/<name>.ts` has an entry `"./<name>": "./src/<name>.ts"`. That convention is only partly covered:

- Membership is covered only when the extracted texts are already equal. A path capture gives `button` and the key is `./button`. Rulecheck has no capture substitution, so it can't add the `./`.
- A `path-exists` rule over `take: "value"` can check that every export target names a file in the inventory.
- No rule checks that the target under `./button` is `./src/button.ts`, because that needs a join between a key and its value. Consistency rules don't join, and derived expected values are out of scope.

Pair the extract with a [structured JSON rule](#structured-json-rules) when a member must hold a fixed value.

## Syntax rules

A rule with `kind: "syntax"` takes a `selector` instead of a `pattern`. Rulecheck parses each file in scope and reports the first selected node in document order, with the same one finding per rule per file as text rules. With `matches: "all"` the rule can also be [counted](#counting-syntax-nodes). Fixtures need `content`, as text fixtures do. The cookbook has tested examples for [TypeScript](../cookbook/#comments-in-function-bodies), [Rust](../cookbook/#comments-in-rust-function-bodies), [Go](../cookbook/#comments-in-go-function-bodies) and [Python](../cookbook/#comments-in-python-functions).

```ts
selector: {
  language: "typescript",
  node: "comment",
  inside: { kinds: ["function_declaration", "arrow_function", "method_definition"], field: "body" },
  ignore: [{ kind: "regex", value: "\\b(?:TODO|FIXME)\\b" }],
}
```

- `language` is `"typescript"`, `"rust"`, `"go"` or `"python"`. Scope each rule to its language's file extensions: `.ts`, `.mts`, `.cts`, `.tsx`; `.rs`; `.go`; or `.py` and `.pyi`, respectively. Any other file in scope cannot be judged.
- `node` is a named kind. For example, TypeScript supports `comment`, `non_null_expression` and `call_expression`. Rust has separate `line_comment` and `block_comment` nodes; Go and Python each have one `comment` kind.
- `inside` is optional. It keeps a node only when one of its ancestors has a kind in `kinds` (1 to 16 entries). With `field`, the node must also lie within that ancestor's `field` child. For example, `body` selects the function body and leaves out the parameters and return type. In Python, a comment before a function's first statement belongs to `function_definition`, not its `body`, so a Python rule that should see it omits `field`.
- `ignore` is optional. It drops a node whose source text contains a `literal` or matches a Rust `regex` (1 to 16 filters, each 1 to 4096 bytes). A dropped node doesn't hide a later one, so the next selected node is reported.
- `matches` is optional, and its only value is `"all"`. It opts the rule in to counting: `check --all-matches`, [baselines](../baselines/) and `expectAll` fixtures see every selected node. Without it, the rule can't be counted. See [counting syntax nodes](#counting-syntax-nodes).

Node kinds and fields are validated before scanning. If Rulecheck cannot parse an in-scope file or support the selector, the check exits 2 rather than reporting a clean result. Files are read up to 1 MiB. Without `matches: "all"`, a syntax rule reports the first selected node only and cannot be counted by `check --all-matches`.

### Parsers and migration from 0.1.x

Each language has one parser for both syntax rules and text context filtering:

| Language | Parser | Optional `selector.backend` assertion |
| --- | --- | --- |
| TypeScript / TSX | Oxc | `oxc` |
| Python | Ruff | `ruff` |
| Go | Gaijin Tree-sitter grammar | `gaijin` |
| Rust | Tree-sitter for Rust | `tree-sitter` |

Bash text context rules still use Tree-sitter for Bash. Remove an explicit
`backend: "tree-sitter"` on TypeScript, Python, or Go rules, or replace it with
the supported backend. The cutover preserves tested selectors and Go aliases
such as `func_literal`, `argument_list`, `inc_statement` and `dec_statement`,
but it does not emulate every node in the retired grammars. Unrecognized
selector kinds and fields fail validation. In Go, `type_arguments` is rejected
rather than silently missing generic calls that Gaijin represents differently.

Run `rulecheck test --strict-fixtures`, compare all findings to your approved
revision, then regenerate baselines for affected syntax and `ignoreInside`
rules. Pre-cutover matcher digests are intentionally not reused. Exact parser
failures are errors, not clean scans.

### Counting syntax nodes

A syntax rule with `selector.matches: "all"` has the same adoption path as a text or structured rule. Prove it with `expectAll` fixtures, record the existing findings in a [baseline](../baselines/), and fail only on additions. The default `check` is unchanged: it still reports the first selected node per file, the same finding as without `matches`.

```ts
selector: { language: "typescript", node: "non_null_expression", matches: "all" },
```

A counted rule reports each selected node once:

- **Identity.** A finding is its rule, path and byte range. The tree is walked once, so a node enclosed by several `inside` ancestors is still one finding: a comment in a function nested in another function, with `inside: { kinds: ["function_declaration"], field: "body" }`, lies in both bodies and counts once. Two distinct nodes of the selected kind with the same byte range would also be one finding. No such pair turned up in the pinned grammars, but if one occurs it counts once.
- **Multiplicity.** Nested nodes of the selected kind are separate findings, because their ranges differ. `f(g(h()))` has three `call_expression` findings, and `user!.address!` has two `non_null_expression` findings.
- **Order and positions.** Findings use the usual order: path, line and column, rule ID, then byte range. Two nested nodes that start at the same place share a line and column and differ in `byteEnd`, and the shorter one comes first. Positions are the same as in first-match mode, and the first counted finding in a file is the one a default check reports.
- **Fixtures.** `expectAll` lists every node's location in ascending order. A location repeats once for each nested node that starts there, as in `[{ line: 1, column: 11 }, { line: 1, column: 11 }]` for `const c = user!.address!;`. Text and structured rules still refuse duplicates. Without `matches: "all"`, the builder and the evaluator reject `expectAll` on a syntax rule.
- **Files that cannot be judged.** A scoped file that doesn't parse exits 2, as in a default check, so a count or a baseline is never taken from part of the files.

`matches` is part of the selector, so the baseline `matcher` digest covers it. Adding or removing it, or changing `node`, `inside` or `ignore`, invalidates that rule's recorded counts. Rulecheck releases from before `matches` reject a selector that uses it as an unknown field (exit 2), so update every evaluator that checks the repository, including the trusted base tools in CI, before you use it. The [cookbook recipe](../cookbook/#count-syntax-nodes) runs a counted rule, and the [CLI reference](../cli/#counted-syntax-rules) lists how each command and source option treats syntax rules with and without `matches`.

Rulecheck releases from before syntax rules reject a policy that uses `kind: "syntax"` (exit 2), and releases from before Rust, Go or Python support reject that `language` the same way. Update every evaluator that checks the repository, including the trusted base tools in CI, before you add one.

## Port a JavaScript regex

Every regex in a rule (`pattern`, `requires`, `skipIfContent` and a selector `ignore` filter) uses the dialect of the Rust [`regex`](https://docs.rs/regex/1/regex/#syntax) crate. That is the only dialect: there is no JavaScript mode and no second engine. The crate matches in time linear in the file size, whatever the pattern and the input. Write the pattern as a string, not a `/…/` literal, and double each backslash inside the TypeScript string. Write JavaScript flags as inline flags: `(?i)`, `(?m)` and `(?s)`. `g` has no equivalent and isn't needed: `check` reports the first match, and `--all-matches` reports every match.

Most JavaScript patterns mean the same thing in Rust. These don't:

| JavaScript | Rust regex | Write instead |
| --- | --- | --- |
| `[` inside a class is a literal bracket: `[^[]`, `[[\]]` | `[` opens a nested class, so these don't compile | `[^\[]`, `[\[\]]` |
| `[^]` matches any character | doesn't compile | `(?s:.)` |
| `&&`, `--` and `~~` inside a class are literal characters (without the `v` flag) | intersection, difference and symmetric difference: `[a&&b]` compiles and never matches | `[a\&\&b]`, `[a\-\-b]`, `[a\~\~b]` |
| `[[a]]` is the class `[[a]` followed by a literal `]` | the class `[a]` | `[\[a]\]` |
| `\d`, `\w` and `\b` are ASCII | Unicode: `\d` matches `٣`, `\w` matches `é`, and `\bfoo` doesn't match in `éfoo` | `[0-9]`, `(?-u:\w)`, `(?-u:\b)` |
| `.` excludes `\n`, `\r`, `\u2028` and `\u2029` | `.` excludes only `\n` | `[^\n\r\u{2028}\u{2029}]` |
| `\b(?=\w)` and `(?<=\w)\b`, the start and end of a word | no look-around | `\b{start}` and `\b{end}` |
| look-ahead `(?=…)`, `(?!…)` and look-behind `(?<=…)`, `(?<!…)` | not supported | a [rewrite](../cookbook/#port-a-javascript-regex), `paths` and `exclude`, or a [syntax rule](#syntax-rules) |
| backreferences `\1`, `\k<name>` | not supported | list the alternatives ([example](../cookbook/#port-a-javascript-regex)) |
| `a{,3}` is the literal text `a{,3}` | doesn't compile | `a{0,3}`, or `a\{,3\}` for the text |

A pattern that doesn't compile exits 2 and names the rule. For a nested-class mistake, look-around and backreferences, a `hint:` line after the regex crate's message says what to write instead:

```text
rulecheck: [source/no-console-output] invalid regex: regex parse error:
    \bconsole\.(?!error\b)\w+\(
               ^^^
error: look-around, including look-ahead and look-behind, is not supported
hint: the Rust regex dialect has no look-around. Match a token edge with \b, \b{start} or \b{end}; consume the next character, as in name(?:[^_]|$), instead of a look-ahead; or move the condition into paths, exclude or a syntax selector
```

A nested class or a set operator compiles, and Rulecheck runs it with its Rust meaning, because a rule may intend exactly that. When a fixture of such a rule fails, the failure line ends with a note on how JavaScript reads the same text:

```text
src/app.ts:1:1: [source/no-and-operator] fixture 1 expected a violation at 1:1, found no violation. Replace the operator. Update the rule or fixture. This pattern uses the && set operator inside a character class, which the Rust regex dialect applies as set operations but JavaScript without the v flag reads as literal characters; to match the operator characters literally, escape each one with a backslash.
```

The note only appears with a failing fixture, and only for these class constructs in `pattern`, `requires` or an `ignore` filter. A `skipIfContent` regex gets the compile hints but no note. Add a fixture for each input that the JavaScript rule was meant to catch, so a difference shows up in `rulecheck test`, not in a missed finding.

The rewrites have limits. A negative look-behind rewrite consumes the character before the match, so the finding starts one column early. A list of banned names doesn't catch a name that the list leaves out, where a negative look-ahead would. Rulecheck doesn't offer a backtracking engine for the remaining cases, because such an engine can take exponential time on crafted input.

## Structured YAML rules

A rule with `kind: "structured"` takes a `structure` instead of a `pattern`. Rulecheck reads each `.yml` or `.yaml` file in scope as YAML, walks an ordered `path` through every document, and applies one `assert`. Nothing in the file is executed. An alias is read as the node its anchor names, without copying it, and merge keys are not expanded. Fixtures need `content`, as text fixtures do. The cookbook has tested recipes for [a key every job must declare](../cookbook/#a-key-every-entry-must-declare), [a forbidden value](../cookbook/#a-forbidden-yaml-value), [a nested setting on selected steps](../cookbook/#a-nested-setting-on-selected-steps) and [a placeholder in a selected value](../cookbook/#a-placeholder-in-a-selected-value).

```ts
structure: {
  format: "yaml",
  path: [{ key: "jobs" }, { each: "mapping" }],
  assert: { kind: "has-key", key: "timeout-minutes" },
}
```

- `format` is `"yaml"` here. Any other file in scope can't be judged, so scope structured rules to `.yml` and `.yaml` files. [Structured JSON rules](#structured-json-rules) use `format: "json"` with the same paths and assertions.
- `path` lists up to 16 segments, applied in order. `{ key: "jobs" }` selects the value of the mapping key whose text is `jobs`. `{ index: 0 }` selects a zero-based sequence item. `{ each: "mapping" }` selects every value of a mapping and `{ each: "sequence" }` every item of a sequence. `{ descendant: "containers" }` selects the value of every `containers` key at any depth; see [Select a key at any depth](#select-a-key-at-any-depth). A segment that doesn't fit the node, such as a missing key, an index past the end, or `key` on a scalar or a sequence, selects nothing there.
- An `each` segment can take a `where` filter that keeps only some entries: `{ each: "sequence", where: { key: "name", equals: "Deploy" } }` keeps the steps whose `name` is `Deploy`, and `where: { key: "uses", matches: "^actions/checkout@" }` keeps the steps whose `uses` matches a Rust regex. The filter reads a direct key of the entry. An entry that isn't a mapping, lacks the key, or has a mapping or a sequence under it is left out, and so are its findings. `where` belongs only to `each` segments, and it has exactly one of `equals` or `matches`.
- `assert` is one of:
  - `{ kind: "present" }`: report a document where the path selects nothing, at the deepest node the path reached. A file with no documents, such as an empty file or one with only comments, is reported at 1:1.
  - `{ kind: "absent" }`: report each selected node, at the key that selected it.
  - `{ kind: "equals", value }`: report each selected node that isn't a scalar with that text.
  - `{ kind: "not-equals", value }`: report each selected scalar with that text.
  - `{ kind: "has-key", key }`: report each selected node that isn't a mapping with that key, at the key or item that selected it. With `each`, this checks every entry, for example that every job or every step declares a key.
  - `{ kind: "has-path", path }`: walk `path`, a list of `{ key }` and `{ index }` segments, from each selected node on its own, and report the node at the key or item that selected it when a segment finds nothing. A missing parent and a missing leaf report the same way, and one entry that passes doesn't excuse another.
  - `{ kind: "matches", pattern }`: report each selected node that isn't a scalar whose text matches the Rust regex `pattern`. Add `^` and `$` to match the whole text.
  - `{ kind: "not-matches", pattern }`: report each selected scalar whose text the Rust regex `pattern` matches, once, however often it matches. The finding points at the first match when Rulecheck can prove where it is in the source (see **Locations** below), and at the whole scalar otherwise. A mapping or a sequence is a finding, because it has no text to test.
  - `{ kind: "exact-keys", keys }`: report each selected node that isn't a mapping with exactly these keys, in any order. A missing key is reported at the key or item that selected the mapping, and each extra key at that key, so a mapping can have both. A key that isn't a scalar is an extra key.
  - `{ kind: "contains", value }`: report each selected node that isn't a sequence with a scalar item of that text, at the key or item that selected it. An empty sequence is a finding.

`has-path`, `matches`, `not-matches`, `exact-keys` and `contains` report a selected node of the wrong kind, such as a scalar where a mapping belongs. When the path selects nothing they report nothing, like the other assertions, so pair the rule with a `present` rule on the same path when the container or the value itself is required. A `not-matches` rule alone passes a file without the value.

`present` and `absent` need at least one segment. `value`, `key`, `equals` and each key are up to 1024 bytes without control characters; `has-path` takes 1 to 16 segments and `exact-keys` 1 to 64 distinct keys. Regexes in `matches`, `not-matches` and `where` are 1 to 1024 bytes of Rust regex syntax, compiled once when the policy loads with the same limits as text patterns, so an invalid pattern makes `validate`, `test` and `check` exit 2 before any file is read.

Matching follows these rules:

- **Missing paths.** Only `present` reports a missing path. Every other assertion reports nothing when the path selects nothing, including a path whose `where` filter keeps no entry, so pair them with a `present` rule when the key is required.
- **Multiple documents.** Each document of a `---`-separated file is checked on its own, and findings from every document are reported.
- **Aliases.** An alias (`*name`) stands for the node its anchor (`&name`) names earlier in the same document, so a step list shared by several jobs, or one reused step, is checked wherever an alias puts it. Every segment, `where` filter, assertion and `descendant` walk follows an alias to the anchored node and reads it in place. A node that the path reaches both directly and through aliases is evaluated once per route, and identical findings are then merged. A finding about the node itself, such as a failing `matches` or an extra key, is one finding where the node is written in the anchor. A finding at the key that selected the node, such as a missing key for `has-key`, comes once per selecting key. An alias used as a key has the text of its anchored scalar, so a key written twice that way is a duplicate key. Anchors are local to their document, and a later anchor with the same name replaces an earlier one for the aliases after it.
- **Scalars.** Keys, values, `where` filters and `matches` and `not-matches` patterns compare by the text after unquoting. Comments are never part of a value. Quoting style and tags are ignored and no type resolution happens, so `true`, `"true"` and `!!str true` all have the text `true`, and `on` stays the key `on`. A key that is itself a mapping or a sequence never matches a `key` segment. A YAML rule's `value` and `where` `equals` are strings: `true` or `null` there is rejected when the policy loads, so write `"true"`.
- **Locations.** A finding has a one-based line and Unicode scalar column and the byte range of the node it points at, quotes included. A `not-matches` finding instead points at the first match inside the value when the source holds the matched text byte for byte: in a plain scalar up to its first line break, in a quoted scalar up to its first escape or line break (`''` in single quotes counts as one quote), in a literal block (`|`) on every line, and in a JSON string between its escapes. Otherwise, such as after a folded line, in a folded block (`>`), after a YAML escape, after a tag, or when the token itself is escaped, it points at the whole scalar rather than guessing a line or column. Findings in a file come in ascending byte order, and each failing node is one finding, so `check --all-matches` and baselines count them and fixtures can use `expectAll`.

A file in scope that Rulecheck can't judge makes `check` exit 2 and name the rule, file and position, in the working tree and with `--commit` alike, and `test` reports such a fixture as one that cannot be judged. That happens when:

- the file isn't valid YAML, including tabs used for indentation and invalid UTF-8;
- any mapping in the file has a duplicate key, because tools disagree on which value wins;
- an alias names no anchor earlier in its document, including an anchor in another `---` document (`the YAML alias near 3:7 names no anchor earlier in its document`) or one written later in the file (`found unknown anchor`);
- the path, a `where` filter or an assertion looks up a key in a mapping with a `<<` merge key, even when an alias leads there, because Rulecheck doesn't expand merge keys. A `descendant` segment looks up keys in every mapping it searches;
- the path, a filter, an assertion or a walk follows an alias that is written inside the node its anchor names, such as `node: &n {child: {parent: *n}}`. That node contains itself, so its structure never ends. Only such an alias can bring a path back to a node it has already passed, so this is how Rulecheck detects a cycle. The message names the alias and the anchored node (`follows the YAML alias at 3:13 into its anchored node at 1:7, which contains the alias, so the structure is cyclic`). The same alias off the path, such as under `child` when the path stops at `name`, is fine;
- following aliases takes a node deeper than 128 levels, counted along the path from the document root (`nests deeper than 128 levels through the YAML alias at …`);
- the check reads more than 12,800,000 nodes in one file (`reads more than 12800000 nodes in the file`), or one path segment holds more than 200,000 selected nodes (`selects more than 200000 nodes in one segment`). A node counts each time a segment, filter, assertion or walk reads it, so a node reached through ten aliases counts ten times. A file without aliases stays under both limits, because each segment reads each node at most twice (once more for its `where` filter) and `has-path` at most once per segment. These limits stop repeated references from multiplying the work, as in a list of ten aliases to a list of ten aliases, eight levels deep;
- the file nests deeper than 128 levels or has more than 200,000 nodes as written. An alias is one node, whatever it names.

Files are read up to 1 MiB and count toward `--text-budget`. Parsing is a single pass over the parser's events, without recursion, and each path segment visits each selected node once. A `descendant` segment reads each node below the nodes it starts from once, however they overlap, and an anchored node again each time an alias leads to it. Rulecheck pins saphyr-parser 0.4.1 exactly, because a parser update can change how a file reads.

Rulecheck releases from before structured rules reject a policy that uses `kind: "structured"` (exit 2), releases from before `where`, `has-path`, `matches`, `exact-keys` and `contains` reject a policy that uses them, releases from before `not-matches` reject that assertion, and releases from before `descendant` reject that segment. Update every evaluator that checks the repository, including the trusted base tools in CI, before you add one. For Terraform files, see [Static HCL](#static-hcl).

### Select a key at any depth

A fixed path has a fixed depth. When the same key sits at a different depth in each file, such as `containers` in each Kubernetes workload kind or `properties` in a nested JSON schema, a `descendant` segment selects it wherever it is:

```ts
structure: {
  format: "yaml",
  path: [{ descendant: "securityContext" }, { key: "privileged" }],
  assert: { kind: "not-equals", value: "true" },
}
```

This one rule reports `privileged: true` in a Pod (`spec.containers`), a Deployment (`spec.template.spec.containers`) and a CronJob (`spec.jobTemplate.spec.template.spec.containers`). The [capability matrix](../capabilities/) runs it and a JSON schema rule, `[{ descendant: "properties" }, { each: "mapping", where: { key: "type", equals: "object" } }]`, on their corpus.

- **What is searched.** The node the segment starts from and every node below it, through mappings and sequences, including sequences inside sequences. A key directly in the starting node is selected just as `{ key }` selects it, so `[{ descendant: "privileged" }]` and `[{ key: "privileged" }]` agree on a file where the key is only at the top.
- **What is selected.** The value of every mapping entry whose key text is exactly the name, at the key that selected it, as `key` selects. A value that equals the name, a longer key such as `privilegedMode`, and a string that contains the name are not keys and never match. The name is one exact key, 1 to 1024 bytes without control characters. There are no wildcards, patterns or JSONPath.
- **Repeated matches.** A match inside another match is selected too: in a schema, the `properties` of `address` and the `properties` nested inside it are both selected. When the segment starts from several nodes and one contains another, as after an earlier `descendant` segment, every match is still selected once. A match inside an anchored node is selected once per alias that leads to it, and its identical findings are reported once (see **Aliases** above). Selected nodes come in source order, so findings stay distinct and ordered by location, and `--all-matches`, baselines and `expectAll` count each one.
- **No match.** A `descendant` that finds nothing selects nothing, as a missing `key` does: `present` reports at the deepest node the path reached, and every other assertion passes.
- **What can't be judged.** The segment reads every node it searches and follows every alias among them, so a mapping with a `<<` merge key or a cyclic alias anywhere below its starting nodes exits 2, even off any match, because a merge key could hide a match and a cycle never ends. Put a fixed `key` segment first to search only part of the file. In JSON, `<<` is an ordinary key. Files that nest deeper than 128 levels or have more than 200,000 nodes exit 2 before any segment runs, so a walk never passes on part of a file.
- `descendant` takes no `where`; put an `each` with `where` after it. A `has-path` assertion takes only `key` and `index` segments. A consistency extract with `take: "key"` can end in a `descendant` segment.

## Structured JSON rules

`format: "json"` reads each `.json` file in scope as one strict JSON value (RFC 8259) and applies the same `path` segments and assertions as [YAML](#structured-yaml-rules): `key` selects an object member, `index` an array item, and `each: "mapping"` or `each: "sequence"` every member value or item. Findings, `--all-matches`, baselines and fixtures work the same way. The cookbook has a tested recipe for [a typed JSON value](../cookbook/#a-typed-json-value).

```ts
structure: {
  format: "json",
  path: [{ key: "private" }],
  assert: { kind: "equals", value: true },
}
```

Unlike YAML, JSON scalars keep their type, so a rule compares type and value together:

- A string `value` (or `where` `equals`) matches only a JSON string with that text after decoding escapes, so `"true"` doesn't match `true`, and `""` doesn't match `null`.
- `value: true` or `value: false` matches only that boolean, and `value: null` only `null`. These values are available only with `format: "json"`.
- A number never equals a `value` and never matches a regex. Rulecheck doesn't coerce numbers, so a rule can't compare them yet.
- `matches`, `not-matches` and `where` `matches` test strings only: a number, boolean or `null` doesn't match, so `matches` reports it and `not-matches` passes it. To require a string there, add a `matches` rule with `pattern: "^"` on the same path.
- Object keys are always strings and compare after decoding, so `"a\u0062"` is the key `ab`. `<<` is an ordinary key, and JSON has no aliases.
- **Missing and `null` differ.** A member set to `null` is present: `present` passes, `absent` reports it, and `equals` reports it unless the value is `null`. A missing member is reported only by `present`, so a rule that requires a member with a given value pairs `present` with `equals`, as the cookbook recipe does.

Locations follow the YAML rules: a one-based line, a Unicode scalar column and the byte range of the node, so a string's range includes its quotes and an object's or array's range runs from its opening to its closing bracket. A `present` finding for a missing member points at the object that lacks it.

A file in scope that Rulecheck can't judge makes `check` exit 2 and name the rule, file and position, in the working tree and with `--commit` alike, when:

- the file isn't strict JSON: comments (JSONC), trailing commas, single quotes, unquoted keys, leading zeros, `NaN`, a byte order mark, an empty file, or anything after the first value. The message gives serde_json's reason and the line and column near the error;
- a string has an escape for an unpaired UTF-16 surrogate, such as `"\ud800"`, which has no Unicode text;
- any object has a duplicate key after decoding escapes, so `{"ab": 1, "a\u0062": 2}` is a duplicate;
- the file nests deeper than 128 levels or has more than 200,000 values;
- the file's name doesn't end in `.json`. A `.jsonc` file, or a `.JSON` file (paths are case-sensitive), can't be judged, so scope JSON rules to `.json` files.

Files are read up to 1 MiB and count toward `--text-budget`. serde_json 1 validates the whole file first and decodes every string; Rulecheck then makes one forward pass over the valid text to record each value's position, without recursion. Consistency rules can take keys and strings from JSON with a [JSON extract](#json-extracts). JSON Schema and numeric comparison are not available yet.

Releases from before JSON support reject a policy with `format: "json"` (exit 2), so update every evaluator that checks the repository, including the trusted base tools in CI, before you add one.

## Type-check rules in your repository

In the Rulecheck checkout, `npm run typecheck` checks the bundled rules and examples. In your own repository, install the SDK and TypeScript:

```bash
npm install -D @pmdroid/rulecheck typescript
```

Add `.rulecheck/rules/**/*.rule.ts` to your TypeScript project's `include` and run
`npx tsc --noEmit`. No path alias or Rulecheck source checkout is needed for type checking.
Use a Rulecheck CLI version that recognizes the new package name before updating existing rules.

A typo such as `col` instead of `column` then fails with `TS2353` at the rule file and line. Without the type check, `rulecheck validate` still exits 2, but the error points at a position in the generated policy JSON.

Rule files import `defineRule` from `@pmdroid/rulecheck` and export one `defineRule({...})` declaration. The builder still accepts the legacy `@rulecheck/sdk` marker for existing rules. The builder accepts literals, arrays, objects with explicit keys, and references to earlier literal constants. It does not execute TypeScript modules. `rulecheck` pipes the versioned JSON from the builder to the evaluator; there is no generated policy file to commit.

To reuse authoring logic across rules, such as one check applied to several packages, don't import a helper from a rule file: the builder rejects it. Generate plain rule files from a TypeScript helper when you author them, and commit the output. The cookbook recipe [Reuse authoring logic across rules](../cookbook/#reuse-authoring-logic-across-rules) shows the layout, the generator and a `--check` mode for CI.

To retire a rule, remove the rule source in a reviewed change and document what replaced it or why it no longer applies. The shadow workflow still checks the candidate against base policy, even when proposed policy removes a rule. Retire an obsolete rule separately rather than weakening it to get another change through.

### Node-scoped requirements and captured values

Use a syntax selector's optional `condition` when the requirement belongs to a
node, not to the whole file. Both tests look for a descendant of the given
named kind whose named field's source text exactly equals the test value.
This example reports a function declaration that calls `start()` but has no
`finish()` call in its own scope:

```ts
selector: {
  language: "typescript",
  node: "function_declaration",
  condition: {
    when: { node: "call_expression", field: "function", equals: "start" },
    require: { node: "call_expression", field: "function", equals: "finish" },
    stopAt: ["arrow_function", "function_expression", "method_definition",
      "generator_function_declaration", "generator_function"],
    captureField: "name",
    message: "Handler {node} calls start without finish.",
  },
}
```

Nested nodes of the selected kind are always boundaries. List any other
boundaries in `stopAt`. Comments and strings cannot satisfy a call test.
`captureField` makes the selected node's field text available as `{node}`.
The finding points to the selected node; as with other syntax rules, add
`matches: "all"` to count all findings. A scan exceeding the node-visit
limit cannot be judged.

To compare each JSON mapping entry to a value derived from its own key, use
`equals-key-template`:

```ts
structure: {
  format: "json",
  path: [{ key: "exports" }, { each: "mapping" }],
  assert: {
    kind: "equals-key-template",
    keyPattern: "^\\./(?P<name>[a-z]+)$",
    valueTemplate: "./dist/{name}.js",
    message: "Export {name} points to the wrong file.",
  },
}
```

Only keys matching the Rust regex are judged. The value must be a JSON string
that exactly equals the expanded template; swapped values and non-strings
fail at their value spans. Unknown capture names are invalid, and a required
capture not participating in a match is an error, not an empty comparison
value. Use `{{` or `}}` for literal braces. Captures and templates are data,
never regular expressions or code to execute. This assertion checks selected
entries. To compare a nested value while keeping the outer key as the capture
source, leave the final `each: "mapping"` in `structure.path` and put the
remaining key/index steps in `assert.valuePath`, for example
`valuePath: [{ key: "types" }]`. A missing value is reported at its parent
entry. To require at least one selected key to match `keyPattern` per scoped
file, set `requireMatch: true`. Otherwise no matching keys is a pass, useful
when a file legitimately has no qualifying entries.

### Static HCL

Set `structure.format: "hcl"` and scope the rule to `.tf`, `.tfvars` or
`.hcl` files. The [cookbook](../cookbook/#check-a-terraform-policy-built-from-locals)
has runnable rules for IAM policies, listener ports and Terraform inputs.
A body maps
attribute names to values. A block of type `resource` with labels
`storage_bucket` and `logs` is selected at
`resource → storage_bucket → logs → each sequence`. The sequence holds all
matching blocks in authored order, even when labels repeat. A key-presence
assertion on a selected block checks that block, not comments, siblings, or
nested blocks.

Rulecheck compares strings, booleans, integers and null by type. Numeric
values in `equals`, `not-equals`, `contains` and `where` must be safe
integers between −9007199254740991 and 9007199254740991. For example,
`443` differs from `"443"`. Object keys can be identifiers or expressions
that resolve to a string. An unresolved key makes the object opaque. Duplicate decoded keys, duplicate attributes and
ambiguous block and attribute names are errors.

#### Evaluate source expressions

Rulecheck reads one file at a time. A `local.name` reference can use a
declaration anywhere in an unlabelled `locals` block in that file, including
a later declaration. A selected literal retains its source location through
references, indexing and collection operations. A computed result points
at its expression.

```hcl
locals {
  services = { api = 443, internal = 8080 }
  public   = [for name, port in local.services : name if port == 443]
}
output "public_services" {
  value = join(",", local.public)
}
```

The path `output → public_services → each sequence → value` selects `"api"`.

| Expression | Static behavior |
| --- | --- |
| References and collections | Read attribute and index steps, splats, tuples, objects, filtered `for` expressions and grouped object results. Object iteration follows key order. |
| Conditions and operators | Select a branch when the condition is known. Support parentheses, boolean logic, scalar equality, integer comparisons and checked signed 64-bit arithmetic. Overflow, division by zero and fractional results stay unknown. |
| Templates | A single interpolation preserves its type. Mixed templates interpolate known scalars and evaluate `%{ if }` and `%{ for }` directives with known inputs in quoted strings and heredocs. Whitespace strip markers apply only to adjacent literal text. |
| Terraform `dynamic` blocks | In `.tf` files, expand unlabelled content for a known list or map. The iterator exposes `.key` and `.value`, including with a custom `iterator`. The resulting blocks share the ordinary block path. |
| Collection functions | `concat`, `merge`, `lookup`, `keys`, `values`, `length`, `contains`, `flatten`, `reverse`, `sort`, `distinct` and `compact`. Sorting, deduplication and compaction use strings. |
| String functions | `join`, `split` with a nonempty separator, `trimspace`, `trimprefix`, `trimsuffix`, `startswith`, `endswith`, `strcontains` and scalar `tostring`. Case conversion with `upper` and `lower` is limited to ASCII, as is string `length` without CRLF. |

Rulecheck applies these operations to authored values. It does not infer
provider types or apply Terraform's implicit type conversions. Expansion
shares the file's 128-level depth and 200,000-node limits, with a separate
work limit for repeated operations and generated data.

#### Inspect a `jsonencode()` argument

For a call to `jsonencode` with one statically known object or array, paths see the
argument as a mapping or sequence. The matcher never serializes it to JSON.
For example, this rule fragment checks scalar actions in a top-level
`policy` attribute.

```ts
structure: {
  format: "hcl",
  path: [
    { key: "policy" },
    { key: "Statement" },
    { each: "sequence", where: { key: "Effect", equals: "Allow" } },
    { key: "Action" },
  ],
  assert: { kind: "not-equals", value: "*" },
},
```

```hcl
policy = jsonencode({
  Statement = [
    { Effect = "Allow", Action = "*", Resource = var.target },
    { Effect = "Deny", Action = "*" },
  ]
})
```

The finding points to the first `"*"` in the Terraform source. The rule
doesn't read `Resource`, and the filter skips the second statement. For a
list of actions, add `{ each: "sequence" }` after the `Action` step.
Namespaced calls, argument expansion, unsupported functions and calls such as
`jsonencode(var.policy)` stay opaque.

#### Compare partially known strings

Rulecheck keeps the fixed text around interpolations in quoted strings and
heredocs. An unknown interpolation may expand to any string, including an
empty one. The same comparisons apply in `where` filters.

- `"arn:aws:s3:::${var.bucket}/*"` passes `not-equals "*"` because the
  fixed text rules out an exact wildcard. `"*${var.suffix}"` is undecidable.
- `matches` and `not-matches` can use a literal pattern with optional start
  and end anchors. For example, `/ReadOnlyAccess$` matches
  `"arn:${var.partition}:iam::aws:policy/ReadOnlyAccess"`. A finding on a
  partial string points at the whole template. More complex patterns need
  the complete string.
- `contains` passes if any item equals the requested value, even if other
  items are unknown. If no item matches and one could still match, the
  result is undecidable.

A direct presence check can see an opaque attribute. When a path, filter
or assertion needs an unresolved value, `check` exits 2 with its location.
Unresolved inputs include cyclic or external references, variable defaults
that might be overridden, provider results, unknown loop bounds and generated
block labels. Rulecheck never
runs Terraform, reads external files through expressions or fetches modules.
Use the JSON format for `.tf.json` files when checking their JSON structure.

#### Compare HCL files

A consistency rule can use `extract: { from: "hcl", path, take: "key" }`
to collect selected mapping keys. Use `take: "value"` for complete string
values. Partial strings, unresolved values, nonstrings, empty strings and
strings with surrounding whitespace cannot be taken as values. A missing
path contributes nothing. The [Terraform input example](../cookbook/#find-undeclared-terraform-inputs)
compares names across files without merging the files into one evaluation context.

### Relative TypeScript imports

Select TypeScript string nodes with
`reference: { kind: "relative-import", forbid: "src/db/**" }` to prohibit
references whose repository-relative target matches the glob. The operator
selects static imports (including TypeScript import-equals), export-from, and the first quoted argument to
`import()` in TS and TSX, not comments, ordinary strings, or computed
imports. It decodes literal escapes, resolves slash-separated dot segments
against the importing file's directory, and reports at the quoted specifier.
It does not open target files, follow symlinks, resolve packages or aliases,
guess extensions, or build a dependency graph. Nonrelative specifiers and
targets outside the repository are out of scope. Optional messages can use
`{specifier}` and `{target}`. Use `matches: "all"` for baselines and to
report every prohibited reference. A reference assertion and a node
`condition` cannot be combined in one selector.
