# Contributing to leptoskit

This file is for people working on leptoskit itself. The [public docs](https://leptoskit.dev/docs/) are for people building apps with it, so repository workflows, CI details, and maintenance steps live here and in [`docs/agents/`](docs/agents/readme.md) instead. Coding agents should also read [`AGENTS.md`](AGENTS.md).

## Development environment

[`devenv`](https://devenv.sh/) provides the local development environment: the pinned Rust toolchain, the wasm tools, the browser drivers, and the full local lint. GitHub Actions installs that same toolchain itself and does not enter a devenv shell.

```bash
devenv shell install:all   # pinned tools and locked dependencies
devenv shell test:all      # nextest plus doctests
devenv shell lint:all      # clippy on every target, monostyle, leptoskit lint, leptoskit format, dprint, monochange, cargo-deny
devenv shell fix:all       # autofix everything fixable
```

A Cursor cloud agent prepares the same shell with `.cursor/install.sh`: single-user Nix (flakes and `nix-command` on), devenv on `PATH` for login and non-login shells, and the public devenv and nix-community binary caches so the shell is substituted instead of built from source. The script is safe to run again. It then runs `devenv shell -- true` and `install:all`. macOS, iOS, Windows, Android emulators, and the HarmonyOS device SDK are not part of that Linux VM. Pull requests do not run those journeys either.

| Script                 | What it does                                                                               |
| ---------------------- | ------------------------------------------------------------------------------------------ |
| `lint:clippy`          | clippy on this machine's target, failing on any warning, cargo's own included.             |
| `lint:clippy:wasm`     | clippy for the browser and guest code, which only compiles for wasm.                       |
| `lint:monostyle`       | Holds the tree to Monostyle's 80 readability and complexity floor and `devenv.nix` to 100. |
| `test:sdk`             | Runs all generated clients against the live server; missing toolchains fail.               |
| `test:projects`        | Runs generated DB, auth and universal apps; missing tools or journeys fail.                |
| `test:browser`         | Runs the `leptoskit_testing_library` suite in Chrome.                                      |
| `test:mutants`         | Names the changes to this branch's code that no test notices (below).                      |
| `coverage:all`         | Workspace coverage, held to the coverage gate (below).                                     |
| `docs:build`           | Builds the docs site into `docs/dist`.                                                     |
| `docs:serve`           | Serves the docs site on port 4400, rebuilt and reloaded on edits.                          |
| `schema:update`        | Regenerates the public configuration schemas from the Rust types.                          |
| `schema:check`         | Fails when the committed schemas drift from the Rust types.                                |
| `ios_sim_run`          | Runs the platform probe on the iOS simulator.                                              |
| `android_emulator_run` | Runs the platform probe on an Android device or emulator.                                  |
| `test:harmonyos`       | Checks HarmonyOS render mutations and widget state without an SDK.                         |
| `bench:build`          | Benchmarks cached and incremental web builds with `hyperfine`.                             |
| `benchmark:docs`       | Reruns the comparison benchmarks and regenerates the docs tables.                          |
| `security:zizmor`      | Audits the GitHub Actions workflows and composite actions offline.                         |

Git hooks are installed by devenv. The pre-commit hook scans staged changes for secrets and formats the workspace with `fix:format`; the pre-push hook scans the commits actually being pushed for secrets, checks formatting of the files they change, and blocks Monostyle readability drops against each commit's merge-base with `origin/main` (skipping with a message when that merge-base is unavailable). For new branches it queries the actual push URL instead of local tracking refs. CI checks pull request merges against `HEAD^1` and runs the heavier checks on every pull request. `devenv shell lint:push` runs the full local lint and test suite by hand.

Editor settings live in `setup/editors`. Run `setup:vscode` or `setup:helix` to copy them into place.

Depend on a local checkout from a generated app with `--sdk-path`: `leptoskit new my_app --sdk-path /path/to/leptoskit`. The plugin generator takes `--bridge-path /path/to/crates/leptoskit_bridge` for the same purpose.

## Generated client acceptance

`devenv shell test:sdk` runs TypeScript under Deno and Node, Python, Dart, Go, Rust, and the generated CLI against a real local live server. The clients exercise subscriptions, patches, read-your-writes, reconnect, mutation deduplication, and channels. The development environment supplies each language's toolchain; missing tools or an empty test selection fail. The tests run serially, and the generated Rust consumers use a separate cache configurable with `LEPTOSKIT_SDK_TARGET_DIR`.

Publication runs this command on the validated release commit, before uploading artifacts or publishing crates. Every publication build checks out that same validated commit SHA. Pull requests do not. `test:all` includes it locally. These tests install generated packages and their dependencies, so they require registry access. They validate the SDK/server journey; native host transport, generated application, and provider recovery tests remain separate checks.

## Generated application acceptance

`devenv shell test:projects` requires all three generated-app journeys: database notes, authenticated notes, and the universal counter. They build fresh apps against the checked-out toolkit, exercise schema and RPC exports, run the real local servers, and load compiled native Wasm in the headless host. The database journey also runs its generated TypeScript client under Node, including reconnect after a server restart. The universal journey checks browser output, native platform overrides, and that server dependencies stay out of Wasm.

The command requires Node 22 or newer, `cargo-nextest`, Binaryen, Python 3 with SQLite, and the active toolchain's `wasm32-unknown-unknown` standard library. It sets `LEPTOSKIT_REQUIRE_SDK_TOOLCHAINS=1`, so a missing Node executable cannot silently skip client behavior. Each exact test selector must match independently. The journeys run serially; `CARGO_BUILD_JOBS` controls compilation, and the DB/auth apps share `LEPTOSKIT_E2E_TARGET_DIR` while the universal app owns its temporary build directory. A generated cache that resolves to the parent Cargo target is rejected to avoid a nested build waiting on its own lock.

The database journey finishes by removing its RPC schema-pack declaration. It checks that accidental removal and a wrong pack name leave migrations, schema and rows unchanged, then explicitly removes the pack and verifies that the app's notes survive. Its SQLite observer opens the existing database read-only and fails if it is missing.

Publication checks out the validated release SHA and requires success before any artifact upload or crate publication, including validation during a dry run. Pull requests do not run the journeys. `test:all` includes them locally. These are compiled application and headless host checks; they do not establish browser UI, device SDK, simulator, physical device, or provider deployment acceptance.

## Coverage

GitHub Actions does not collect coverage. Measure it locally with `devenv shell coverage:all` when you need the floor. The historical CI shape, kept here so the local gate is still understandable, measured four platforms with `-C instrument-coverage`:

- the `coverage` CI matrix runs the Linux suite once across two jobs: `workspace` runs the unit and integration tests, the GTK widget suite under Xvfb, the doc tests, and the portable widget journey through `leptoskit test run`; `applications` runs the CLI's ignored wasm end-to-end tests, generated Linux and terminal app builds, opencode's browser and terminal builds, the islands release build, and the file-routes Linux build (the CLI those drive is instrumented; the wasm32 builds it starts are not);
- the browser job runs the Chrome suites (`coverage:browser`: leptoskit_testing_library, the web adapter, and browser storage) with the pinned nightly that wasm-bindgen-test coverage needs;
- the iOS widget job runs the UIKit verifier (`verify_simulator --coverage`) on a simulator; separate jobs run generated application journeys and the code push milestone, and the coverage gate waits for all three;
- the Android job runs the Android verifier (`verify_device --coverage`) on an emulator.

The `coverage gate` job merges both Linux reports with the browser, iOS, and Android reports, so a line is covered when any platform ran it. [`setup/coverage_gate`](setup/coverage_gate) then holds the merged result to two rules, and the job summary shows the per-package table and every uncovered changed line:

- **Workspace floor.** Line coverage of the workspace sources, including the example apps (test code, benchmarks, and the example targets inside crates excluded), may not drop below the value in `setup/coverage_gate/floor.txt`. When a change raises coverage, ratchet the floor up to the merged total: download the run's `coverage-*` artifacts (one per Linux leg of the `coverage` job, plus `coverage-browser`, `coverage-ios`, and `coverage-android`), run `cargo run -p coverage_gate -- --floor setup/coverage_gate/floor.txt --write-floor` with one `--lcov` per report, and commit the result. (The Linux reports name files by absolute path; rewrite their `SF:/home/runner/work/leptoskit/leptoskit/` prefix to your checkout first.)
- **Patch coverage.** At least 90% of the instrumented lines a pull request adds must run under test. A stacked pull request is measured against the layer below it.

`leptoskit_use` is held to 100% separately, natively (`coverage:use`) and in the browser (`coverage:use:browser`).

The Windows and macOS desktop suites, the Firefox runs, and the other iOS and Android steps (the platform probe, the widget journey, the generated app tests, and code push) are not instrumented: their failures fail CI, but their coverage is not counted, so code that only compiles for Windows or macOS shows up in the job summary as changed files without a coverage record.

## Mutation testing

Coverage shows which lines run, not whether a test would notice a mistake in them. `devenv shell -- test:mutants` changes this branch's code a little at a time, such as `<` for `<=`, and names the changes that no test notices. Give it `package <name>` for a whole package.

GitHub does the same for the lines that a pull request changes under `crates/`. The report is in the run's summary, with a warning beside each line, and doesn't fail the check. Every Saturday it tests all the code of the core packages. [docs/agents/mutation-testing.md](docs/agents/mutation-testing.md) says what to do with the result and what is left out.

## Snapshot tests

Integration tests that generate output, such as scaffolded projects, help text, error messages, and code push manifests, capture it with [insta](https://insta.rs). A change to anything the CLI generates shows up as a diff in a committed `.snap` file instead of passing silently. The projects those tests run against live in `crates/leptoskit_cli/tests/fixtures`, and the snapshots in `crates/leptoskit_cli/tests/snapshots`.

Plain `cargo test` fails on a missing or changed snapshot, so CI cannot pass with an unreviewed output change. When a change is intentional, record and accept it:

```bash
cargo insta test --accept   # or: INSTA_UPDATE=always cargo test --package leptoskit_cli
cargo insta review          # walk the diffs and accept each one
```

Snapshots are reviewed like code: a diff in a `.snap` file is the reviewable record of what the CLI generates.

## Images

Don't commit images. Host them and link the URL from the Markdown: upload to the public Backblaze `leptoskit` bucket, or attach the file to a GitHub issue or pull request (`gh pr comment --attach <file>`) and link the returned `https://github.com/user-attachments/…` URL. `lint:images` (part of `lint:all` and CI) fails when a tracked file has an image or video extension that is not in [`.github/allowed-images.txt`](.github/allowed-images.txt), which holds only fixtures, brand vectors, and toolchain scaffolding. The commands and the URL check are in [docs/agents/images.md](docs/agents/images.md).

## The docs site

The public site lives in [`docs/`](docs): the book in `docs/src`, and the binary that builds it in `docs/site` (built on [`leptoskit_docs`](crates/leptoskit_docs)).

```bash
devenv shell docs:serve   # port 4400, rebuilt and reloaded on every edit
devenv shell docs:build   # docs/dist, as it is published
```

The `docs` workflow builds the site on every pull request, so a broken link fails the check, and publishes it to GitHub Pages from `main`.

The site is for people using leptoskit. Keep repository workflows, CI job descriptions, `devenv` commands, links to test files, and design investigations out of it; they belong in this file or in [`docs/agents/`](docs/agents/readme.md). The [docs authoring rules](docs/agents/docs-site.md) cover the strict build: closed tags, `.md` links, local addresses as inline code, and dprint's indentation trap.

## Configuration schema

The JSON Schema for `leptoskit.toml` is generated from the Rust configuration types in `leptoskit_config`. Generate and check the assets from the repository root:

```sh
devenv shell schema:update
devenv shell schema:check
devenv shell docs:build
```

Do not edit generated JSON by hand. `schema:check` runs in local lint, `lint:push`, and CI. Tests validate real project configurations against the schema, and the docs workflow verifies that the built site contains the exact committed schema bytes.

When configuration types in `leptoskit_config` change, run `devenv shell schema:update` and verify with `devenv shell schema:check`. When bumping `SCHEMA_VERSION` for a future major schema version:

1. Increment `SCHEMA_VERSION` in `leptoskit_config`. The version constraint and pinned editor URL derive from it.
2. Run `schema:update`. It updates both latest aliases and writes the current major's versioned asset without removing older published majors.
3. Add the new major URL to the [schema reference](docs/src/reference/schemas.md) and update schema tests to cover the new asset.

## Benchmarks

The [benchmarks page](docs/src/benchmarks.md) publishes two kinds of numbers:

- **Against itself, on every pull request.** The `performance` workflow (`.github/workflows/performance.yml`) measures base and head side by side in alternating rounds on one runner. Fast-lane suites (`verify`, `rpc`, `reactive-query`) post the sticky **`Leptoskit Performance Report`** PR comment within minutes; rendering/device suites (`linux`, `web`, `android`, `ios`) update that same sticky comment when finished. Regressions against [`benchmarks/policy.json`](benchmarks/policy.json) are surfaced prominently in a red `> [!CAUTION]` banner and job annotations as **advisory** (merge is not blocked unless `LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true`), while correctness _gates_ fail CI unless `LEPTOSKIT_ALLOW_BENCH_REGRESSIONS=true`. See [`docs/agents/performance.md`](docs/agents/performance.md) for local commands.
- **Against the competition, on demand.** The tables on the page are static reference data, regenerated with `devenv shell -- benchmark:docs`, never on every PR. The methodology lives in [`benchmarks/README.md`](benchmarks/README.md).

The native table has a column for every `benchmarks/results/native-<platform>.json` present. `benchmark:native` measures the host, and `benchmark:native:ios` runs on the booted iOS simulator. The `device comparison` workflow (`workflow_dispatch`) runs both the simulator and an Android emulator and uploads the JSON to commit. The pull-request comment also carries this section, measured on the CI host for base and head. `benchmark:size` regenerates the app-size table. `cargo bench -p leptoskit_fmt` runs the formatter benchmarks quoted in the formatting guide.

## Platform validation

[`docs/agents/platform-validation.md`](docs/agents/platform-validation.md) describes the platform probe, the native fixtures, and what each CI job runs on each platform. [`docs/agents/harmonyos.md`](docs/agents/harmonyos.md) covers the HarmonyOS SDK checks and CI.

## Releases

Releases go through [monochange](https://crates.io/crates/monochange) changesets:

1. A feature branch carries a changeset: `monochange run change --package leptoskit --bump patch --reason "..."`.
2. Every pull request runs `release pr (simulated)`. It performs the same validation, release planning, lockfile refreshes, and formatting as the release job, but commits and opens nothing, so a broken release preparation fails on the change that caused it.
3. The `release` workflow keeps one release pull request open that summarises the pending changesets. The monochange GitHub App writes the verified release commit and opens the pull request as the monochange bot, so the release PR runs its own workflows without a personal access token. Merging it cuts the release.
4. The merge pushes the tag, drafts the GitHub release, and dispatches the `publish` workflow. That workflow publishes every crate to crates.io in dependency order.

A release that adds a crate needs one step by hand first, because crates.io only lets a person create one. The release pull request's `every crate is registered` check fails until it's done and prints the two commands to run.

Every published crate releases together as one version group under a single tag.

## Shared documentation

Crate summaries in `.templates/crates.t.md` feed both each crate's README and its opening Rust doc comment. `.templates/native-hosts.t.md` owns the limits of generated native hosts; `.templates/badges.t.md` reads the MSRV from `Cargo.toml`. Edit the provider rather than a generated consumer.

Run `devenv shell docs:update` after changing templates or their Cargo data, then `devenv shell lint:docs`. The latter runs `mdt check` and is part of `lint:all`, `lint:push`, and CI. `fix:format` also synchronizes templates. MDT runs dprint on Markdown consumers; provider files are excluded from dprint so formatting cannot rewrite template syntax. Rust consumers use MDT's `linePrefix` transformer to retain doc-comment prefixes.

For a new shared fact, add a named provider to a `*.t.md` file and consumers where that fact is repeated. Keep API-specific item docs next to their code. Do not infer platform support from a shared API: check runtime metadata, registration paths, and the renderer actually used by generated apps.
