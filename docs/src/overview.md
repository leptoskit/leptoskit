# How leptoskit works

What leptoskit is for, how its pieces fit, and how an app ships and updates once it's built.

## What leptoskit is for

Most cross-platform toolkits make you choose: a web view everywhere, or a separate interface for each platform. Either way you still join up routing, data, sign-in, a database, notifications and deployment yourself. leptoskit puts the whole app in one Rust workspace, set up by one file, `leptoskit.toml`:

- **One interface, real native widgets:** you write each screen once as Rust components. The web gets HTML, and every other platform gets its own native controls, with no web view.
- **The backend beside it:** server functions, routing, a database with generated migrations, sign-in, notifications and background jobs, in the same workspace.
- **Made to work with coding agents:** builder code the compiler checks, a developer MCP server for live debugging and deploys, and docs an agent can read offline.
- **Two ways to ship:** deploy to LeptosKit Cloud with `lk deploy` ([an invite-only pilot](guide/41-leptoskit-cloud.md#join-the-pilot) for now), or run the app on your own Linux servers with `lk infra`.

[The crates](reference/crates.md) names the crate behind each part, and [Platforms](platforms/readme.md) says what each platform draws with and what it can't do yet.

leptoskit isn't built on Leptos, though its signals will look familiar. Its reactive core, `leptoskit_reactive`, has its own signals (`RwSignal`), memos and stores, which compile to a native guest as plain WebAssembly with no browser imports.

## How it compares

leptoskit sits between Rust's web frameworks and the cross-platform app toolkits. Each tool below is good at what it was made for; the table is about where they differ (checked December 2026).

| Toolkit      | You write                  | What draws an installed app     | Server code in the project   | Updates without a store release            |
| ------------ | -------------------------- | ------------------------------- | ---------------------------- | ------------------------------------------ |
| leptoskit    | Rust                       | The platform's own widgets      | Yes                          | Built in on iOS and Android                |
| Leptos       | Rust                       | No app of its own: web pages    | Yes                          | Web pages only                             |
| Dioxus       | Rust                       | A web view, or its own renderer | Yes                          | Not built in                               |
| Tauri        | A web framework, with Rust | The system's web view           | No: its Rust runs in the app | Not built in on phones                     |
| Flutter      | Dart                       | Its own renderer                | No                           | Through a separate service                 |
| React Native | JavaScript or TypeScript   | The platform's own widgets      | No                           | Through a separate service, such as Expo's |

In leptoskit the platform's own widgets are UIKit, AppKit, Android views, GTK 4 and Win32, its server code is server functions, the database and sign-in, and its updates without a store release are [code push](guide/05-code-push.md). Leptos and Dioxus have server functions too. Leptos makes web pages, which Tauri can wrap in a web view; Flutter's renderer draws every pixel itself.

The [benchmarks](benchmarks.md) measure the same app in leptoskit, React Native, Lynx and Flutter on one Android phone.

## How the pieces fit

The logo is the architecture. The ember boxes are layout: elements placed by the layout engine and committed as native widgets. The mint piece is the next version of your interface arriving over the air and dropping into place.

Twenty crates make up the toolkit, from the `leptoskit` crate your app depends on to the renderers, the runtime that runs your interface on a device, and the services behind sign-in, data and deploys. [The crates](reference/crates.md) lists what each one does.

## Shipping your app

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

See [LeptosKit Cloud](guide/41-leptoskit-cloud.md) for managed hosting or [Self-hosting a server](guide/24-deploying.md) for self-hosted infrastructure.

## Over-the-air updates

<!-- {=codePushOverview} -->

For internal iOS, Android, macOS, Windows, or Linux builds, or direct Android and desktop distributions, you can use signed code push releases to deliver UI and guest-logic updates without rebuilding the native shell. On desktop, code push supports seamless in-app hot refresh without restarting the process as well as `next-launch` and `force-restart` activation modes, plus automatic cleanup of old bundles. Run `lk native bundle` to compile the WebAssembly guest, `lk codepush release` to sign it (with optional compact `LKD2` binary deltas), and `lk codepush publish --cloud` (for LeptosKit Cloud) or `--endpoint`/`--bucket` (for S3/CDN) to upload it. The host verifies the signature and runtime requirements and rolls back a failed launch. Interpreting WebAssembly does not authorize downloaded code. Confirm that your distribution permits the update before publishing.

<!-- {/codePushOverview} -->

[Code push and desktop auto-updates](guide/05-code-push.md) covers Ed25519 keys, desktop in-app hot refresh, full native desktop auto-updates (`[updater]`), LeptosKit Cloud and self-hosted update servers, provenance approvals, rollback, and automatic cleanup of old versions.
