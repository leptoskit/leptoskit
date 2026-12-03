# Releasing the Solana Kit adapter

`solana_kit_leptoskit` keeps its crates.io name and releases in lockstep with the LeptosKit `release` group in `monochange.toml`. Its manifest inherits `version.workspace = true`, is declared in `[workspace.dependencies]`, and depends on the published Solana Kit crates from crates.io (`solana_kit_native` 0.2.2+ ships `android/AndroidWalletPlatform.kt`, `android/AssociationUri.kt`, and `android/ForegroundActivity.kt`). Keep `default-features = false` on `solana_kit_client`, `solana_kit_native`, and `solana_kit_browser` so the SDK's `arbitrary-precision` feature stays off the shared `serde_json` dependency.

## One-time 0.4.0 backfill

LeptosKit `v0.4.0` was already tagged and published before `solana_kit_leptoskit` joined the release group. Do not modify or re-tag `v0.4.0`. Instead, ship `solana_kit_leptoskit` 0.4.0 once from a reviewed commit on `main` using the dispatch-only backfill mode in `.github/workflows/publish.yml`:

1. Confirm `solana_kit_leptoskit` has `leptoskit/leptoskit`, workflow `publish.yml`, and environment `publisher` enrolled as a crates.io trusted publisher (the backfill publish job uses OIDC only and has no token fallback).
2. Rehearse first by dispatching `publish.yml` on `main` with `tag: v0.4.0`, `adapter_backfill_revision: <40-char commit SHA on main>`, and `dry_run: true`. `adapter-backfill-rehearsal` validates the revision's `main`/`v0.4.0` ancestry, packages and builds `solana_kit_leptoskit` against crates.io only, verifies the `.crate` manifest, resolved lockfile, and Android metadata/sources, and skips all full-release jobs.
3. Publish by running the same dispatch with `dry_run: false`. `publish-adapter-backfill` re-packages with `--no-verify`, confirms the archive SHA-256 matches the rehearsed archive, publishes via crates.io trusted publishing, and verifies the sparse index checksum matches.

From the next lockstep release (0.5.0+) onward, `solana_kit_leptoskit` ships with the normal release flow and the two backfill jobs in `.github/workflows/publish.yml` can be removed.
