# Shared LeptosKit overview and cloud blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).
Keep relative file links outside these blocks so consumers in `readme.md`,
`docs/src/`, and `skills/` all keep valid links.

<!-- {@leptoskitOverview} -->
leptoskit is a full-stack Rust toolkit for taking an app from one codebase to every screen and to production:

- **One UI, real native widgets:** describe screens once as a tree of typed Rust builders (`View`, `Text`, `Button`, `TextInput`, `ScrollView`, …) styled with built-in Tailwind. On the web, `leptoskit_web` renders directly to the DOM with SSR, CSR, hydration, or partial-hydration islands; on macOS (AppKit), iOS (UIKit), Android, Linux (GTK 4), Windows (Win32), the terminal, browser extensions, and experimental HarmonyOS, Meta Quest, Wear OS, and watchOS it renders real native controls with no web view and built-in signed WebAssembly over-the-air updates.
- **Full-stack by default:** typed RPC queries, mutations, channels, and binary `LKW v1` wire transport (`leptoskit_rpc`, `leptoskit_wire`), file-based routing, cached queries, Rust-struct SQLite and Postgres schemas and SQL migrations (`leptoskit_db`), passkeys/OAuth/OIDC IdP (`leptoskit_auth`, `leptoskit_idp`), durable notifications and transactional HTML email (`leptoskit_notifications`, `leptoskit_email`), background jobs, real-time live queries, product analytics (`leptoskit_analytics`), and 95+ native device plugins live in one workspace configured by `leptoskit.toml`.
- **Built for AI agents:** compiler-checked builder syntax (`[lint] markup = "builder"`), first-class app MCP servers (`leptoskit::mcp` with OAuth 2.1, scoped PATs, MRTR confirmations, MCP Apps, and 10 provider plugins), a built-in CLI developer MCP server (`lk mcp serve` / `lk mcp http`) for live DevTools, reactive-graph forensics, offline crash replay, control of any app on simulators, emulators, phones, desktops, and websites (`lk device`), and cloud deploys, safe runtime generative UI (`leptoskit_agent_ui`), offline-embedded `lk skill` docs, and `llms.txt` documentation.
- **Two clear ways to ship:** deploy straight from `leptoskit.toml` to **LeptosKit Cloud** (`lk cloud launch` / `lk deploy`), or self-host on your own Linux VMs with **OpenTofu + Kamal** (`lk infra`).
<!-- {/leptoskitOverview} -->

<!-- {@deploymentTracks} -->
| Track | Best for | Primary commands | What it manages |
| --- | --- | --- | --- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`) | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy` | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental) |
<!-- {/deploymentTracks} -->

<!-- {@cloudQuickstart} -->
> [!NOTE] LeptosKit Cloud is an invite-only pilot. `lk cloud login` needs no URL: commands use the hosted control plane at `https://cloud.leptoskit.dev` unless `--url`, `LEPTOSKIT_CLOUD_URL`, or `[cloud].url` (in that order) names a self-hosted one.

```sh
# 1. Create a cloud-ready app (add --web-only to skip mobile/desktop runners)
lk new notes --cloud --auth --web-only
cd notes

# 2. Approve the device code (no URL is needed for the hosted cloud)
lk cloud login

# 3. Create and link the project, then ship the first release
lk cloud launch

# 4. Ship subsequent changes, verify the newest deployment, check readiness, and stream logs
lk deploy
lk cloud deployments
lk cloud status
lk cloud logs --follow
```

> `lk cloud link <slug>` only writes `[cloud]` in `leptoskit.toml`; it does not install CI or enable automatic deploy.
<!-- {/cloudQuickstart} -->

<!-- {@cloudCommands} -->
| Command | What it does |
| --- | --- |
| `lk cloud login` / `logout` / `whoami` | Authenticate with the control plane (device code) and inspect current identity and organizations |
| `lk cloud launch` | Create, link, preview cost, and ship the first deployment in one step |
| `lk cloud project ...` / `lk cloud link <slug>` | Manage projects or bind `leptoskit.toml` to an existing cloud project |
| `lk deploy` / `lk cloud deploy` / `status` / `logs --follow` | Ship a release, inspect readiness/URL/metrics, and stream runtime logs |
| `lk cloud deployments` / `rollback` / `cancel` | List recent deployments, roll back to an earlier one, or stop one that is still queued or building |
| `lk cloud env ...` | Manage production and preview environments (`create`, `update`, `wake`, `list`, `delete`) |
| `lk cloud preview ...` | Run each pull request's version of the app at its own address (`setup`, `deploy`, `remove`) |
| `lk cloud var ...` / `lk cloud secret ...` | Manage plaintext environment variables and envelope-encrypted secrets (`set --from-env`, `list`, `unset`) |
| `lk cloud domain ...` | Bind custom domains (`add`, `verify`, `list`, `remove`) with automated TLS |
| `lk cloud db ...` | Inspect managed Postgres and run on-demand backups or restores (`show`, `backups`, `backup`, `restore`) |
| `lk cloud notifications` / `notifications test` / `notifications apple-key ...` / `lk cloud users ...` | Inspect hosted notifications, send a test to your own devices, keep one Apple push key for all your apps, and manage hosted app users |
| `lk cloud test ...` | Configure per-environment Test & Seeding MCP, mint environment-bound test tokens, and print MCP client config |
| `lk cloud publish` / `lk cloud publications` | Build and upload store artifacts on a remote build worker using environment secrets |
| `lk cloud billing ...` / `lk cloud usage` / `lk cloud estimate` | Preview plan cost, inspect monthly usage, and manage Stripe or Solana Subscriptions billing |
| `lk cloud invite redeem <code>` / `lk cloud waitlist join` | Redeem an operator invite code or join an invite-only cloud's waitlist |
| `lk cloud token ...` / `lk cloud org ...` / `lk cloud open` | Create scoped CI tokens, manage organizations, or open the live HTTPS URL in a browser |
<!-- {/cloudCommands} -->

<!-- {@cloudLimits} -->
- **Live cluster validation:** end-to-end provisioning on live Hetzner, Cloudflare, S3/R2, and Stripe accounts is gated on operator acceptance runs (live gVisor isolation, sleep/wake traffic, live cluster backups, and Stripe checkout verification); Solana Subscriptions RPC compatibility is exercised against live Solana devnet, while mainnet production collections await operator launch.
- The Solana collector needs an operator-configured conversion between catalogue currency and token mint. It collects the catalogue base and any enabled metered usage within the signed period allowance.
- Shared Postgres supports on-demand backups and restores when the worker has a backup store. Dedicated sizes `s`, `m`, and `l` run in the environment namespace on clusters with CloudNativePG. Keep idle hibernation disabled for workloads with dedicated Postgres or SQLite volumes because hibernation removes that namespace.
- **Object storage & store publishing:** `[cloud.storage.buckets.<name>]` schema validation and static web-asset offloading are in place, while automatic per-bucket provisioning and live macOS App Store worker pools are still in progress.
- **Automatic Git deploys:** not built. The deploy API accepts uploaded source archives (Git and starter sources answer `source_unavailable`), so a push or merge does not deploy by itself; release CI must be a repository workflow that runs `lk cloud deploy`. `lk cloud link` only writes `[cloud]` in `leptoskit.toml`.
<!-- {/cloudLimits} -->
