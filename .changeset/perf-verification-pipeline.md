---
"leptoskit_codepush": patch
"leptoskit_lint": patch
"leptoskit_axum": patch
"leptoskit_cloud": patch
"leptoskit_cli": patch
---

# Speed up full-stack verification and auditing

`MerkleLog` now maintains an aligned power-of-two subtree cache so root hashes, inclusion proofs, and consistency proofs run in O(log N) time with wire-identical serialization. `leptoskit_lint::audit_project` and `audit_project_with_signals` parallelize Rust file scanning with Rayon, combine anti-obfuscation and `unsafe` walks, and use a sound pre-filter with single-pass Trust Score signal collection. `leptoskit_axum` and `leptoskit_cloud` serve verification endpoints as pre-serialized zero-copy `Bytes`, and `lk verify live`, `lk verify score`, and bundle hashing parallelize independent HTTP fetches and SHA-256/SHA-384 hashing.
