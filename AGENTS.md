# Working on leptoskit

Instructions for coding agents, and a quick orientation for anyone new to the repository. Human contributor workflow is in [`CONTRIBUTING.md`](CONTRIBUTING.md); deeper notes are in [`docs/agents/`](docs/agents/readme.md).

## What this is

leptoskit is a Rust toolkit for writing an app's interface once, as a tree of components (`View`, `Text`, `Button`, …) styled with built-in Tailwind, and rendering it on the web through `leptoskit_web` (SSR, CSR, hydration, islands) and as real native widgets on macOS (AppKit), iOS (UIKit), Android, Linux (GTK 4), Windows (Win32), the terminal, browser extensions, and experimental HarmonyOS (ArkUI), Meta Quest, Wear OS, and watchOS. Native apps run the interface as a Wasm guest in an interpreter and replace it over the air with signed code push releases.

## Where things live

| Path                                                                                              | What it is                                                                                                                                                                                         |
| ------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/leptoskit`                                                                                | The crate apps depend on; re-exports everything behind features.                                                                                                                                   |
| `crates/leptoskit_reactive`, `crates/leptoskit_web`                                               | Fine-grained signals, stores, owners, and direct browser DOM, SSR, hydration, and islands rendering.                                                                                               |
| `crates/leptoskit_native`, `crates/leptoskit_yoga`                                                | Components, the Tailwind compiler, the renderer, and the layout engine.                                                                                                                            |
| `crates/leptoskit_game`, `game/lantern`, `game/carousel`                                          | Optional game host: Rust gameplay, leptoskit menus, a wgpu picture. `leptoskit game` runs `game/lantern` headless; `game/carousel` runs in a window or a `<canvas>`.                               |
| `crates/leptoskit_{appkit,uikit,android,gtk,windows}`                                             | The platform widget backends. AppKit is the reference; compare new behavior against it.                                                                                                            |
| `crates/leptoskit_watch`, `crates/leptoskit_wearos`, `crates/leptoskit_watchos`                   | Experimental watch UI API and Wear OS / watchOS host stubs (pages, tiles, glances, complications).                                                                                                 |
| `crates/leptoskit_platform`, `crates/leptoskit_platform_{harmonyos,horizon,oculus}`               | Shared platform-extension contracts; HarmonyOS ArkUI templates and Meta Horizon / Quest / Oculus extensions register with `leptoskit native platform`.                                             |
| `crates/leptoskit_cli`                                                                            | The `leptoskit`/`lk` CLI, including the project scaffold (`src/new_project`), embedded agent skill (`lk skill`), developer MCP server (`lk mcp`), and native hosts.                                |
| `crates/leptoskit_cli/src/native/templates/harmonyos`                                             | The experimental ArkUI host; it has no Rust backend crate.                                                                                                                                         |
| `crates/leptoskit_bridge_ffi/{desktop,mobile}`                                                    | The Swift and Kotlin renderers that the generated macOS, iOS, and Android apps use instead of the backend crates. They draw all built-in widget kinds; keep the docs' gap lists in step with them. |
| `crates/leptoskit_wasm`, `crates/leptoskit_codepush`                                              | The on-device Wasm runtime and over-the-air updates.                                                                                                                                               |
| `crates/leptoskit_agent_ui`                                                                       | Interfaces an agent writes as text at runtime: Markdown with components, formulas, charts, controls, and actions, styled with theme colour roles.                                                  |
| `crates/leptoskit_mcp*`, `crates/leptoskit_config/src/mcp.rs`, `docs/agents/mcp-spec-tracking.md` | App MCP server framework, proc macros, provider-plugin codegen, UI components, `[mcp]` config, and MCP `2026-07-28` spec tracking.                                                                 |
| `crates/leptoskit_bridge*`, `crates/leptoskit_plugin_*`                                           | The plugin bridge and the runtime plugins.                                                                                                                                                         |
| `crates/leptoskit_cloud*`, `crates/leptoskit_config/src/cloud.rs`                                 | LeptosKit Cloud shared types, control plane, worker, runtime, console, and `[cloud]` table. Plan and status: [`docs/agents/cloud.md`](docs/agents/cloud.md).                                       |
| `crates/leptoskit_docs`, `docs/site`, `docs/src`                                                  | The docs generator, the site binary, and the public book.                                                                                                                                          |
| `examples/`                                                                                       | The gallery, the platform probe, and example apps.                                                                                                                                                 |
| `.github/workflows/`                                                                              | CI; see [platform validation](docs/agents/platform-validation.md) for what runs where.                                                                                                             |

## Before you change anything

- Run `devenv shell -- true` first so the shell is current, then run commands through `devenv shell <script>` or `devenv shell -- <command>`. Use `CARGO_BUILD_JOBS=4`; full builds are large. A Cursor cloud agent runs `.cursor/install.sh` first: single-user Nix with flakes, devenv, and the devenv and nix-community binary caches. macOS, iOS, Windows, Android emulators, and the HarmonyOS device SDK are not on that Linux VM.
- Rust builds go through `mbx` (mr boxington): the shell puts its Cargo shim ahead of `cargo`, so dependency compilation is restored from a shared cache instead of being repeated in every checkout. `mbx` manages `target/` as a symlink under `~/Library/Caches/mbx/targets`; reclaim disk with `mbx gc` (`mbx gc --dry-run` first), never by deleting `target/` or setting `CARGO_TARGET_DIR`.
- Formatting, lints, and tests: `devenv shell fix:all`, `devenv shell lint:all`, `devenv shell test:all`. The pre-push hook scans pushed commits for secrets, checks formatting of changed files, and blocks Monostyle readability drops against `origin/main`; CI runs the full lint and test suite on every pull request. Run `devenv shell lint:push` by hand when you want that full local suite before opening a PR.
- GitHub Actions does not install Nix or devenv. Workflows install the toolchain named in `rust-toolchain.toml` and only the tools that job needs. Local `devenv shell` is unchanged.
- `devenv shell -- test:mutants` names the changes to your branch's Rust code that no test notices. Run it before you say that new logic is tested; [mutation testing](docs/agents/mutation-testing.md) says what to do with the result.
- Generated output is snapshot-tested with insta. Review `.snap` diffs; never accept them blindly.
- Every user-visible change carries a changeset in `.changeset/` (see existing files for the format).
- Don't commit images. Host them on Backblaze (the public `leptoskit` bucket; `docs/agents/images.md` has the commands) or upload them as GitHub attachments (`gh pr comment --attach <file>` / `gh issue comment --attach <file>`, then link the returned `https://github.com/user-attachments/…` URL), and link the URL from the Markdown. `lint:images` fails on tracked images that aren't in `.github/allowed-images.txt`.
- Configuration changes regenerate the schema with `devenv shell schema:update`; see [CONTRIBUTING.md](CONTRIBUTING.md#configuration-schema).
- Shared docs live in `.templates/*.t.md` and sync via MDT (`devenv shell docs:update` / `devenv shell lint:docs`). Edit templates rather than generated consumers.
- All leptoskit code — apps, examples, docs, tests, and tooling — uses builder calls (`View().class(…).child(Text(…))`) and explicit `#[derive(Props)]` / `#[component]` functions, which the compiler checks directly, and `lint:leptoskit` enforces builder style across `examples/`. [`skills/leptoskit`](skills/leptoskit/SKILL.md) is the skill app authors' agents install (also embedded in `lk skill`).

## Docs

The public site is for app authors. Write it in plain language, start each feature with the problem it solves and a concrete example, and say which platforms an example targets and what happens on each. Repository workflows, CI details, test-file links, and design investigations go in `CONTRIBUTING.md` or `docs/agents/`, never in `docs/src`. [docs/agents/docs-site.md](docs/agents/docs-site.md) lists what the strict docs build rejects.

When you change what a backend supports, update the platform pages and the "Where things stand" section of `docs/src/readme.md` so they keep naming the real gaps per platform.

## Commits and pull requests

- Branch names use conventional prefixes: `feat/`, `fix/`, `docs/`, `test/`, `ci/`, `build/`, `chore/`, `refactor/`.
- Commits are GPG-signed. Never disable or reconfigure signing, and never set repository-local identity or signing config.
- Work through pull requests; never push to `main`. Merge with a squash once every check is green. Dependent changes can go in a `gh stack`.
- Other agents push here too, so `main` moves often. Rebase onto it rather than merging it in.
