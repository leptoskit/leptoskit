# leptoskit_cloud

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_cloud"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_cloud"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_cloud.svg"></a>
  <a href="https://docs.rs/leptoskit_cloud"><img alt="docs.rs" src="https://docs.rs/leptoskit_cloud/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=cloudSummary} -->

Shared types, deterministic source archive, price estimator, authorization matrix, and control-plane backend for LeptosKit Cloud. Feature-free builds compile for `wasm32-unknown-unknown`; the `server` feature provides typed RPC routes, envelope-encrypted secrets, deployments, domains, managed Postgres records, metering, and both Stripe and Solana Subscriptions billing.

<!-- {/cloudSummary} -->

The CLI (`lk cloud`), the dashboard, the control plane, and the build and cluster workers all speak these types:

- `slug`: the validated names organisations, projects, and environments go by (`[a-z][a-z0-9-]{1,38}[a-z0-9]`, no `--`, a few words reserved), and `Slug::suggest`, which turns `"My Notes App"` into `my-notes-app`.
- `size`: process sizes (`xs` to `xl`) with their CPU and memory, replica scale (`min`, `max` up to 20), sleeping when idle, database sizes, backups, and regions. They are defined once, in `leptoskit_config::cloud`, because the `[cloud]` table parses them.
- `deployment`: a deployment's states and the one function that allows or refuses each transition, the stable code for why one failed (`build_failed`, `spend_cap_reached`, …), and where its source came from (an upload, a Git commit, a template, or a rollback).
- `archive`: the source archive. With the `archive` feature, `pack` turns a project into a deterministic gzip-compressed tar (Git's file list, or a walk that honours `.gitignore`, plus `.leptoskitignore`), refusing secret files, oversized files, and links that leave the project; `unpack` writes one into an empty directory, refusing anything that could land outside it, and runs no program.
- `pricing`: a price catalogue (plans and per-meter unit prices, which are the operator's data, never constants here), and the monthly estimate for a `[cloud]` table, in integer minor units with every assumption stated.
- `access`: the roles (`owner`, `admin`, `developer`, `billing`, `viewer`), the API token scopes, and the one table that turns either into a permission, with every operation's requirement.
- `account`, `tokens`, `projects`, `deployments`, `config`, `domains`, `databases`, `billing`, `publish`: the control plane's operations and their argument and result types. A client calls them by name over `POST /rpc/<operation>`.
- `tables`: the control plane's tables, with UUID v7 keys; with `server`, `MIGRATIONS` (SQLite), and with `postgres`, `POSTGRES_MIGRATIONS`.
- `server` (the `server` feature): the operations' bodies, who is calling (a session, the CLI's device-flow token, or an API token), authorisation, the audit log, envelope-encrypted secrets, live scale-update jobs, plan scale enforcement, metering, Stripe checkout/webhooks, sign-in, and `Control`, which builds the routes. `leptoskit_cloud_app` runs it as `leptoskit-cloud-control`.

Without features the crate has no server dependencies and builds for `wasm32-unknown-unknown`; `tests/dependencies.rs` keeps it that way.
