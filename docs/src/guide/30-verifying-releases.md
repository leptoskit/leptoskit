# Verifying a release

Anyone using your app has to trust that the code running it is the code you published. When your repository is public, leptoskit lets them check that for themselves.

You build your backend and web assets from a commit on GitHub with `leptoskit verify build` (or your native Wasm guest with `leptoskit verify guest-build`); anyone else runs `leptoskit verify reproduce` to fetch that commit, rebuild it, and compare the result byte for byte. You can also audit source code for obfuscation or undeclared tracking with `leptoskit verify audit`, score a project and its live deployment with `leptoskit verify score`, verify a live HTTPS origin with `leptoskit verify live`, and pair your deployment with **LeptosKit Cloud** platform-witnessed attestations (`[cloud.verify]`).

This page covers Linux backend executables, full-stack websites and APIs, native WebAssembly guests, and verifiable LeptosKit Cloud deployments. The CLI commands run on macOS and Linux (with `verify audit` also running on Windows); containerized builds and reproduction need Docker or Podman. Every check states explicitly what it proved and what remains a trust assumption—reproducible builds and audits never prove that a program is bug-free.

## Building a backend people can verify

Your repository must be public on GitHub, with `Cargo.lock` committed. Write a recipe naming the commit and how to build it:

```json
{
	"repository": "https://github.com/example/backend",
	"commit": "1234567890123456789012345678901234567890",
	"builder_image": "docker.io/library/rust@sha256:ed2c95ca377d6571b124b05e75e01207973ded639dce7d5542eb7bcd797e32aa",
	"target": "aarch64-unknown-linux-gnu",
	"package": "backend",
	"binary": "server",
	"features": [],
	"no_default_features": false,
	"rustflags": [],
	"infra": "deploy"
}
```

Use your own repository, the full 40-character commit ID, and your package and binary names. Every field except `infra` is required, including empty lists and `false`, so nothing is left to a default:

- `builder_image` is the container that compiles your code, pinned by its digest. The example is the official Rust 1.99.1 image. A tag such as `rust:latest` is refused, because it can point to a different compiler tomorrow. If your repository has a `rust-toolchain.toml`, the image must already contain that toolchain: nothing is downloaded while compiling.
- `target` is `x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu` (or their `-musl` variants), and must match your machine's processor, since the compiler runs natively in the container. Use an x86-64 machine for an x86-64 server.
- `features` and `no_default_features` are passed to Cargo as written. `rustflags` is the complete list of compiler flags: rustflags in your repository's Cargo configuration are not used.
- `infra` optionally names a directory in the commit, such as your deployment configuration, to publish alongside the source.

Then build:

```sh
leptoskit verify build \
  --recipe recipe.json \
  --secret DATABASE_URL --secret API_KEY \
  --out release
```

The command:

1. fetches the commit from your public repository without credentials (pass `--checkout <clone>` to read it from a local clone instead), and writes its exact files, executable bits included, to `release/bundle/source/`. Submodules and symbolic links are refused, so every source is in the commit;
2. downloads every dependency `Cargo.lock` names into `release/bundle/dependencies/`. This is the only step with network access, and your source is read-only during it;
3. compiles the binary twice in fresh containers with networking disabled, the source and dependencies read-only, and a fixed environment, then requires the two executables to be identical. A difference fails the build, because nobody else could reproduce it;
4. writes `release/inventory.json`, which pins every file in the bundle, and `release/provenance.json`, a standard [SLSA provenance](https://slsa.dev/spec/v1.0/provenance) statement naming the commit, builder image, lockfile, compiler version, and executable digest.

`--secret` records the names of the environment variables your server reads secrets from, in `bundle/secrets.json`; their values are never read. The command prints the executable's and the inventory's SHA-256. Publish the bundle and inventory with your release, and publish the inventory SHA-256 somewhere people can authenticate it, such as your release notes or a signed tag. The files themselves are not signed.

## Reproducing a release

Anyone with the bundle, its inventory, and the inventory SHA-256 from a source they trust can check the release:

```sh
leptoskit verify reproduce \
  --bundle release/bundle \
  --manifest release/inventory.json \
  --sha256 <trusted-inventory-sha256>
```

Each line of the output is one claim that held:

```text
bundle matches the pinned inventory (4238 entries)
source/ and infra/ are exactly https://github.com/example/backend at commit 1234567…
dependencies/ is exactly what source/Cargo.lock resolves to
artifacts/backend was rebuilt byte for byte from source/ and dependencies/ in docker.io/library/rust@sha256:…
Not verified: which executable a live server runs, or whether the code is safe.
```

The command fetches the commit from the repository named in the recipe, downloads the dependencies the lockfile names, and compiles the binary once with networking disabled. Any difference fails it and names the first file that differs: changed source, a modified dependency, or an executable that the published source does not produce.

`--checkout <clone>` compares the source with a local clone instead of fetching it, and says so in its output. `--offline` skips both network steps and only rebuilds the executable from the bundle's own files; the skipped claims are reported as not checked. Rebuilding needs a machine with the same processor architecture as the recipe's target.

## Proving which websites are yours

Your source is public, so anyone can deploy a copy of it, or copy your website, and claim to be you. A deployment policy says which origins serve your deployment and which releases they may run, signed with a key only you hold. A copy at another address fails the check, a forged policy fails the signature, and an old policy cannot replace a newer one.

Create a key once, and publish its public half in your repository, for example in your readme or `SECURITY.md`, so people get it from your code rather than from a website:

```sh
leptoskit verify keygen --out deployment.key
```

Keep `deployment.key` out of your repository. Write a policy listing every origin and the releases `verify build` produced. Format version `1` covers backend releases; version `2` adds `releases[].backend` (`descriptor_sha256`, `engine_image_id`); version `3` adds optional `releases[].frontend`, `releases[].capabilities_sha256`, `releases[].api_spec_sha256`, and top-level `transparency` log binding:

```json
{
	"format_version": 3,
	"kind": "leptoskit-deployment-policy",
	"repository": "https://github.com/example/app",
	"deployment": "production",
	"origins": ["https://example.com", "https://api.example.com"],
	"sequence": 1,
	"issued_at": 1793750400,
	"expires_at": 1796342400,
	"releases": [
		{
			"commit": "1234567890123456789012345678901234567890",
			"inventory_sha256": "<the inventory SHA-256 verify build printed>",
			"executable_sha256": "<the executable SHA-256 verify build printed>",
			"frontend": {
				"assets_root_sha256": "<FrontendAssetManifest::root_sha256()>",
				"manifest_sha256": "<FrontendAssetManifest::canonical_sha256()>",
				"asset_count": 4
			},
			"api_spec_sha256": "<optional SHA-256 of lk rpc spec JSON>",
			"capabilities_sha256": "<CapabilityManifest::canonical_sha256()>"
		}
	],
	"transparency": {
		"log_origin": "https://log.example.com",
		"tree_size": 1,
		"leaf_index": 0,
		"root_hash": "<64-hex RFC 6962 Merkle root>"
	}
}
```

Times are Unix seconds. Increase `sequence` every time you sign a new policy, and keep the expiry short, a month or so, so a policy you have replaced stops working on its own. Origins are written exactly as `https://host`, with a port only when it isn't 443. Sign it as a DSSE envelope and serve the result at `/.well-known/leptoskit/deployment.json` on every origin it lists:

```sh
leptoskit verify sign --policy policy.json --key deployment.key --out deployment.json
```

Anyone can then check an origin against the key from your repository:

```sh
leptoskit verify deployment \
  --origin https://example.com \
  --key <public key from the repository> \
  --repository https://github.com/example/app \
  --state example-production.json \
  --json
```

The check fetches the policy over HTTPS and refuses it unless your key signed it, it names that repository and origin, and it has not expired. `--state` remembers the newest policy seen, so a later check refuses an older or conflicting one. The output lists the approved releases with their inventory SHA-256, which is the authenticated digest `verify reproduce` needs.

A policy is your signed statement about what your origins serve. On its own, it does not prove what the server at an origin is actually running; for stronger server-side guarantees, pair it with LeptosKit Cloud verified deployments or confidential hardware below.

## Quick start: configure full-stack verification

Setting up keys, origins, capability declarations, and auditability rules by hand is repetitive. `leptoskit verify init` scaffolds `[verify]` and `[verify.capabilities]` in `leptoskit.toml` and writes a new Ed25519 signing key outside version control:

```sh
leptoskit verify init \
  --repository https://github.com/example/app \
  --origin https://example.com \
  --key-out ~/.config/leptoskit/app-deploy.key \
  --tracking none
```

Pass `--origin` more than once for multiple canonical HTTPS origins, `--deployment <name>` (default `"production"`), `--builder-image <image@sha256:...>` to pin a custom builder, and `--dry-run` to preview the generated TOML without writing `leptoskit.toml`.

A complete `[verify]` and `[lint]` setup in `leptoskit.toml` looks like this (see [Configuration](03-configuration.md#verify) for every key):

```toml
[verify]
repository = "https://github.com/example/app"
deployment = "production"
origins = ["https://example.com"]
deployment_keys = ["<64-hex-ed25519-public-key>"]
# Optional: independent rebuild reviewers and pinned images
# approvers = ["<64-hex-ed25519-public-key>"]
# threshold = 1
# builder_image = "docker.io/library/rust@sha256:<64-hex>"
# runtime_image = "<image>@sha256:<64-hex>"

[verify.transparency_log]
origin = "https://log.example.com"
public_key = "<64-hex-ed25519-public-key>"
required = true

[verify.capabilities]
# Allowed values: "none" | "first_party_consent" | "first_party" | "third_party"
tracking = "none"
# Canonical https://host[:port] origins the browser may contact (mapped to CSP connect-src)
egress = ["https://api.example.com"]
cookies = ["session"]
local_storage = []
sri = true
strict_csp = true
receipts = true

[verify.capabilities.secrets]
DATABASE_URL = "Primary Postgres database connection string"
STRIPE_KEY = "Server-side billing API key"

[lint]
markup = "builder"
auditability = "strict"
```

Across web, iOS, Android, macOS, Windows, Linux, the terminal, browser extensions, and experimental HarmonyOS, Meta Quest, and Wear OS / watchOS targets, `[verify.capabilities]` declares your tracking posture (`none`, `first_party_consent`, `first_party`, or `third_party`), browser egress origins, cookies, `localStorage` keys, and secret names with human-readable purposes so users and coding agents can check declared behavior against the source code.

## Serve well-known verification routes, SRI, CSP, and signed receipts

To let external verifiers inspect your live deployment, mount the well-known verification routes, strict CSP header, Subresource Integrity (`integrity="sha384-..."`), and optional RFC 9421 / RFC 9530 signed HTTP receipts in your Axum server (`leptoskit` with features `["server", "codepush", "ssr"]`). Call `leptoskit::rpc::spec::export_if_requested()` at the top of `main()` and mount `verification_router` before `.leptoskit_routes(...)` so catch-all routes never shadow `/.well-known/leptoskit/*`:

```rust,no_run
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

fn wire_verification(
	api_routes: Router,
	config: &LeptoskitConfig,
	signing_key: SigningKey,
	commit: &str,
	assets: BTreeMap<String, Vec<u8>>,
) -> Result<(Router, ShellOptions), Box<dyn std::error::Error>> {
	let verify = config.verify.as_ref().ok_or("missing [verify] in leptoskit.toml")?;
	let repository = verify.repository.as_deref().ok_or("missing [verify].repository")?;

	// Build FrontendAssetManifest and the matching SRI map for ShellOptions.
	let mut entries = BTreeMap::new();
	let mut sri_digests = BTreeMap::new();
	for (path, bytes) in assets {
		let entry = FrontendAssetEntry::from_bytes(&bytes, None);
		sri_digests.insert(path.clone(), entry.sri_sha384.clone());
		entries.insert(path, entry);
	}
	let asset_manifest = FrontendAssetManifest::new(entries);

	let verify_assets = VerificationAssets::new()
		.with_deployment_policy_file("deployment.json")?
		.with_assets_manifest(&asset_manifest)?
		.with_capabilities_from_config(&verify.capabilities, repository, commit)?;
	// Optional: chain `.with_transparency_json(json)`, `.with_cloud_attestation_json(json)`,
	// and `.with_trust_score_file("trust-score.json")?` (or `.with_trust_score(&report)?`).

	let signer = ReceiptSigner::new(signing_key, commit);
	let router = Router::new()
		.merge(api_routes.layer(from_fn_with_state(signer, signed_receipts_middleware)))
		.merge(verification_router(verify_assets))
		.layer(strict_csp_layer(&verify.capabilities, None)?);

	// Emit integrity="sha384-..." crossorigin="anonymous" on SSR CSS/JS/Wasm tags.
	let shell = ShellOptions::from_env().integrity_map(sri_digests);
	Ok((router, shell))
}
```

- `verification_router` serves every configured `/.well-known/leptoskit/{deployment,assets,capabilities,transparency,cloud-attestation,trust-score}.json` with `Content-Type: application/json`, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`. Chain `.with_trust_score(&report)?` (taking `leptoskit::codepush::verify::TrustScoreReport`) or `.with_trust_score_file("trust-score.json")?` to expose a `self_reported` Trust Score (always independently recomputed by external verifiers).
- `strict_csp_layer` locks `default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'`, `style-src 'self'`, `img-src 'self' data:`, `font-src 'self' data:`, `object-src 'none'`, `frame-ancestors 'none'`, and `connect-src 'self'` plus every origin in `[verify.capabilities].egress`. Keep server-only APIs (such as server-side Stripe calls) out of `[verify.capabilities].egress` if browsers do not call them directly; on LeptosKit Cloud, restrict server-side outbound IPs separately with `[cloud.verify].egress_allowlist`.
- Pass `None` as the nonce argument to `strict_csp_layer` when your app emits no inline scripts (the recommended default). If your app requires per-request inline nonces, generate a fresh nonce per HTTP response and pair `leptoskit::server::strict_csp_from_capabilities(&verify.capabilities, Some(&nonce))` with `ShellOptions::csp_nonce(&nonce)` rather than reusing one static nonce at startup.

## Check a live website and audit its source

A reviewer or coding agent needs one command to inspect what a live site serves and one command to check whether the public repository hides behavior behind opaque code.

To verify a live web deployment's signed policy, transparency log proofs, frontend asset bytes, capability manifest, HTML CSP/SRI posture, and optional nonce-bound signed HTTP receipts:

```sh
leptoskit verify live https://example.com \
  --key <64-hex-ed25519-public-key> \
  --repository https://github.com/example/app \
  --state ~/.config/leptoskit/example-live.json \
  --transparency-key <64-hex-log-public-key> \
  --receipt-path /api/health \
  --json
```

Notice the target origin is a **positional argument** (not `--origin`). Omit `--key` inside a project checkout to read `[verify].deployment_keys` from `leptoskit.toml`. Optional flags include `--receipt-key <HEX>` (when API receipts use a different key than `--key`), `--allow-http` and `--policy-origin <https://...>` for local loopback testing, and `--json` for machine-readable output.

`leptoskit verify live` runs on macOS and Linux against any HTTPS web deployment serving `/.well-known/leptoskit/*`. It fails closed on expired policies, sequence rollback, split-view transparency checkpoints, hash mismatches between fetched frontend assets and the signed manifest, or invalid HTTP receipts. On an ordinary browser session, SRI hashes and strict CSP help detect altered scripts, while an installed browser extension built with `leptoskit_extension::verify::verify_origin_evidence` can inspect origin evidence independently; ordinary browser sessions still trust the browser itself.

To check a public repository for capability contradictions (such as linking analytics crates while claiming `tracking = "none"`) and patterns that obscure auditing — `eval`, opaque inline JS, unpinned external scripts, raw secret env reads, response cloaking, or networked `build.rs` scripts — run:

```sh
leptoskit verify audit . --json
leptoskit verify audit . --fail-on-dubious
```

`verify audit` runs locally on macOS, Linux, and Windows (path defaults to `.`), evaluates all six anti-obfuscation rules at `strict` level (see [Linting](23-linting.md#verification--anti-obfuscation-rules)), and reports a verdict of `Clean`, `Warnings`, or `Dubious` with a score out of 100. Pass `--fail-on-dubious` or `--fail-on-warnings` in CI. A passing audit does not prove the code is bug-free; it flags constructs that prevent reviewers or agents from inspecting what the app does.

Coding agents connected to `lk mcp serve` or `lk mcp http` can run the same checks directly via the `verify_live_site`, `verify_deployment_policy`, `audit_project_safety`, `verify_receipt`, and `verify_trust_score` MCP tools.

## Reproducible native Wasm guest builds

Desktop and mobile apps run your UI inside a Wasm guest. To build a deterministic `wasm32-unknown-unknown` guest inside an offline digest-pinned container — so independent reviewers can match the exact `.wasm` bytes before running `leptoskit codepush approve` — run:

```sh
leptoskit verify guest-build \
  --repository https://github.com/example/app \
  --commit 1234567890123456789012345678901234567890 \
  --builder-image docker.io/library/rust@sha256:ed2c95ca377d6571b124b05e75e01207973ded639dce7d5542eb7bcd797e32aa \
  --package my_app_app \
  --out guest-release \
  --json
```

Optional flags: `--feature <NAME>` (repeatable), `--no-default-features`, `--rustflag <FLAG>` (repeatable), `--checkout <PATH>` (read the commit from a local clone), and `--engine docker|podman`.

`verify guest-build` runs on macOS and Linux with Docker or Podman. It exports the Git commit cleanly (refusing symlinks and submodules), vendors dependencies from `Cargo.lock`, compiles `wasm32-unknown-unknown` twice with `--network none`, requires identical bytes across both builds, and writes `guest-release/bundle/app.wasm` and `guest-release/guest-manifest.json`.

How host enforcement works across platforms:

- **iOS & Android:** Generated hosts enforce `[codepush.provenance]` independent source approvals before downloading and on every launch (see [Code Push](05-code-push.md#requiring-source-approvals)).
- **Linux, Windows & terminal desktop runners:** Generated Rust desktop runners accept `codepush.enabled = true` **only** when `[codepush.provenance]` and `codepush.public_keys` are configured; they pin the host provenance constants and enforce `WasmHost::set_plugin_policy` strictly from the plugins allowed in `[native].plugins` (blocking any undeclared plugin across guest reloads). On Linux GTK 4, `leptoskit_gtk::verification` renders a host-owned verification bar outside the guest UI tree. Automatic background OTA downloads remain mobile-only for now.
- **macOS:** Generated AppKit hosts do not run automatic code push checks or host-owned verification chrome yet.
- **Web & browser extensions:** Code push is disabled on web and forbidden on browser extensions (extension stores prohibit remote executable updates). Extensions can independently inspect remote origin evidence via `leptoskit_extension::verify`.
- **HarmonyOS, Meta Quest & Wear OS / watchOS (experimental):** Share the typed capability model; host-enforced provenance chrome is not implemented on these experimental targets yet.

## Verifiable deployments on LeptosKit Cloud (recommended)

> **Not active yet:** LeptosKit Cloud accepts these settings but a deploy ignores them. It applies no egress allowlist, signs no witness attestation, and serves nothing under `/.well-known/leptoskit/` for your app, so don't rely on them for protection. `lk verify score` still gives points for the settings in `leptoskit.toml`, which makes the score of a Cloud app too high for now. The rest of this section describes what they will do.

When you deploy to [LeptosKit Cloud](41-leptoskit-cloud.md#verifiable-deployments-recommended), the platform itself can witness what it built and deployed rather than relying only on self-reported app metadata. Enabling `[cloud.verify]` is **opt-in (`enabled = false` by default)** and is the **expected and recommended production setup** for open-source and high-trust apps on LeptosKit Cloud:

```toml
[cloud]
project = "my-app"
region = "eu-central"

[cloud.verify]
enabled = true
mode = "witnessed" # "standard" | "witnessed" | "confidential"
repository = "https://github.com/example/app"
require_reproducible = true
egress_allowlist = ["203.0.113.0/24"]
transparency_log = true
```

With `[cloud.verify]` enabled in `"witnessed"` mode:

- The cloud build worker builds directly from your public `repository`, enforces deterministic double-build checks when `require_reproducible = true`, and signs an in-toto SLSA v1 provenance statement plus a platform witness attestation tying the commit to the deployed image digest and frontend manifest.
- The cloud edge serves `/.well-known/leptoskit/cloud-attestation.json`, `/.well-known/leptoskit/trust-score.json` (tagged `authority: "platform_witnessed"`), and RFC 6962 Merkle transparency proofs independently of your application code (so app code cannot forge or silence the witness).
- The cluster runtime enforces your public CIDR `egress_allowlist` via Kubernetes `NetworkPolicy` (separate from browser `[verify.capabilities].egress` HTTPS origins) and pins pod admission to exact attested image digests.

Platform-witnessed mode raises trust from the app publisher to the LeptosKit Cloud operator. To remove trust in the cloud host operator as well, `mode = "confidential"` targets hardware-isolated TEE nodes (AMD SEV-SNP, Intel TDX, or Contrast) with TCP TLS pass-through (`IngressRouteTCP`), interactive `exec` admission blocks, and hardware-rooted Remote Attestation TLS (RA-TLS) session verification. Hardware-attested confidential clusters require TEE-capable nodes and are not active on standard shared clusters until provisioned on verified hardware.

## Trust Score: measuring how trustworthy an analysis is

People and AI agents reviewing a project want two concrete answers: _"How trustworthy is an analysis of this codebase and its live deployment?"_ and _"What exact changes raise that score the most?"_

`leptoskit verify score` (and the `verify_trust_score` MCP tool) drives a deterministic, fail-closed `TrustScoreMachine` across four pillars totaling **100 points**, outputting a letter grade (`A+` 95–100, `A` 85–94, `B` 70–84, `C` 55–69, `D` 35–54, `F` 0–34), a trust tier (`unverified`, `auditable`, `reproducible`, `platform_witnessed`, `hardware_attested`, or `end_to_end_enforced`), an `authority` tag (`independently_computed`, `platform_witnessed`, or `self_reported`), explicit verified vs. unverified boundaries, and prioritized upgrade steps sorted by point gain:

```sh
# Score a local codebase and print prioritized upgrade recommendations
leptoskit verify score .

# Score a project AND verify its live deployment + LeptosKit Cloud witness
leptoskit verify score . \
  --origin https://example.com \
  --key <64-hex-deployment-public-key> \
  --repository https://github.com/example/app \
  --cloud-witness-key <64-hex-cloud-witness-key> \
  --transparency-key <64-hex-log-public-key> \
  --receipt-path /api/health \
  --state ~/.config/leptoskit/example-live.json \
  --min-score 80 \
  --json

# Write a deployable trust-score.json artifact (tagged authority: "self_reported")
leptoskit verify score . --write-artifact trust-score.json
```

`verify score` runs locally on macOS, Linux, and Windows against any LeptosKit or Rust repository (path defaults to `.`) and optionally probes a live HTTPS origin (`--origin`). `--key` is repeatable and optional inside a checkout (defaults to `[verify].deployment_keys`); also supports `--receipt-key <HEX>`, `--allow-http`, and `--policy-origin https://...` for local loopback testing. `--min-score <0-100>` exits non-zero if the computed score is below the threshold (use `--min-score 70` for self-hosted CI since self-hosted caps at `74/100`, or `--min-score 80` for LeptosKit Cloud `[cloud.verify]` apps which reach up to `92/100` in `witnessed` mode).

### How the 100-point rubric works

| Pillar                                          | Max    | What earns points                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| ----------------------------------------------- | ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **1. Codebase Auditability & Honesty**          | **25** | Clean `lk verify audit` (12), `[lint] markup = "builder"` + `auditability = "strict"` (5), declared `[verify.capabilities]` & documented secrets (5), committed `Cargo.lock` with bounded `build.rs` / `unsafe` surface (3)                                                                                                                                                                                                                                |
| **2. Verifiable Routes, Contracts & Hardening** | **25** | Mounted & live-verified `/.well-known/leptoskit/*` routes (8; 6 offline), RFC 9421 / RFC 9530 signed HTTP receipts (6; 4 offline), typed `leptoskit_rpc` routes + `export_if_requested()` schema export (5), Subresource Integrity (SHA-384) + strict CSP (6; 4 offline)                                                                                                                                                                                   |
| **3. Reproducible Supply Chain & Transparency** | **20** | Canonical public GitHub repo (2), origins (2), pinned Ed25519 keys (2), digest-pinned builder image (2); reproducible build / `[codepush.provenance]` (3) + independent approvers (3); RFC 6962 append-only transparency log (6; 4 offline)                                                                                                                                                                                                                |
| **4. Deployment & Runtime Attestation**         | **30** | Self-hosted signed policy earns at most **4** (host operator can swap binaries; max total `74/100` Grade `B`). **LeptosKit Cloud `[cloud.verify]`** earns up to **22** in `witnessed` mode (edge witness 12 [10 offline] + `require_reproducible` 4 + `egress_allowlist` 3 + `transparency_log` 3; max total `92/100` Grade `A`) and up to **30** in `confidential` TEE mode (+8 when live hardware RA-TLS succeeds; hardware attestation is never mocked) |

Notice the two largest levers for increasing your score:

1. **Deploy on LeptosKit Cloud with `[cloud.verify]`** — adds up to **+22 points** in `witnessed` mode (or **+30** on confidential TEE hardware), because an independent platform edge witnesses the source archive, build provenance, image digest, and egress policy outside your application code.
2. **Wire verifiable routes** — mounting `verification_router`, attaching `signed_receipts_middleware`, exporting typed `leptoskit_rpc` contracts, and enforcing SRI + `strict_csp_layer` adds up to **+25 points**.

### Anti-gaming caps and published `trust-score.json`

A Trust Score is designed so a deceptive project cannot earn a high grade simply by adding config boilerplate:

- **`capability_mismatch`** (telemetry crates in `Cargo.lock` contradicting `tracking = "none"`): `-40` points, score capped at **25**, Grade capped at **`F`**, `dubious = true`.
- **`response_cloaking`** (`no_response_cloaking` audit rule triggered): `-50` points, score capped at **15**, Grade capped at **`F`**, `dubious = true`.
- **`anti_obfuscation_violations`** (other critical anti-obfuscation findings): `-15` per finding (up to `-45`), score capped at **45**, Grade capped at **`D`**, `dubious = true`.
- **`live_verification_failed`** (live verification or Cloud witness failure): `-50` points, score capped at **10**, Grade capped at **`F`**, `dubious = true`.
- **`inflated_remote_score`** (remote `trust-score.json` claims `> computed + 5`): `-10` points, no fixed numeric score cap beyond the deduction, Grade capped at **`D`**, `dubious = true`.
- **Three `authority` values:** `lk verify score` and `verify_trust_score` emit `authority: "independently_computed"`. Apps publishing `/.well-known/leptoskit/trust-score.json` via `VerificationAssets::with_trust_score(&report)?` (`leptoskit::codepush::verify::TrustScoreReport`) or `--write-artifact` always tag `authority: "self_reported"`. LeptosKit Cloud's edge serves `authority: "platform_witnessed"` outside app control. External verifiers **never trust a remote `trust-score.json` blindly** — they independently recompute the score and trigger `inflated_remote_score` if the remote file overstates it by more than 5 points.
- **`A+` (95–100)** strictly requires zero dubious flags **and** verified live hardware RA-TLS.

## Checking a backend bundle

`leptoskit verify check` is the first step of `reproduce` on its own: it needs no container or network. Before comparing or reviewing a backend release, check that its source files, dependency sources, build declaration, infrastructure definitions and executable match the inventory you trust:

```sh
leptoskit verify check \
  --bundle ./backend-bundle \
  --manifest ./backend-inventory.json \
  --sha256 <trusted-inventory-sha256>
```

This is an offline file check for a prepared backend bundle, not a connection to a running backend. It applies to backend artifacts used by any client platform. A website profile also checks its inventoried browser files, but this command does not reproduce those files or verify a native client. Unix file permission bits are compared when available; checking an inventory carrying Unix permissions requires a host and extraction method that preserve those permissions.

Obtain the expected SHA-256 from independently authenticated release evidence or a previously trusted record. A checksum supplied alongside an untrusted download cannot establish who produced it. A successful check means the local files match that inventory; it does not prove that the executable was built from the included sources, that dependencies are complete, that a server runs it, or that its code is safe.

### Preparing an inventory by hand

`verify build` writes the bundle and its inventory for you. To inventory a backend built some other way, prepare a directory containing only public materials:

```text
backend-bundle/
  source/
    Cargo.toml
    Cargo.lock
    src/main.rs
  dependencies/
  infra/
  artifacts/
    backend
  build.json
  secrets.json
```

Include the complete application source in `source/`, dependency sources in `dependencies/`, infrastructure definitions in `infra/`, and the built backend executable at `artifacts/backend`. The dependency and infrastructure directories must exist, even when empty. Include other build inputs and runtime libraries under their relevant directories; the checker inventories the supplied files but does not discover missing inputs or run Cargo.

`build.json` declares the intended recipe. All fields below are required, including empty lists and `false`:

```json
{
	"repository": "https://github.com/example/backend",
	"commit": "1234567890123456789012345678901234567890",
	"builder_image": "registry.example/builder@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
	"target": "x86_64-unknown-linux-gnu",
	"package": "backend",
	"binary": "backend",
	"features": [],
	"no_default_features": false,
	"rustflags": []
}
```

Replace the illustrative repository, full commit ID and builder digest with your release's values. `record` and `check` validate the declaration's format but do not contact the repository or builder, execute this recipe, or confirm that it produced the executable; `reproduce` does. Unknown recipe fields are rejected.

`secrets.json` contains names only:

```json
["DATABASE_URL", "API_KEY"]
```

Use `[]` when the backend needs no secrets. Do not include assignments or secret values. The command does not read your environment or collect working-tree files, but it cannot identify secrets hardcoded in files you supply.

Create the inventory outside the bundle:

```sh
leptoskit verify record \
  --bundle ./backend-bundle \
  --out ./backend-inventory.json
```

The command prints the inventory's SHA-256 and refuses to overwrite an existing inventory. It records file paths, lengths, hashes, Unix file permissions where supported, and directory entries. Missing, changed and extra entries—including empty directories—fail a later check. Symbolic links and special files are rejected. The backend-only inventory does not check directory permissions, ownership, timestamps, ACLs or extended attributes. The website profile additionally requires fixed file and directory modes. Use an extracted directory that is not being modified while checking it.

The inventory is unsigned. Authenticate it separately before others rely on it. Both commands state explicitly that build provenance and the live deployment were not verified.

## Require independent approval for a backend release

For a server-only app or a supported full-stack website, an operator can require reviewers to approve the complete backend image descriptor before deployment. Each reviewer checks the reproduced source, executable, image configuration, schema and RPC evidence, then signs the exact descriptor file:

```sh
lk verify keygen --out reviewer.key
lk verify approve-backend --descriptor descriptor.json --key reviewer.key --out approval.json
```

Get reviewers' public keys independently of the publisher. In the operator's managed `infra/<deployment-name>/` directory, install `backend-trust.json`:

```json
{
	"format_version": 1,
	"repository": "https://github.com/example/backend",
	"deployment": "production",
	"publisher": "<publisher public key in hex>",
	"approvers": ["<reviewer public key in hex>"],
	"threshold": 1,
	"deployment_keys": ["<deployment public key in hex>"]
}
```

The publisher cannot count as an independent reviewer. Prepare `backend-authorization.json` with `format_version: 1`, `descriptor` containing the exact descriptor text as a JSON string, `approvals` containing the approval objects, and `deployment_policy` set to an empty string. Keep the original descriptor bytes, including whitespace.

The deployment signer uses the existing `lk verify sign` command with a version 2 policy. Each release includes the existing commit, inventory and executable hashes plus a `backend` object containing `descriptor_sha256` and `engine_image_id` from that descriptor. Install the resulting signed envelope as `backend-deployment.json`. The operator then deploys with the existing descriptor and independent pin flags.

Once trust is configured, missing approvals cannot fall back to an unsigned deployment. Reuse, rollback and recovery recheck the signatures and the current policy. To restore an older image, issue a newer policy that explicitly authorizes its descriptor and image; preserve `backend-policy-state.json` so older or conflicting policies remain rejected. Protect these operator files from the release publisher.

This path targets managed Linux backend containers. Website releases require the explicit production profile below. Application service releases remain unsupported. Approval does not prove code safety, RPC compatibility, or which executable is running on a server; runtime attestation is absent.

### Keep installed clients compatible during a release

For managed Linux backends and supported websites, retain the published RPC spec used by each client version you still support. During verified packaging, compare those contracts with the spec exported by the reproduced executable:

```sh
lk infra build-verified \
  --bundle release/bundle --manifest release/inventory.json --sha256 "$INVENTORY_PIN" \
  --runtime-image "$RUNTIME_IMAGE_AT_DIGEST" --runtime-config-sha256 "$RUNTIME_CONFIG_PIN" \
  --tag registry.example/backend:next --service backend-production \
  --rpc-baseline published-rpc.json --rpc-baseline-sha256 "$RPC_BASELINE_PIN" \
  --out descriptor.json
```

Set `--service` to the destination’s exact `infra.name`. Kamal requires that image label; verified packaging includes it in the pinned image configuration. Package separately for different managed names, even when the executable is identical.

Obtain each baseline pin from your own release records or another authenticated source. Repeat both baseline flags in matching order for up to eight supported contracts. Each spec may be at most 16 MiB. Baseline files are read and pinned before the build begins. A comparison failure stops descriptor creation. Without a baseline, compatibility remains `not_checked`; `--no-rpc` cannot be combined with baselines.

The version 3 descriptor retains the exact candidate and baseline spec bytes and identifies the structural comparison algorithm. Approvals and the deployment policy bind that complete descriptor. Readers recompute the comparison from its contents when approving or consuming it, including reuse, rollback, and recovery.

To enforce the client window independently of the publisher, use version 2 of the operator's `backend-trust.json` and list the required baseline hashes:

```json
{
	"format_version": 2,
	"repository": "https://github.com/example/backend",
	"deployment": "production",
	"publisher": "<publisher public key in hex>",
	"approvers": ["<reviewer public key in hex>"],
	"threshold": 1,
	"deployment_keys": ["<deployment public key in hex>"],
	"rpc_contracts": ["<authenticated published RPC spec SHA-256>"]
}
```

Every listed contract must appear in the checked descriptor. A publisher's empty or different baseline cannot replace this operator requirement. Descriptors without checked RPC contracts (`not_checked`, `not_applicable`, or missing contract entries) fail this policy. Rollback also uses the current client window and its recorded descriptor; if a release lacks a required baseline, reproduce that source with the current baselines and issue new evidence, approvals, and deployment policy for a fresh release tag. Recorded tags and their evidence cannot be overwritten.

This uses the conservative declaration comparison described in [Checking compatibility](13-sharing-the-rpc.md#checking-compatibility). It covers HTTP and live wire shapes for clients on any platform. It does not prove unchanged handler behavior, authorization, runtime protocol implementations, database rollout compatibility, or native host support. Schema changes may need a separately named endpoint while older clients remain supported.

## Reproduce a website and its backend together

To check that the JavaScript, Wasm, CSS and public files in your image match your source release, add a website profile to the build recipe before running `lk verify build`:

```json
{
	"profile": "leptoskit-web-v1",
	"config_sha256": "<SHA-256 of the committed leptoskit.toml>",
	"toolchain_sha256": "<SHA-256 of the ordered builder version report>",
	"output_name": "my_app"
}
```

This object is the recipe's `website` field. Keep the other recipe fields, use empty `features` and `rustflags` and `no_default_features: false`, and configure those settings in `leptoskit.toml`. The backend package and binary must equal `app.name`; `output_name` is the client library stem used in `pkg/my_app.js`. Select a digest-pinned builder containing Rust, the `wasm32-unknown-unknown` target, `leptoskit` and `wasm-opt`. The version report is the exact stdout of `rustc -vV`, `cargo -V`, `leptoskit --version`, and `wasm-opt --version`, concatenated in that order in the builder using your source's toolchain.

This profile targets full-stack SSR or CSR websites with a Linux GNU backend on x86_64 or aarch64. It uses the ordinary production web build, including configured Wasm optimization, compression and static assets. The pinned CLI also handles the default split setting and any generated chunks. Explicit plugins, localization, islands and static generation are not supported in this profile. Application services are also unsupported. Native platform outputs are not built or verified by this command.

Build and reproduce with the same commands as the backend example. Both clean builds must produce identical backend bytes and identical website paths, modes and file contents. Packaging copies these checked files to `/app/backend` and `/app/dist`, then checks the files extracted from the image. Website files must have mode 0644 and directories mode 0755; links are rejected. Keep generated `dist`, `target`, `.leptoskit`, `web/pkg` and `public/pkg` directories out of the source commit.

The website descriptor includes the complete asset tree, configuration and builder inputs. Independent approvals and the deployment policy bind that entire descriptor and image. Missing website evidence blocks a verified release, including rollback or recovery. A hand-written inventory still proves only file integrity; supplied assets are never called reproduced until the source build has actually been repeated and compared. These checks do not certify API compatibility or attest what a running server executes.

## Check a graph build before using its files

When one project builds several frontends or services, check that the files you received are exactly the files recorded by its build. From the graph project directory, use the digest supplied through your trusted review or build channel:

```sh
lk verify graph \
  --bundle .leptoskit/graph/builds/build-EXAMPLE \
  --sha256 "$RECEIPT_SHA256"
```

This command runs on macOS and Linux and checks the receipt against the current project configuration. It checks complete file membership, contents and permissions, recipes, host placement, readiness declarations and any declared toolchain image pin. It does not execute the supplied application. The checksum delivered inside an unknown receipt is not an independent digest: replacing both files and their checksum must not change what you trust.

To prepare just the docs files for a later packaging step, create an output parent and select that unit:

```sh
mkdir -p checked-builds
lk verify graph \
  --bundle .leptoskit/graph/builds/build-EXAMPLE \
  --sha256 "$RECEIPT_SHA256" \
  --unit frontends.docs \
  --out checked-builds
```

The result names a new owner-only staging directory. Other units are not copied or restarted, and the original receipt's exact manifest remains attached. Inputs are checked again during copying; a failed check leaves no successful staging child. Readiness dependencies remain declarations that a deployment must check against the running services.

These graph receipts come from ordinary local builds. Checking or staging them does not reproduce their source, approve a release, establish the executable's target platform or deploy it. Graph activation and its release-approval integration remain unavailable; the backend and website reproduction workflows above retain their separate requirements. Windows cannot perform these exact Unix file-mode checks.

To catch a macOS executable or the wrong CPU architecture before preparing a Linux release, add an explicit format check:

```sh
lk verify graph \
  --bundle .leptoskit/graph/builds/build-EXAMPLE \
  --sha256 "$RECEIPT_SHA256" \
  --linux-architecture x86_64
```

Use `aarch64` for an ARM64 Linux host. This inspection runs on macOS or Linux without executing the supplied application or its loader. It checks selected executables for supported ELF headers, architecture, file-backed entry points, and bounded program headers. It reports the requested interpreter and shared libraries. It rejects executable stacks, writable executable segments, and embedded library search paths. Static frontend assets need no executable format check.

Produce compatible graph artifacts by running `lk build` from the same project on the intended Linux architecture, then transfer the complete receipt and obtain its digest through your trusted build channel. Packaging must consume those bytes rather than rebuild the executable. This is an ordinary build, not source reproduction. Format inspection does not prove that the target host has compatible libraries, that the program will start, or that its readiness endpoint works; those remain separate deployment checks.

## Release a static frontend to Linux

Use a static release to update documentation without installing or restarting your compiler service. Targets need Linux, systemd, `jq`, `curl`, `openssl`, and an existing dedicated `leptoskit-edge` user and group. The operator command runs on Unix. Select static units explicitly:

```sh
lk infra release plan --unit frontends.docs --version docs-20261108 \
  --bundle /absolute/docs-bundle --sha256 "$GRAPH_RECEIPT_SHA256" \
  --trust /absolute/host-trust.json --trust-sha256 "$HOST_TRUST_SHA256" \
  --caddy /absolute/caddy-linux --caddy-sha256 "$CADDY_SHA256" \
  --plan /absolute/docs-release.json
```

Obtain digests independently of the bundle. The command checks typed infrastructure outputs and generated edge files; it does not provision hosts. Replace `plan` with `apply` and repeat the arguments to install and activate. Use `status` to inspect current pointers and journals; status does not claim public route health.

The independently maintained host trust file has this shape:

```json
{
	"hosts": {
		"web": {
			"ipv4": "203.0.113.10",
			"port": 22,
			"host_key": "ssh-ed25519 BASE64_PUBLIC_HOST_KEY",
			"identity": "/absolute/private-ssh-key",
			"architecture": "x86_64",
			"prerequisites": {
				"/etc/leptoskit/my-app/tls/docs.example.com.crt": "INDEPENDENT_CERTIFICATE_SHA256"
			},
			"tunnel": null
		}
	}
}
```

Replace example values with independently checked pins and the applied address. SSH uses the explicit root identity and strict host-key checking. Keep that identity private. Caddy runs under the dedicated account. Install certificates and matching private keys at generated paths, readable by that account. Pin each public certificate in `prerequisites`; private key contents never belong in receipts.

Tunnel ingress needs an already active cloudflared service. Set `tunnel` to an object with `unit`, `fragment` (absolute systemd unit file), and `sha256`; pin its configured input under `/etc/leptoskit/` in `prerequisites`. The release checks files and service activity but does not create the tunnel or establish external reachability. HTTPS origins retain TLS, with no HTTP fallback.

Installation uses `/var/lib/leptoskit/<infra.name>/units/<unit>/releases/<version>` and atomic `current` pointers. The supplied Caddy and exact generated configuration are installed and checked. Selected routes must serve candidate index bytes before promotion and active bytes afterward. Existing shared edge configuration must match; changes need a separate migration. Unselected service files, processes and history remain untouched. Restarting the edge can briefly interrupt requests.

For rollback, use `rollback` with the earlier release's original arguments, bundle and saved plan. Current configuration, provider bindings, host trust and runtime inputs must still pass. Retrying the same checked apply after an interrupted promotion restores previous pointers before trying again. Hosts commit separately: inspect every selected host after a transport failure.

This initial transport accepts 64 MiB per host including Caddy. Selected SSR/service units and readiness dependencies without a runtime observer fail before installation. Declaring unselected services does not block a static release. `--policy strict` fails because operator-directed deployment is not independent graph approval, source reproduction or runtime attestation.

For an SSR frontend, use an application that consumes the toolkit's `LEPTOS_SITE_ADDR` binding. A service uses `LEPTOSKIT_SERVICE_ADDR`; a plain Axum server must explicitly read that address when binding its listener. Setting `PORT` alone does not establish either contract. Executable graph releases are still unavailable: a declared address and a successful health response alone do not establish safe activation or rollback.
