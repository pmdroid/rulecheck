# Node-free exact-commit check prototype

The existing static TypeScript authoring stays unchanged. This experiment moves the
compiler step out of the scan, for a CI job that can produce an authenticated
artifact once and reuse it for multiple exact commits. It is not an installed
feature or a change to default execution.

Build the example with `cargo build --locked --example packed_check`. A trusted
compiler job holds an exact policy commit and invokes `tools/pack-policy.mjs`.
The scanner verifies the externally pinned digest, corresponding policy commit,
and evaluator version. It then feeds policy to the same native evaluator on a
separately pinned head commit. The scanner needs Git, not Node or npm. No user
authors or commits a generated policy file.

The artifact digest is **not** a signature. A candidate job must not control
both the artifact and the expected digest, or choose the trusted policy commit
or evaluator. Keep the trusted base policy and proposed policy as separate
artifacts, with independently verified digests. This prototype uses a pinned
commit instead of a working-tree cache; an edited rule in a new policy commit
requires a new artifact and digest. It does not design a cache for dirty trees.
A native replacement for the TypeScript authoring parser could remove Node from
the producer too, but it is a separate project with a larger compatibility
surface.
