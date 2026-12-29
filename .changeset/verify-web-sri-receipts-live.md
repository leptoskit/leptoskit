---
leptoskit_codepush: minor
leptoskit_web: minor
leptoskit_axum: minor
leptoskit_cli: minor
---

# Verify a live site with `lk verify live`

Add end-to-end live web verification, Subresource Integrity (SRI), strict CSP, well-known verification routes, and RFC 9421 / RFC 9530 signed HTTP receipts:

- `leptoskit_codepush::verify::receipts`: `wasm32`-compatible RFC 9530 `Content-Digest` and RFC 9421 Ed25519 HTTP Message Signatures with request-nonce binding and the explicit fail-closed `ReceiptMachine` state machine.
- `leptoskit_web`: Subresource Integrity (`integrity="sha384-..."`, `crossorigin="anonymous"`, and SRI-checked Wasm `fetch`) on `ShellOptions`, plus the deterministic strict `ContentSecurityPolicy` builder.
- `leptoskit_axum`: `verification_router` serving `/.well-known/leptoskit/*`, `strict_csp_from_capabilities` / `strict_csp_layer`, and `signed_receipts_middleware` (`ReceiptSigner`).
- `leptoskit_cli`: `lk verify live <origin>` verifying signed policies, Merkle transparency proofs, live served frontend asset hashes, HTML CSP/SRI posture, capability manifests, and signed HTTP receipts.
