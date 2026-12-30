# Full-Stack Verification & Security Auditing

Use this reference when building a **verifiable** LeptosKit application, deploying to **LeptosKit Cloud** (`[cloud.verify]`), or auditing an open-source LeptosKit deployment to answer questions such as:

- _"Is the production site actually running the public open-source code?"_
- _"Does this website track me or send my data to third parties?"_
- _"Is this codebase obscuring its behavior or cloaking verification?"_

## Core rule: separate independent claims

Never conflate a self-reported badge, version endpoint, image tag, or passing health check with verified execution. LeptosKit models verification as explicit, fail-closed state machines (`VerificationMachine`, `ReceiptMachine`, `AuditMachine`, `TrustScoreMachine`, `CloudVerificationMachine`, `GuestVerificationMachine`, and `AttestedSessionMachine`) across **7 independent claims** and a **5-level Trust Ladder**:

| Trust Level                  | What is cryptographically proven                                                                      | What remains a trust assumption                              |
| ---------------------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `level0_unverified`          | Nothing authenticated yet                                                                             | Everything                                                   |
| `level1_source_reproducible` | Signed deployment policy + reproduced source artifacts and/or live frontend asset byte match          | Host/CDN operator could still run a different backend binary |
| `level2_platform_witnessed`  | Independently pinned platform witness (e.g. LeptosKit Cloud) attested the running image & edge assets | Cloud platform control plane & hardware                      |
| `level3_hardware_attested`   | Confidential computing TEE quote bound directly to the active TLS session key (RA-TLS)                | CPU/TEE silicon & firmware manufacturer                      |
| `level4_enforced_client`     | Independently installed client verified both frontend bytes and hardware-attested backend end-to-end  | Installed client binary, OS, and silicon                     |

**Rule for agents:** Always report the exact `trust_level`, every verified claim, AND every entry in `not_verified`. Never claim "100% trustless" — state the exact verified boundary and what remains unverified.

## Recommended production setup for LeptosKit Cloud (`[cloud.verify]`)

**Not active yet:** LeptosKit Cloud accepts `[cloud.verify]` but a deploy ignores it: no egress allowlist, no witness attestation, nothing served from the edge. Tell people so, and never report these protections as in place from `leptoskit.toml` or from the points `lk verify score` gives for the settings; only a live attestation proves them.

When deploying a production app to **LeptosKit Cloud**, enabling `[cloud.verify]` alongside `[verify]` and `[lint] auditability = "strict"` is the **expected and recommended setup** (it is opt-in, `enabled = false` by default):

```toml
[cloud]
project = "my-app"
region = "eu-central"

# Recommended on LeptosKit Cloud (opt-in; enabled = false by default)
[cloud.verify]
enabled = true
mode = "witnessed" # "standard" | "witnessed" | "confidential"
repository = "https://github.com/owner/repo"
require_reproducible = true
egress_allowlist = [
	"203.0.113.0/24",
] # public CIDRs enforced via Kubernetes NetworkPolicy
transparency_log = true # default: true

[verify]
repository = "https://github.com/owner/repo"
deployment = "production"
origins = ["https://app.example.com"]
deployment_keys = ["<64-hex-ed25519-public-key>"]
# Optional independent rebuild reviewers & digest-pinned container images:
# approvers = ["<64-hex-ed25519-public-key>"]
# threshold = 1
# builder_image = "docker.io/library/rust@sha256:<64-hex>"
# runtime_image = "<image>@sha256:<64-hex>"

[verify.transparency_log]
origin = "https://log.example.com"
public_key = "<64-hex-ed25519-public-key>"
required = true

[verify.capabilities]
# Allowed enum values (snake_case): "none" | "first_party_consent" | "first_party" | "third_party"
tracking = "none"
# Canonical https://host[:port] origins browsers may contact (mapped to CSP connect-src)
egress = ["https://api.example.com"]
cookies = ["session"]
local_storage = []
sri = true # default: true
strict_csp = true # default: true
receipts = true # default: false

# Map of UPPERCASE env var name -> human-readable purpose (never store values here!)
[verify.capabilities.secrets]
DATABASE_URL = "Primary Postgres database connection string"
STRIPE_KEY = "Server-side Stripe API key"

[lint]
markup = "builder"
auditability = "strict" # "standard" (warn) | "strict" (deny all 6 anti-obfuscation rules)
```

Key distinctions:

- **Browser `egress` vs. server `egress_allowlist`:** `[verify.capabilities].egress` lists browser `https://` origins added to CSP `connect-src` (do not list server-only APIs like Stripe there if browsers never call them). `[cloud.verify].egress_allowlist` lists public IPv4/IPv6 CIDRs enforced on server pods via Kubernetes `NetworkPolicy` (private/loopback/link-local CIDRs are rejected).
- **Level 2 (`mode = "witnessed"`):** the Cloud build worker fetches from `repository`, enforces deterministic double-build checks (`require_reproducible = true`), signs DSSE in-toto SLSA v1 provenance + `CloudAttestation`, serves `/.well-known/leptoskit/cloud-attestation.json` and RFC 6962 Merkle proofs from the platform edge (outside app code), and pins pod admission to exact image digests.
- **Level 3 (`mode = "confidential"`):** targets TEE nodes (`kata-cc-snp`, `kata-cc-tdx`, `contrast`) with Traefik TCP TLS pass-through (`IngressRouteTCP`), blocks `pods/exec`/`attach`/`portforward`/`ephemeralcontainers`, and binds active TLS sessions to hardware TEE quotes via `AttestedSessionMachine` (requires provisioned TEE hardware; never mocked).

## Exact CLI command reference (`lk verify`)

### 1. Initialize `[verify]` and generate a deployment key

```bash
lk verify init \
  --repository https://github.com/owner/repo \
  --origin https://app.example.com \
  --key-out ~/.config/leptoskit/app-deploy.key \
  --tracking none
```

Optional flags: repeatable `--origin`, `--deployment <name>` (default `"production"`), `--builder-image <image@sha256:...>`, `--dry-run`. Keep `--key-out` strictly outside Git; commit the printed public key in `leptoskit.toml` and `SECURITY.md`/`README.md`.

### 2. Build and reproduce backend/website releases hermetically

```bash
lk verify build \
  --recipe recipe.json \
  --secret DATABASE_URL --secret STRIPE_KEY \
  --out ./release-bundle

lk verify reproduce \
  --bundle ./release-bundle/bundle \
  --manifest ./release-bundle/inventory.json \
  --sha256 <trusted-inventory-sha256>
```

(`--recipe` is required for `lk verify build`. Pass `--checkout <clone>` to read from a local Git clone, or `--offline` on `reproduce` to skip network steps.)

### 3. Sign a Deployment Policy (v1, v2, or v3 DSSE envelope)

```bash
lk verify sign \
  --policy policy.json \
  --key ~/.config/leptoskit/app-deploy.key \
  --out deployment.json
```

Policy v3 JSON shape (`format_version: 3` adds optional `frontend`, `api_spec_sha256`, `capabilities_sha256`, and `transparency`):

```json
{
	"format_version": 3,
	"kind": "leptoskit-deployment-policy",
	"repository": "https://github.com/owner/repo",
	"deployment": "production",
	"origins": ["https://app.example.com"],
	"sequence": 1,
	"issued_at": 1793750400,
	"expires_at": 1796342400,
	"releases": [
		{
			"commit": "<40-hex-commit>",
			"inventory_sha256": "<64-hex>",
			"executable_sha256": "<64-hex>",
			"frontend": {
				"assets_root_sha256": "<FrontendAssetManifest::root_sha256()>",
				"manifest_sha256": "<FrontendAssetManifest::canonical_sha256()>",
				"asset_count": 4
			},
			"api_spec_sha256": "<optional 64-hex SHA-256 of lk rpc spec>",
			"capabilities_sha256": "<CapabilityManifest::canonical_sha256()>"
		}
	],
	"transparency": {
		"log_origin": "https://log.example.com",
		"tree_size": 1,
		"leaf_index": 0,
		"root_hash": "<64-hex>"
	}
}
```

### 4. Verify a live deployment end-to-end (`lk verify live`)

Always pass the target origin as a **positional argument** (NOT `--origin`) and pin the public key from the public repository (never from the live site):

```bash
lk verify live https://app.example.com \
  --key <64-hex-ed25519-public-key> \
  --repository https://github.com/owner/repo \
  --state ~/.config/leptoskit/verify-app.json \
  --transparency-key <64-hex-log-public-key> \
  --receipt-path /api/health \
  --json
```

Optional flags: omit `--key` inside a checkout to read `[verify].deployment_keys`; `--receipt-key <HEX>` if receipts use a separate signing key; `--allow-http --policy-origin https://app.example.com` for local loopback tests.

Fail-closed verification sequence inside `lk verify live`:

1. **Signed DSSE Deployment Policy** (`/.well-known/leptoskit/deployment.json`): verifies Ed25519 DSSE signature against pinned `--key`, origin, repository, clock skew, expiry, and monotonic sequence against `--state` (refusing rollback and equivocation).
2. **Transparency Log Proofs** (`/.well-known/leptoskit/transparency.json`): verifies Ed25519 signed Merkle checkpoint, RFC 6962 inclusion proof, and append-only consistency across runs via `TransparencyMonitor`.
3. **Frontend Assets & HTML Hardening** (`/.well-known/leptoskit/assets.json` + `GET /`): verifies manifest & root hash against policy v3 `frontend`, downloads every listed asset and checks byte length, SHA-256, and `sri_sha384`, and inspects `GET /` for strict `Content-Security-Policy` and `integrity="sha384-..."`.
4. **Declared Privacy & Capability Contract** (`/.well-known/leptoskit/capabilities.json`): verifies canonical SHA-256 against policy v3 `capabilities_sha256` and extracts `tracking`, `egress_origins`, `cookies`, `local_storage`, `secrets`, `sri_enabled`, `strict_csp`, and `receipts_enabled`.
5. **Nonce-Bound Signed HTTP Receipts** (`--receipt-path`): sends a fresh 128-bit `X-Leptoskit-Nonce` and drives `ReceiptMachine` (`Initial -> HeadersParsed -> DigestVerified -> SignatureVerified -> RequestBound`) over RFC 9530 `Content-Digest` and RFC 9421 Ed25519 `Signature-Input`/`Signature`.
6. **Cloud Witness & Confidential Attestation (Levels 2–3)**: LeptosKit Cloud witnessed deployments serve edge-owned `/.well-known/leptoskit/cloud-attestation.json` (validated via `CloudVerificationMachine`); confidential deployments bind hardware TEE quotes to the TLS channel via `AttestedSessionMachine`.

### 5. Audit a local repository for obfuscation and tracking contradictions (`lk verify audit`)

```bash
lk verify audit . --json
lk verify audit . --fail-on-dubious
lk verify audit . --fail-on-warnings
```

`AuditMachine` checks:

1. **Capability vs. `Cargo.lock` cross-check (`capability_mismatch`)**: scans `Cargo.lock` for telemetry crates (`leptoskit_analytics`, `posthog*`, `sentry*`, `opentelemetry*`, `amplitude*`, `mixpanel*`, `segment*`, `google-analytics*`, `datadog*`, `newrelic*`, `plausible*`, `fathom*`). Linking any of them while declaring `tracking = "none"` immediately marks the verdict **`Dubious`**.
2. **Six anti-obfuscation rules** (always `strict` in `lk verify audit`; opt-in for `lk lint` via `[lint] auditability = "standard" | "strict"`):
   - `no_dynamic_eval`: `js_sys::eval`, `Function::new_*`, `.eval(...)`.
   - `no_opaque_inline_js`: `#[wasm_bindgen(inline_js = ...)]`, `RawHtml::trusted` containing `<script>` or `javascript:`.
   - `no_unpinned_external_assets`: remote `http://`/`https://` `<script>` or `.js`/`.wasm` URLs without `integrity=`.
   - `no_raw_env_secret`: direct `std::env::var` reads of secret-looking env vars outside `[verify.capabilities.secrets]` (prefer `leptoskit::secrets::Client::from_env`).
   - `no_response_cloaking`: branching on `User-Agent`, `X-Forwarded-For`, `Sec-CH-UA`, or `CF-Connecting-IP` with bot/crawler/verifier identifiers.
   - `no_opaque_build_script`: `build.rs` invoking network clients (`reqwest`, `ureq`, `TcpStream`, `curl`, `wget`) or opaque shells (`sh`, `bash`, `python`, `node`).
3. **Attack-surface inventory**: counts `unsafe` occurrences and lists all custom `build.rs` scripts for manual review.

### 6. Build reproducible native Wasm guests (`lk verify guest-build`) & Code Push provenance

```bash
lk verify guest-build \
  --repository https://github.com/owner/repo \
  --commit <40-hex-commit> \
  --builder-image docker.io/library/rust@sha256:<64-hex> \
  --package my_app_app \
  --out ./guest-release \
  --json
```

Optional flags: `--feature <NAME>` (repeatable), `--no-default-features`, `--rustflag <FLAG>` (repeatable), `--checkout <PATH>`, `--engine docker|podman`. Produces `guest-release/bundle/app.wasm` and `guest-release/guest-manifest.json` after verifying two offline container builds match byte for byte.

Pair with `[codepush.provenance]` in `leptoskit.toml`:

```toml
[native]
plugins = ["os", "crypto", "http"]
required-plugins = ["crypto", "http"]

[codepush]
enabled = true
server = "https://updates.example.com"
public_keys = ["<publisher-64-hex-ed25519-key>"]

[codepush.provenance]
repository = "https://github.com/owner/repo"
approvers = ["<reviewer1-64-hex-key>", "<reviewer2-64-hex-key>"]
threshold = 2
```

- **iOS & Android:** generated hosts enforce `[codepush.provenance]` source approvals before download and at every launch.
- **Linux, Windows & terminal desktop runners:** generated runners require `[codepush.provenance]` + `public_keys` whenever `codepush.enabled = true`, pin host provenance constants, and enforce `WasmHost::set_plugin_policy` strictly from `[native].plugins`. On Linux GTK 4, `leptoskit_gtk::verification` provides a host-owned verification bar outside the guest widget tree.
- **Browser extensions:** forbid code push; use `leptoskit_extension::verify::verify_origin_evidence` + `ExtensionVerificationBadge` to independently inspect remote origins.

## Wiring verifiable Axum routes, SRI, CSP, and signed receipts in Rust

Depend on `leptoskit = { version = "...", features = ["server", "codepush", "ssr"] }` (all `leptoskit_axum` helpers are re-exported under `leptoskit::server`, and all verification types/Ed25519 keys under `leptoskit::codepush`):

```rust
use std::collections::BTreeMap;

use leptoskit::codepush::ed25519_dalek::SigningKey;
use leptoskit::codepush::verify::{FrontendAssetEntry, FrontendAssetManifest};
use leptoskit::config::LeptoskitConfig;
use leptoskit::server::axum::{Router, middleware::from_fn_with_state};
use leptoskit::server::{
	ReceiptSigner, VerificationAssets, signed_receipts_middleware, strict_csp_layer,
	verification_router,
};
use leptoskit::web::ShellOptions;

fn build_verifiable_router(
	api_routes: Router,
	config: &LeptoskitConfig,
	signing_key: SigningKey,
	commit: &str,
	dist_assets: BTreeMap<String, Vec<u8>>,
) -> Result<(Router, ShellOptions), Box<dyn std::error::Error>> {
	let verify = config.verify.as_ref().ok_or("missing [verify]")?;
	let repo = verify.repository.as_deref().ok_or("missing [verify].repository")?;

	let mut entries = BTreeMap::new();
	let mut sri_digests = BTreeMap::new();
	for (path, bytes) in dist_assets {
		let entry = FrontendAssetEntry::from_bytes(&bytes, None);
		sri_digests.insert(path.clone(), entry.sri_sha384.clone());
		entries.insert(path, entry);
	}
	let asset_manifest = FrontendAssetManifest::new(entries);

	let verify_assets = VerificationAssets::new()
		.with_deployment_policy_file("deployment.json")?
		.with_assets_manifest(&asset_manifest)?
		.with_capabilities_from_config(&verify.capabilities, repo, commit)?;
	// Optional: `.with_transparency_json(json)` and `.with_cloud_attestation_json(json)`

	let app = Router::new()
		.merge(api_routes.layer(from_fn_with_state(
			ReceiptSigner::new(signing_key, commit),
			signed_receipts_middleware,
		)))
		.merge(verification_router(verify_assets))
		.layer(strict_csp_layer(&verify.capabilities, None)?);

	let shell = ShellOptions::from_env().integrity_map(sri_digests);
	Ok((app, shell))
}
```

- `strict_csp_layer(&verify.capabilities, None)` emits `font-src 'self' data:` and `img-src 'self' data:` automatically alongside `connect-src 'self' <egress...>`. Only pass `Some(&nonce)` when generating a fresh per-request nonce paired with `ShellOptions::csp_nonce(&nonce)` (never reuse one static nonce across requests).
- Mount `verification_router` and typed `leptoskit_rpc` routers **before** `.leptoskit_routes(...)` so `+not-found.rs` catch-alls never shadow them, and call `leptoskit::rpc::spec::export_if_requested()` at the top of `src/main.rs` so reviewers and CI can audit exact API input/output schemas.

## Manual agent audit checklist (beyond static lints)

When auditing an open-source codebase for a user, also inspect:

- **Every `build.rs` and custom `proc-macro` crate:** verify nothing generates hidden network calls, obfuscated string decoding (`base64`/`hex`/XOR assembled into URLs), or conditional backdoors.
- **Every outbound HTTP/WebSocket call:** compare browser origins against `[verify.capabilities].egress` / CSP `connect-src`, and server destinations against `[cloud.verify].egress_allowlist`.
- **Every `leptoskit-lint: allow(...)` suppression:** treat suppressions on any of the six auditability rules as high-priority review targets.
- **API input/output transparency:** inspect `lk rpc spec` and `capabilities.json` to confirm no undocumented telemetry fields or covert side-channels exist.

## Trust Score (`lk verify score` & `verify_trust_score`)

Use `lk verify score` (or the `verify_trust_score` MCP tool) to answer _"How trustworthy is an analysis of this codebase and its live deployment?"_ and _"What raises the Trust Score the most?"_:

```bash
# Offline codebase + config + route score with prioritized upgrade steps
lk verify score .

# Live verification + LeptosKit Cloud witness + CI score gate
lk verify score . \
  --origin https://app.example.com \
  --key <64-hex-deployment-public-key> \
  --repository https://github.com/owner/repo \
  --cloud-witness-key <64-hex-cloud-witness-key> \
  --transparency-key <64-hex-log-public-key> \
  --receipt-path /api/health \
  --state ~/.config/leptoskit/verify-app.json \
  --min-score 80 \
  --json

# Write a deployable /.well-known/leptoskit/trust-score.json (tagged authority: "self_reported")
lk verify score . --write-artifact trust-score.json
```

Optional CLI flags: repeatable `--key` (omitting reads `[verify].deployment_keys`), `--receipt-key <HEX>`, `--allow-http` + `--policy-origin https://...` for loopback testing, and `--min-score <0-100>` (exits non-zero below threshold — use `<= 70` for self-hosted CI since self-hosted caps at `74/100`, or `80` for LeptosKit Cloud `[cloud.verify]` apps which reach up to `92/100`).

### 4-pillar 100-point rubric (`TrustScoreMachine`)

- **Grades:** `A+` (95–100 + zero dubious + live RA-TLS), `A` (85–94), `B` (70–84), `C` (55–69), `D` (35–54), `F` (0–34).
- **Tiers:** `unverified` -> `auditable` -> `reproducible` -> `platform_witnessed` -> `hardware_attested` -> `end_to_end_enforced` (mapping directly onto `VerificationMachine`'s `level0_unverified`..`level4_enforced_client`).

| Pillar                                          | Max    | Scoring breakdown                                                                                                                                                                                                                                                                                                                                                |
| ----------------------------------------------- | ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **1. Codebase Auditability & Honesty**          | **25** | Clean `lk verify audit` (12), `[lint] markup = "builder"` + `auditability = "strict"` (5), `[verify.capabilities]` + documented secrets (5), committed `Cargo.lock` + bounded `build.rs`/`unsafe` (3)                                                                                                                                                            |
| **2. Verifiable Routes, Contracts & Hardening** | **25** | Mounted & live-verified `/.well-known/leptoskit/*` routes (8; 6 offline), RFC 9421 / RFC 9530 signed HTTP receipts (6; 4 offline), typed `leptoskit_rpc` + `export_if_requested()` schema export (5), SHA-384 SRI + strict CSP (6; 4 offline)                                                                                                                    |
| **3. Reproducible Supply Chain & Transparency** | **20** | Public GitHub repo (2), canonical origins (2), pinned keys (2), digest-pinned builder (2); reproducible build / `[codepush.provenance]` (3) + independent approvers (3); RFC 6962 Merkle transparency log (6; 4 offline)                                                                                                                                         |
| **4. Deployment & Runtime Attestation**         | **30** | Self-hosted signed policy caps at **4** (max total `74/100`, Grade `B`). **LeptosKit Cloud `[cloud.verify]`** earns up to **22** in `witnessed` mode (edge witness 12 [10 offline] + `require_reproducible` 4 + `egress_allowlist` 3 + `transparency_log` 3; max `92/100`, Grade `A`) and up to **30** in `confidential` TEE mode (+8 live RA-TLS; never mocked) |

### Anti-gaming invariants & deployable `trust-score.json`

- **Exact penalty IDs & caps (all set `dubious = true`):**
  - `capability_mismatch`: `-40`, score cap **25**, Grade **`F`**.
  - `response_cloaking` (triggered by `no_response_cloaking`): `-50`, score cap **15**, Grade **`F`**.
  - `anti_obfuscation_violations` (other critical anti-obfuscation findings): `-15` each (up to `-45`), score cap **45**, Grade **`D`**.
  - `live_verification_failed` (live verification or Cloud witness failure): `-50`, score cap **10**, Grade **`F`**.
  - `inflated_remote_score` (remote `trust-score.json` claims `> computed + 5`): `-10`, Grade cap **`D`** (no fixed numeric score cap beyond `-10`).
- **Three `authority` values & publishing `/.well-known/leptoskit/trust-score.json`:**
  - `authority: "independently_computed"` — emitted by `lk verify score` and `verify_trust_score`.
  - `authority: "self_reported"` — written by `--write-artifact` or served by self-hosted apps via `VerificationAssets::with_trust_score(&report)?` (`leptoskit::codepush::verify::TrustScoreReport`) / `.with_trust_score_file("trust-score.json")?`.
  - `authority: "platform_witnessed"` — served by LeptosKit Cloud's platform edge via `leptoskit_cloud::server::verify::CloudWitnessService::set_origin_trust_score` outside app control.
- **Independent recomputation:** `lk verify score --origin ...` never blindly trusts a remote `trust-score.json`; it recomputes locally and applies `inflated_remote_score` whenever the remote claim exceeds the recomputed score by more than 5 points.

## MCP tools for agents (`lk mcp serve` / `lk mcp http`)

<!-- {=mcpVerifyTools} -->

| Tool                       | CLI equivalent                  | What it does                                                                                                                                                      |
| -------------------------- | ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `verify_live_site`         | `lk verify live <origin>`       | Verifies a live origin end-to-end (DSSE policy, RFC 6962 transparency proofs, live asset SHA-256/SRI, HTML CSP/SRI, capabilities, signed HTTP receipts)           |
| `verify_deployment_policy` | `lk verify deployment`          | Authenticates a signed DSSE `deployment.json` against pinned Ed25519 public keys and returns the `VerificationMachine` report                                     |
| `audit_project_safety`     | `lk verify audit [path]`        | Runs `AuditMachine` over a local repository to detect `Cargo.lock` tracking contradictions, 6 anti-obfuscation violations, `build.rs` scripts, and `unsafe` usage |
| `verify_receipt`           | `lk verify live --receipt-path` | Verifies an RFC 9530 `Content-Digest` + RFC 9421 Ed25519 signed HTTP response receipt through `ReceiptMachine`                                                    |
| `verify_trust_score`       | `lk verify score [path]`        | Computes a deterministic 0–100 Trust Score across 4 pillars with anti-gaming caps, remote `trust-score.json` inflation detection, and prioritized upgrade steps   |

<!-- {/mcpVerifyTools} -->

Exact MCP tool input arguments:

- **`verify_live_site`**: `{ "origin": "https://...", "keys"?: ["<hex>"], "repository"?: "https://github.com/...", "policy_origin"?: "https://...", "transparency_key"?: "<hex>", "receipt_path"?: "/api/health", "allow_http"?: false }` (`required: ["origin"]`)
- **`verify_deployment_policy`**: `{ "policy_path": "deployment.json", "origin": "https://...", "keys": ["<hex>"], "repository"?: "https://github.com/..." }` (`required: ["policy_path", "origin", "keys"]`)
- **`audit_project_safety`**: `{ "path"?: "." }` (defaults to current working directory)
- **`verify_receipt`**: `{ "status": 200, "content_digest": "...", "release_id": "...", "request_digest": "...", "signature_input": "...", "signature": "...", "response_body": "...", "method": "GET", "target": "/api/health", "request_body"?: "", "nonce"?: "...", "keys": ["<hex>"] }` (`required: ["status", "content_digest", "release_id", "request_digest", "signature_input", "signature", "response_body", "method", "target", "keys"]`)
- **`verify_trust_score`**: `{ "path"?: ".", "origin"?: "https://...", "keys"?: ["<hex>"], "repository"?: "https://github.com/...", "policy_origin"?: "https://...", "transparency_key"?: "<hex>", "receipt_path"?: "/api/health", "cloud_witness_key"?: "<hex>", "allow_http"?: false }` (all fields optional; `path` defaults to current working directory)
