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
- TypeScript and TSX: [tree-sitter-typescript](https://github.com/tree-sitter/tree-sitter-typescript/tree/75b3874edb2dc714fb1fd77a32013d0f8699989f), generated once each in `typescript/` and `tsx/`, with `tree-sitter-javascript@0.23.1` available in the upstream checkout. The patch gives type-query calls priority in type arguments, backports the [tagged template type arguments fix](https://github.com/tree-sitter/tree-sitter-typescript/pull/382) from commit `3517fdf`, and treats bare ampersands as JSX child text without changing HTML entity nodes.

Copy the relevant scanner and headers as laid out here. Recompress each generated
`src/parser.c` with `gzip -n -9 -c`. Run Rulecheck's syntax and reference
integration tests and compare the upstream grammar corpus before repinning.
