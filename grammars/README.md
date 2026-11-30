# Parser dependencies

Go uses the vendored [Gaijin 1.27.1 grammar](go-gaijin/README.md). Cargo expands
the compressed source and compiles it with its scanner; there is no parser
generator or Node dependency for that build step. TypeScript and TSX use
Oxc, Python uses Ruff, and Rust and Bash retain their pinned Tree-sitter
crates. The Rust dependency manifest and lockfile pin their versions.

The public TypeScript parser regression check runs with
`npm ci --ignore-scripts && node tools/check-typescript-corpus.mjs`. It reads
pinned TypeScript and TanStack Query sources and checks them with the reference
syntax parser and the bundled Oxc parser. It does not execute or type-check
the corpus code. The test fails if Oxc rejects any reference-accepted file.
