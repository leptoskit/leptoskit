# CI gate

Pull requests run the fast Linux checks in `.github/workflows/ci.yml` unconditionally, while heavy cross-platform, emulator, simulator, browser, native UI, HarmonyOS, and notifications workflows run only when the `monochange ci` gate asks for them.

## How the gate decides

Each of the five gated workflows (`ci.yml`, `main-verification.yml`, `native-ui.yml`, `harmonyos.yml`, and `notifications-native.yml`) starts with a `gate` job that runs `monochange/actions/ci` against the `[ci]` section of [`monochange.toml`](../../monochange.toml):

- **Always-on jobs (`always = true`)**: the five jobs in `ci.yml` (`fmt`, `lint`, `build`, `release-sdk-acceptance`, `release-project-acceptance`) use the fail-open expression so they still run if the gate errors, and the two release jobs keep their own release-PR guard.
- **Default-skip jobs (`default = "skip"`)**: every heavy job in the other four workflows uses the strict expression (`!cancelled() && needs.gate.result == 'success' && fromJSON(needs.gate.outputs.decisions)['<key>']`). On a pull request, a heavy job runs only when the changed files hit one of its root packages (or a transitive dependency derived from the Cargo workspace graph), one of its non-Cargo `paths`, a learned rule in `.monochange/ci-memory.json`, or a `[ci.run_everything]` path (`Cargo.lock`, `rust-toolchain.toml`, `.github/workflows/**`, `.github/actions/**`).
- **Ignored prose (`[ci.ignore]`)**: edits matching `**/*.md` or `docs/**` never trigger code jobs on their own.
- **Rigor and labels**: `[ci]` runs with `rigor = "strict"` and `model = "off"` (the gate's `id-token: write` permission is reserved for a future OIDC-authenticated model call). A `ci:rigor:<level>` label on a pull request can raise rigor for that run, never lower it.

## Why `main` runs everything and how `ci-verify` learns

`[ci.run_everything]` lists `main` in `branches` and `schedule` / `workflow_dispatch` in `events`, so every push to `main` (and nightly HarmonyOS / notifications runs) executes the full verification suite without skipping.

Even when a branch override forces every job to run on `main`, the `gate` job in `main-verification.yml` records the changed files and what the gate _would_ have decided without the override (`would_run`) in `.monochange/ci-memory.json`, and saves that ledger to the actions cache under the `-gate` key. After all heavy jobs finish on `main`, `ci-verify` restores that ledger, compares `would_run` against the actual job outcomes in `needs`, records any false negative as a learned rule so the same miss cannot repeat on future pull requests, and saves the updated ledger under the `-verified` key.

## Adding or changing a gated job

1. Pick a unique decision key in `[ci.jobs.<key>]` in [`monochange.toml`](../../monochange.toml). Use the GitHub job id in `ci.yml` and `main-verification.yml` (so `ci-verify` can match `needs` to decisions); use a workflow-prefixed key when job ids collide across workflows (for example `native-ui-macos` or `notifications-android`).
2. List only the job's root Cargo packages with the exact features the job builds (`"crate"` for `--all-features`, `{ name = "crate" }` for default features, and `default_features = false` for `--no-default-features`). Use `"*"` only when the job builds the entire workspace (such as `clippy.sh` or `linux-shards`).
3. List non-Cargo inputs the workspace graph does not own in `paths` (scripts the job executes, standalone workspaces like `examples/file_routes/**`, `examples/dev_client/**`, `devtools/**`, Dockerfiles, `.swiftlint.yml`, `setup/native-ui/**`, `setup/harmonyos/**`). Files inside a crate directory already belong to that crate.
4. Wire `needs: gate` and the matching `if:` expression onto the job in its workflow file, and add the job id to `ci-verify.needs` if it belongs to `main-verification.yml`.
5. Validate the configuration with `devenv shell lint:ci` (once devenv's `monochange` catches up with the action's schema).

## Local `lint:ci` limitation

`devenv shell lint:ci` runs `monochange ci check` across all five workflows. It is left out of `lint:all` and `lint:push` because no released monochange parses this `[ci]` table yet: 0.23.0 stops with `unknown field`, and so do the older versions that `devenv.lock`, `release.yml`, and `publish.yml` pin. Add it to both once those pins reach a release that does.

Until then every `monochange` command fails on this configuration, so `lint:releases` and the release rehearsal fail too. In the gate, `on-error: run-all` keeps the `always` jobs running and the default-skip jobs stay skipped.
