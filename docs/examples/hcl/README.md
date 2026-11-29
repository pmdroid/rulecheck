# Static HCL adapter: design decision (PAS-2764)

**Decision.** HCL can be a parser adapter for the existing structured model. It does not need Terraform-specific rules. The model needs one small extension, an opaque node for expressions, which works the way a YAML alias already works. Building it is technically a go with the scope below. It should still wait for demand: the [capability matrix](../../src/content/docs/capabilities.md#priority-after-the-matrix) found two HCL intents, both from Terraform, and ranks HCL behind named-key descendant and document-local subset.

Everything here is synthetic. Nothing in this directory is part of the `rulecheck` crate or its CI. The spike never runs Terraform, renders a template, evaluates an expression or reads a module, provider or variable file.

## What is here

| Path | Contents |
| --- | --- |
| `valid/` | Blocks with zero, one and two labels, repeated blocks, literals and collections, comments. |
| `unsupported/expressions.tf` | One attribute per kind of nonliteral expression. |
| `malformed/` | Unclosed blocks and strings, a missing value, duplicate attributes and object keys, an attribute and a block with one name, invalid one-line layouts. |
| `spike/` | A throwaway Rust program on `hcl-edit =0.10.0` that maps each file onto the structured model and measures limits. |
| `expected.txt` | The spike's output for every fixture: one line per node with its path, kind, `line:column` and value, or the error that would exit 2. |

Reproduce it with:

```sh
cd docs/examples/hcl
CARGO_TARGET_DIR=/tmp/hcl-spike cargo run --release --manifest-path spike/Cargo.toml -- map valid/*.tf unsupported/*.tf malformed/*.tf | diff - expected.txt
CARGO_TARGET_DIR=/tmp/hcl-spike cargo run --release --manifest-path spike/Cargo.toml -- limits
```

## Mapping onto the structured model

`src/structured.rs` already has mappings, sequences and typed scalars (strict JSON keeps string, number, boolean and null apart). HCL maps onto those:

| HCL | Node | Example path (`expected.txt`) |
| --- | --- | --- |
| A body (the file, or a block's `{ }`) | mapping | `$` |
| `name = expr` | key `name` in the body's mapping | `.module.vpc[0].version` |
| Block `type "a" "b" { }` | key `type`, one mapping level per label, then a **sequence** of bodies | `.resource.storage_bucket.logs[0]` |
| Block with no labels | key `type`, then a sequence of bodies | `.terraform[0]`, `.resource.firewall.web[0].ingress[1]` |
| `"text"`, `<<EOT` heredoc, `<<-EOT` heredoc without `${` or `%{` | string scalar, escapes and `$${`/`%%{` decoded, `<<-` indentation removed | `.locals[0].dollar` is `cost: ${amount}` |
| `42`, `1.5`, `1e3`, `-1` | number scalar | `.locals[0].negative` |
| `true`, `false`, `null` | boolean and null scalars | `.locals[0].yes` |
| `[ ... ]` | sequence | `.locals[0].list[4][0]` |
| `{ k = v }`, `{ "k" : v }` | mapping; identifier and literal string keys are the same key | `.locals[0].object.b` |
| Comments `#`, `//`, `/* */` | nothing | `valid/comments.tf` has one `acl` |

**Repeated blocks.** The last step for a block is always a sequence, even when the block appears once. Two `ingress` blocks become `ingress[0]` and `ingress[1]`, and two `module "vpc"` blocks in one file become `module.vpc[0]` and `module.vpc[1]` (HCL accepts that; Terraform rejects it later). A rule walks `{ each: "sequence" }` over the bodies and reports each one on its own. I rejected the Terraform JSON shape, which writes a single block as an object and a repeated one as an array. There, adding a second `ingress` block changes the path, and a rule written against one shape passes the other unchecked.

Labels nest in order, so a rule that doesn't care about one label uses `each: "mapping"` there. `resource` needs two such steps and `module` one. Every rule in the two Terraform intents fits within the existing 16-segment limit.

**Ambiguous bodies exit 2.** One body can't use a name both as an attribute and as a block type (`malformed/attribute-and-block.tf`). It also can't hold blocks of one type with different label counts (`b "x" {}` beside `b "x" "y" {}`), because the key would need to be a sequence and a mapping at once. Both are rare and both cannot be judged.

**Typing.** HCL scalars compare like strict JSON. A rule value `"true"` matches only the string, `true` only the boolean, and numbers never equal or match anything. `hcl-edit` stores numbers as `f64`, `i64` or `u64` and prints `1e3` as `1000` and a 30-digit integer as `1.2345678901234568e29`. The adapter must take a number's text from its source span, as the JSON parser does, rather than from the parsed value.

## Nonliteral expressions

The model needs one new node kind. A YAML alias is the precedent: it is a node that Rulecheck won't expand, and any path step, `where` filter or assertion that reads it exits 2 (`alias()` in `src/structured.rs`). HCL expressions become the same kind of node, generalized from `Value::Alias` to an opaque value with a format-specific message:

| Expression | Spike label | Example |
| --- | --- | --- |
| Reference, splat, index | `reference` | `var.bucket_acl`, `local.acl`, `var.buckets[*].name`, `ingress.value` |
| Bare identifier | `variable or keyword` | `type = string` |
| Function call | `function call` | `lower("PUBLIC-READ")` |
| Template with `${ }` | `interpolated template` | `"public-${var.mode}"`, and `"${"lit"}"` too |
| Template with `%{ }` | `template directive` | `"%{if true}public-read%{endif}"` |
| Conditional | `conditional` | `var.public ? "public-read" : "private"` |
| Operator, except `-` before a number literal | `operation` | `1 + 1` |
| Parentheses, even around a literal | `parenthesized expression` | `("public-read")` |
| `for` expression | `for expression` | `{ for k, v in var.tags : k => v }` |
| Object with any computed key | `object with a computed key` | `{ (var.key) = "x" }` |

The rules, the same as for an alias today:

- The attribute still exists. `present`, `absent` and `has-key` on the enclosing body judge it, so `has-key version` passes `version = var.v`.
- Every other assertion that selects the expression exits 2: `equals`, `not-equals`, `matches`, `not-matches`, `contains`, `exact-keys` and `has-path`. So does a path step into it (`tags.team` when `tags = var.tags`) and an `each` over it.
- A `where` filter whose key holds an expression exits 2. It must not drop the entry, which is what `where` does today with a mapping or a sequence, because that would pass unchecked.
- The message names the expression kind and its position, for example `the structure path reaches an HCL reference at 7:10; Rulecheck does not evaluate expressions, so write a literal or narrow the path scope`.
- A literal never turns into an expression, or the other way round. `"cost: $${amount}"` is the literal text `cost: ${amount}`.

## The two Terraform intents with an HCL rule

Each of these is a sketch. `format: "hcl"` does not exist, so neither file is a rule today.

```ts
// infra/no-public-acl
structure: {
  format: "hcl",
  path: [{ key: "resource" }, { each: "mapping" }, { each: "mapping" }, { each: "sequence" }, { key: "acl" }],
  assert: { kind: "not-matches", pattern: "^public-read(-write)?$" },
}

// infra/module-version
structure: {
  format: "hcl",
  path: [{ key: "module" }, { each: "mapping" }, { each: "sequence" }],
  assert: { kind: "has-key", key: "version" },
}
```

Run against the existing conformance trees (`spike map` on `docs/examples/conformance/terraform-*`):

| Case | Text rule today | HCL rule |
| --- | --- | --- |
| `no-public-acl` violation | fails at 3:1 | fails at the value, 3:10 |
| `no-public-acl` pass, `#` comment | passes | passes |
| `no-public-acl` `/* */` comment | **fails** at 5:1 (gap) | passes: the comment isn't a value |
| `no-public-acl` `acl = var.bucket_acl` | **passes** (gap) | exits 2 at 7:10: a reference |
| `module-version` violation | fails at 1:1 | fails at the block, 1:1 |
| `module-version` one pinned, one unpinned | **passes** (gap) | fails at `module "peering"`, 6:1 |

Every HCL outcome equals the case's `intended` outcome in `matrix.json`, including `incomplete` for the variable case, so both intents would move from partial to exact. A module with a local `source = "./modules/x"` doesn't take a version, and a `where` with `matches` on `source` can leave it out without any new operation.

## Parser assessment

I compared `hcl-edit =0.10.0`, a pure Rust parser from the hcl-rs project, with `tree-sitter-hcl =1.1.0`, which would reuse the pinned `tree-sitter =0.27.2`.

| Question | hcl-edit 0.10.0 | tree-sitter-hcl 1.1.0 |
| --- | --- | --- |
| Valid `valid/*.tf` | all parse | rejects `exponent = 1e3` (accepts `1.5e+3`) |
| `a = "x" b = "y"` on one line, `{ a = 1\n b = 2 }` | parse error at the second attribute | **accepts** |
| Lone `\r` between attributes | parse error | **accepts** |
| Duplicate attribute, duplicate object key | parse error at the second key | accepts; the adapter would have to check |
| Unclosed string | error at 2:3, the start of the attribute, not the string | `MISSING` node at the end |
| UTF-8 BOM | parse error at 1:1, as strict JSON | accepts |
| Spans | byte ranges on every expression, key, label and block | byte ranges on every node |
| Deep nesting | refuses past 64 levels with a parse error, in microseconds, for lists and blocks; refuses 128 chained binary operators | no limit (100,000 levels parse in 81 ms); the adapter would bound it |
| New crates in `Cargo.lock` | 7, all Rust: `hcl-edit`, `hcl-primitives`, `winnow`, `pratt`, `vecmap-rs`, `fnv`, `ryu` | 1, plus a C grammar to compile |

tree-sitter-hcl accepts inputs that HCL rejects and rejects a valid number, so its errors and the HCL spec disagree in both directions. hcl-edit matches the spec on every fixture and has its own stack bound. **Use hcl-edit, pinned exactly**, like the other parsers.

**Malformed input.** Every file in `malformed/` fails with a `line:column` and exits 2. The positions are useful but not always precise: an unclosed string points at the start of its attribute line. Tests should pin the exit code and line, and accept the column the pinned parser gives.

**Resource limits** (`spike limits`, release build, one core):

| Input | Parse only | Parse and map |
| --- | --- | --- |
| 1,000 resource blocks, 80 KiB | 3 ms | 3 ms, 5,003 nodes |
| 10,000 blocks, 819 KiB | 28 ms | 41 ms, 50,003 nodes |
| 40,000 blocks, 3.3 MiB | 117 ms | exits 2 at 200,000 nodes after 218 ms |
| 70,000 blocks, 5.8 MiB | 192 ms | exits 2 at 200,000 nodes after 296 ms |

Parsing is linear at about 35 ms per MiB. Peak memory for the run was 318 MiB, which is about 50 times the largest input, because hcl-edit builds its whole syntax tree before the adapter can count nodes. The existing 64 MiB text budget would allow a single file that needs several GiB. So the adapter needs a per-file byte cap of a few MiB before it parses, and it should exit 2 above it. The node limit (`MAX_NODES` 200,000) and depth limit (`MAX_DEPTH` 128, never reached, since hcl-edit stops at 64) then work as they do for YAML and JSON. The spike's first version looked keys up with a linear scan and took 2.4 s on the 40,000-block file, so the production adapter needs a hash index per mapping, as `Tree` already keeps.

**Worktree and exact commit.** The adapter is a function of one file's bytes. It never follows `source`, never reads `.terraform/`, `*.tfvars` from another path, or the lock file, and has no network access. `check --commit` reads the blob and the working tree reads the file, through the same code as YAML and JSON, so both modes give the same result on the same bytes. Inventory, untracked files and symlinks keep their existing rules.

## What maps cleanly and what doesn't

- **Clean:** blocks and labels, repeated blocks as sequence items, attributes, literal scalars with JSON typing, lists, objects, comments, heredocs without interpolation, duplicate detection, spans.
- **Needs the extension:** every nonliteral expression, as one opaque node kind shared with YAML aliases.
- **Exit 2 by design:** an attribute and a block type with one name, one block type with different label counts, files over the byte cap.
- **Out of reach for a generic HCL adapter, and documented rather than fixed:**
  - A `dynamic "ingress"` block is an ordinary block of type `dynamic`. A rule over `ingress` doesn't see it, so a rule that must cover dynamic blocks needs a second rule, as Rust line and block comments do.
  - `count`, `for_each`, module inputs and variable defaults are never applied.
  - `*.tf.json` files are strict JSON to Rulecheck. A `"${var.x}"` string there compares as plain text, so HCL rules shouldn't be scoped to them and the docs should say so.

## Recommended build scope

One PR, when demand clears the gate:

1. `format: "hcl"` for structured rules on `.tf`, `.tfvars` and `.hcl` files, read with `hcl-edit` pinned exactly. Wire it into `src/structured.rs`, `schema/policy-v1.json`, `tools/build.mjs` `checkShape()` and `sdk/index.d.ts` together.
2. The mapping above, built into the existing `Tree` so the node, depth and duplicate checks are shared, plus a per-file byte cap.
3. Generalize `Value::Alias` into the opaque node with HCL messages, including the `where` rule.
4. Strict-JSON typing for HCL rule values (`true`, `false`, `null`), with number text from the source.
5. Relabel `infra/no-public-acl` and `infra/module-version` in `matrix.json` and `capabilities.md`, using these fixtures as tests.

Not in that PR: consistency extracts with `from: "hcl"`, `.tf.json`, any Terraform-specific behavior (`dynamic`, meta-arguments, module resolution), TOML and JSONC. TOML and JSONC are separate formats that each wait for their own demand.
