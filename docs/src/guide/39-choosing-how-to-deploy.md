# Choosing how to deploy

A leptoskit app's server and web app ship one of two ways. Both read the same `leptoskit.toml` and release with `lk deploy`, so an app can start on one and move to the other later.

<!-- {=deploymentTracks} -->

| Track                         | Best for                                                                               | Primary commands                                                                     | What it manages                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **LeptosKit Cloud** (managed) | Shipping fast with zero infrastructure boilerplate, including from AI agents           | `lk cloud login`, `lk cloud launch`, `lk deploy`, `lk cloud status`, `lk cloud logs` | Source archiving, OCI builds, rolling releases, scale-to-zero, managed Postgres, secrets vault, custom domains, notifications hub, and usage metering from `[cloud]` in `leptoskit.toml` |
| **Self-hosted** (`lk infra`)  | Running on your own Hetzner, DigitalOcean, or Linux servers with full provider control | `lk infra generate`, `lk infra plan`, `lk infra apply`, `lk deploy`                  | OpenTofu VMs/networks/Cloudflare tunnels, Kamal app + Postgres containers, and encrypted Restic backups (`infra.mode = "graph"` is experimental)                                         |

<!-- {/deploymentTracks} -->

## LeptosKit Cloud

Choose Cloud to skip the servers: one command builds the app, provisions managed Postgres when `[db]` is set, and serves it over HTTPS, and an AI agent can deploy it through `lk mcp`. Cloud is an invite-only pilot for now. [LeptosKit Cloud](41-leptoskit-cloud.md) has the quickstart and how to join.

## Servers you own

Choose self-hosting for full control of the provider, the region and the bill: `lk infra` provisions Hetzner, DigitalOcean or other Linux hosts with OpenTofu and runs the app and Postgres with Kamal. [Self-hosting a server](24-deploying.md) walks through it. To run the app on a platform you already use (Docker Compose, Fly.io, Kubernetes, systemd), [export its deployment files](deploying/export.md) instead.

## Native apps

The tracks above serve the server and the web app. Installed apps reach people through the stores and your own downloads: [Signing a release](24-signing.md), [Publishing to the stores](24-publishing.md), and [code push](05-code-push.md) for interface updates without a store release.
