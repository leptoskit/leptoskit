# Shared LeptosKit overview and cloud blocks

Edit these blocks, then run `devenv shell docs:update` (or `mdt update`).
Keep relative file links outside these blocks so consumers in `readme.md`,
`docs/src/`, and `skills/` all keep valid links.

<!-- {@leptoskitOverview} -->
leptoskit is a full-stack Rust toolkit for taking an app from a single codebase to every screen and to production:

- **One UI, real native widgets:** describe screens once as a tree of components (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …) styled with built-in Tailwind. On the web it renders to the DOM with SSR, CSR, or islands; on macOS, iOS, Android, Linux, Windows, the terminal, browser extensions, and experimental HarmonyOS it renders native controls with no web view and built-in signed WebAssembly over-the-air updates.
- **Full-stack by default:** typed server functions (`leptoskit_rpc`), file-based routing, cached queries, Rust-struct SQLite or Postgres schemas and migrations (`leptoskit_db`), passkey/OAuth sign-in and OIDC IdP (`leptoskit_auth`, `leptoskit_idp`), background jobs, real-time updates, and native device plugins live beside the UI in one workspace configured by `leptoskit.toml`.
- **Built for AI agents:** compiler-checked builder syntax by default (`[lint] markup = "builder"`), first-class app MCP servers (`leptoskit::mcp` and portable provider plugins), a built-in CLI MCP server (`lk mcp`) for live DevTools inspection and cloud deploys, safe runtime generative UI (`leptoskit_agent_ui`), verifiable releases (`leptoskit verify`), a first-party skill, and `llms.txt` docs.
- **Two clear ways to ship:** deploy straight from `leptoskit.toml` to **LeptosKit Cloud** (`lk cloud launch` / `lk deploy`), or self-host on your own Linux VMs with **OpenTofu + Kamal** (`lk infra`).
<!-- {/leptoskitOverview} -->

<!-- {@deploymentTracks} -->
| Track | Best for | Primary commands | What it manages |
| --- | --- | --- | --- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`) | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy` | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental) |

`lk console` is the legacy operator-enrolled deployment dashboard and agent API; new projects should pick either **LeptosKit Cloud** (`lk cloud`) or **Self-hosted** (`lk infra`).
<!-- {/deploymentTracks} -->

<!-- {@cloudQuickstart} -->
```sh
# 1. Create a cloud-ready app (add --web-only to skip mobile/desktop runners)
lk new notes --cloud --auth --web-only
cd notes

# 2. Set your operator's control-plane URL and approve the device code
export LEPTOSKIT_CLOUD_URL=https://cloud.example.com
lk cloud login

# 3. Create and link the project, then ship the first release
lk cloud launch

# 4. Ship subsequent changes, check readiness, and stream logs
lk deploy
lk cloud status
lk cloud logs --follow
```
<!-- {/cloudQuickstart} -->

<!-- {@cloudLimits} -->
- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is still gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility has been exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.
<!-- {/cloudLimits} -->
