# Gaijin Go syntax grammar

This opt-in grammar targets Go 1.27. It is distinct from Rulecheck's default
patched Go grammar. Its node kinds and fields follow a different schema.
Existing selectors should not be moved to this grammar without verifying them.

The parser, scanner, and parser header are unmodified from
[tree-sitter-golang v1.27.1](https://github.com/GaijinEntertainment/tree-sitter-golang/tree/d5d8d20612cf79f4a1a60d842a3c383150c87dfa).
The upstream license is included. Build with Cargo using the standard
tree-sitter runtime and the vendored ABI 15 parser. No Node or Go installation
is needed.

To reproduce the vendored files, check out revision
`d5d8d20612cf79f4a1a60d842a3c383150c87dfa`, copy `LICENSE`,
`src/scanner.c`, and `src/tree_sitter/parser.h`, then compress
`src/parser.c` with `gzip -n -9 -c` into `src/parser.c.gz`.
