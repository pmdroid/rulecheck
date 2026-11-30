# Patched tree-sitter grammars

Rulecheck includes generated parsers for Go, TypeScript and TSX until the fixes
are available in upstream packages. Cargo expands the compressed C source into
`OUT_DIR` and compiles it offline. There is no parser generator or Node
dependency at build time. The C source is compressed to keep the repository
and crate small. The original licenses are included.

To reproduce, check out the exact upstream revisions below and apply the
corresponding patch with `git apply --unidiff-zero /path/to/rulecheck/grammars/<name>.patch`.
Run tree-sitter CLI **0.26.3** with `generate --abi 15`.

- Go: [tree-sitter-go](https://github.com/tree-sitter/tree-sitter-go/tree/2346a3ab1bb3857b48b29d779a1ef9799a248cd7), generated at its root. The patch accepts expressions as the single argument to Go 1.26 `new`, without changing `make`'s type-first argument grammar.
- TypeScript and TSX: [tree-sitter-typescript](https://github.com/tree-sitter/tree-sitter-typescript/tree/75b3874edb2dc714fb1fd77a32013d0f8699989f), generated once each in `typescript/` and `tsx/`, with `tree-sitter-javascript@0.23.1` available in the upstream checkout. The patch gives type-query calls priority in type arguments, backports the [tagged template type arguments fix](https://github.com/tree-sitter/tree-sitter-typescript/pull/382) from commit `3517fdf`, and accepts bare ampersands in JSX text and string attributes without changing HTML entity nodes. It also accepts indexed import types and distinguishes the contextual modifier `override` from an identifier at statement start.

Copy the relevant scanner and headers as laid out here. Recompress each generated
`src/parser.c` with `gzip -n -9 -c`. Run Rulecheck's syntax and reference
integration tests and compare the upstream grammar corpus before repinning.

The public TypeScript parser regression check runs with
`npm ci --ignore-scripts && node tools/check-typescript-corpus.mjs`. It reads
TS/TSX sources from pinned TypeScript and TanStack Query commits; it does not
execute their code or type-check it. The npm lock pins the reference syntax
parser. Rulecheck uses the same grammar selection and parse function as a
normal syntax rule. Known disagreements are recorded by path and first
diagnostic in `tests/typescript-corpus-known.json`; CI rejects new or changed
disagreements and prints the entries to remove when coverage improves.
