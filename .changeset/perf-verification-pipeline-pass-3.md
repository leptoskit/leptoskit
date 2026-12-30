---
"leptoskit_codepush": patch
"leptoskit_lint": patch
---

# Speed up audit pre-filtering and receipt verification

Replaces multi-pass `RegexSet` pre-filtering in `leptoskit_lint` with a single-pass Teddy SIMD scanner and in-place call-site guards for `build.rs`, `RawHtml::trusted`, `.attr`, `env::var`, and doc-comment lines, cutting full-workspace release auditing by another ~1.5x with exact `syn` AST parity. Adds zero-clone `ReceiptMachine::into_report` and direct byte-slice RFC 9421 signature formatting in `leptoskit_codepush`.
