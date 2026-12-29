# Full-Stack Verification & Security Auditing

Use this reference when building a **verifiable** LeptosKit application or when auditing an open-source LeptosKit deployment to answer user questions such as:

- _"Is the production site actually running the public open-source code?"_
- _"Does this website track me or send my data to third parties?"_
- _"Is this codebase obscuring its behavior or cloaking verification?"_

## Core rule: separate independent claims

Never conflate a self-reported badge, version endpoint, image tag, or passing health check with verified execution. LeptosKit models verification as an explicit, fail-closed state machine (`VerificationMachine`) with **7 independent claims** and a **5-level Trust Ladder**:

| Trust Level                  | What is cryptographically proven                                                                      | What remains a trust assumption                              |
| ---------------------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `level0_unverified`          | Nothing authenticated yet                                                                             | Everything                                                   |
| `level1_source_reproducible` | Signed deployment policy + reproduced source artifacts and/or live frontend asset byte match          | Host/CDN operator could still run a different backend binary |
| `level2_platform_witnessed`  | Independently pinned platform witness (e.g. LeptosKit Cloud) attested the running image & edge assets | Cloud platform control plane & hardware                      |
| `level3_hardware_attested`   | Confidential computing TEE quote bound directly to the active TLS session key (RA-TLS)                | CPU/TEE silicon & firmware manufacturer                      |
| `level4_enforced_client`     | Independently installed client verified both frontend bytes and hardware-attested backend end-to-end  | Installed client binary, OS, and silicon                     |

**Rule for agents:** Always report the exact `trust_level`, every verified claim, AND every entry in `not_verified`. Never claim "100% trustless" — state the exact verified boundary and what remains unverified.

## Verifying a live deployment

Run `lk verify live` (or call the `verify_live_site` MCP tool via `lk mcp`) with a **separately pinned public key** obtained from the project's public repository (never from the live site being checked):

```bash
lk verify live https://app.example.com \
  --key <64-hex-ed25519-public-key> \
  --repository https://github.com/owner/repo \
  --state ~/.config/leptoskit/verify-app.json \
  --receipt-path /api/health \
  --json
```

What `lk verify live` checks in strict fail-closed order:

1. **Signed DSSE Deployment Policy** (`/.well-known/leptoskit/deployment.json`): verifies the Ed25519 DSSE v1 signature against pinned `--key`, verifies canonical origin, repository, clock skew, expiry, and monotonic sequence against `--state` (refusing rollbacks and equivocation).
2. **Transparency Log Proofs** (`/.well-known/leptoskit/transparency.json`): when pinned via `--transparency-key` or bound in policy v3, verifies the Ed25519 signed Merkle checkpoint, RFC 6962 inclusion proof for the policy payload digest, and append-only consistency across runs via `TransparencyMonitor`.
3. **Frontend Assets & HTML Hardening** (`/.well-known/leptoskit/assets.json`): verifies manifest hash and root hash against policy v3 `frontend` binding, downloads every listed HTML/JS/Wasm/CSS asset and verifies exact byte length, SHA-256, and SHA-384 Subresource Integrity (`sri_sha384`), and inspects `GET /` for strict `Content-Security-Policy` and `integrity="sha384-..."` tags.
4. **Declared Privacy & Capability Contract** (`/.well-known/leptoskit/capabilities.json`): checks canonical SHA-256 against policy v3 `capabilities_sha256` and returns `tracking`, `egress_origins`, `cookies`, `local_storage`, `secrets`, `sri_enabled`, and `strict_csp`.
5. **Nonce-Bound Signed HTTP Receipts** (`--receipt-path`): sends a fresh 128-bit `X-Leptoskit-Nonce` and drives `ReceiptMachine` (`Initial -> HeadersParsed -> DigestVerified -> SignatureVerified -> RequestBound`) over RFC 9530 `Content-Digest` and RFC 9421 Ed25519 `Signature-Input`/`Signature`.

## Auditing a codebase for obfuscation and deceptive claims

Even when a project is open source, a dishonest author can try to hide tracking, load mutable remote code, or serve different behavior to verification scanners ("cloaking"). Always audit the repository source with `lk verify audit` (or the `audit_project_safety` MCP tool):

```bash
lk verify audit . --json
lk verify audit . --fail-on-dubious
```

### Automated checks performed by `AuditMachine`

1. **Capability vs `Cargo.lock` cross-check (`capability_mismatch`)**: inspects `Cargo.lock` for analytics/telemetry crates (`leptoskit_analytics`, `posthog*`, `sentry*`, `opentelemetry*`, `amplitude*`, `mixpanel*`, `segment*`, `google-analytics*`, `datadog*`, `newrelic*`, `plausible*`, `fathom*`). If `[verify.capabilities].tracking = "none"` yet any telemetry crate is linked, the audit immediately marks the project **`dubious`**.
2. **Six anti-obfuscation lint rules** (always enforced at `strict` level by `lk verify audit`, and opt-in for `lk lint` via `[lint] auditability = "standard" | "strict"`):
   - `no_dynamic_eval`: catches `js_sys::eval`, `Function::new_*`, and `.eval(...)`.
   - `no_opaque_inline_js`: catches `#[wasm_bindgen(inline_js = ...)]` and `RawHtml::trusted` containing `<script>` or `javascript:`.
   - `no_unpinned_external_assets`: catches remote `http://`/`https://` `<script>` tags or `.js`/`.wasm` URLs without `integrity=`.
   - `no_raw_env_secret`: catches direct `std::env::var` reads of secret-looking environment variables outside `[verify.capabilities.secrets]`.
   - `no_response_cloaking`: catches conditional branches combining request identity headers (`User-Agent`, `X-Forwarded-For`, `Sec-CH-UA`, `CF-Connecting-IP`) with bot/crawler/verifier identifiers.
   - `no_opaque_build_script`: catches `build.rs` files invoking network clients (`reqwest`, `ureq`, `TcpStream`, `curl`, `wget`) or opaque shells (`sh`, `bash`, `python`, `node`).
3. **Attack-surface inventory**: counts every `unsafe` block/fn/trait/impl and lists every custom `build.rs` file in the workspace for manual inspection.

### Manual agent audit checklist (beyond static lints)

When reviewing an open-source codebase for a user, also inspect:

- **Every `build.rs` and custom `proc-macro` crate**: verify nothing generates hidden network calls, obfuscated string decoding (`base64`/`hex`/XOR built dynamically into URLs), or conditional backdoors.
- **Every outbound HTTP/WebSocket call**: compare destinations against `[verify.capabilities].egress` and the CSP `connect-src` header.
- **Every `leptoskit-lint: allow(...)` suppression**: treat suppressions on any of the six auditability rules as high-priority review targets — confirm the justification is benign and documented.
- **API input/output transparency**: check exported `leptoskit_rpc` specs (`lk rpc spec`) and `capabilities.json` to confirm no undocumented telemetry parameters or covert side-channels are sent in ordinary API calls.

## Best practices: designing an easily verifiable LeptosKit app

1. **Initialize `[verify]` in `leptoskit.toml`:**
   ```bash
   lk verify init \
     --repository https://github.com/owner/repo \
     --origin https://app.example.com \
     --key-out ~/.config/leptoskit/app-deploy.key \
     --tracking none
   ```
2. **Turn on strict auditability lints in `leptoskit.toml`:**
   ```toml
   [lint]
   markup = "builder"
   auditability = "strict"

   [verify.capabilities]
   tracking = "none"
   egress = ["https://api.example.com"]
   sri = true
   strict_csp = true
   receipts = true
   ```
3. **Mount well-known verification routes, strict CSP, and signed receipts in Axum:**
   ```rust
   use leptoskit_axum::{
       ReceiptSigner, VerificationAssets, signed_receipts_middleware,
       strict_csp_layer, verification_router,
   };

   let verify_assets = VerificationAssets::new()
       .with_deployment_policy_file("deployment.json")?
       .with_assets_manifest(&asset_manifest)?
       .with_capabilities_from_config(&config.verify.unwrap().capabilities, repo, commit)?;

   let app = Router::new()
       .merge(api_routes.layer(axum::middleware::from_fn_with_state(
           ReceiptSigner::new(signing_key, release_id),
           signed_receipts_middleware,
       )))
       .merge(verification_router(verify_assets))
       .layer(strict_csp_layer(&capabilities, Some(&nonce))?);
   ```
4. **Emit Subresource Integrity in SSR document shells:**
   ```rust
   let shell = ShellOptions::from_env()
       .csp_nonce(&nonce)
       .integrity_map(sri_digests);
   ```
   `ShellOptions::hydration_scripts()` automatically adds `integrity="sha384-..." crossorigin="anonymous"` to CSS/JS/Wasm `<link>` tags and loads Wasm via `fetch(url, { integrity, credentials: 'same-origin' })`.
5. **Reproduce builds hermetically before signing policies:**
   ```bash
   lk verify build --out ./release-bundle
   lk verify reproduce --bundle ./release-bundle/bundle \
     --manifest ./release-bundle/inventory.json \
     --sha256 <pinned-inventory-sha256>
   ```

## MCP tools for agents (`lk mcp`)

| Tool                       | Purpose                                                                                  |
| -------------------------- | ---------------------------------------------------------------------------------------- |
| `verify_live_site`         | Verifies a live origin end-to-end (policy, transparency, live assets, CSP/SRI, receipts) |
| `verify_deployment_policy` | Authenticates a signed DSSE `deployment.json` against pinned keys                        |
| `audit_project_safety`     | Runs `AuditMachine` over a local repository to detect tracking mismatches & obfuscation  |
| `verify_receipt`           | Verifies an RFC 9421 / RFC 9530 signed HTTP response receipt with `ReceiptMachine`       |
