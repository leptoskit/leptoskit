# Installation

You need Rust, installed with [rustup](https://rustup.rs). A new project pins the Rust release it builds with (in `rust-toolchain.toml`), and rustup fetches that release the first time you build.

The `leptoskit` command line tool is published on crates.io as `leptoskit_cli`. Install it with cargo:

```bash
cargo install leptoskit_cli --locked
```

The install places two binaries: `leptoskit`, and `lk` — a shorter alias for the same CLI. Everything in this guide works identically through the alias: `lk new my_app`, `lk dev`, `lk build`. Help and error messages answer to whichever name you type.

Web builds compile your client crate to WebAssembly. A project made with `leptoskit new` lists that target in its `rust-toolchain.toml`, so rustup adds it for you; only for an existing crate outside such a project, add it yourself:

```bash
rustup target add wasm32-unknown-unknown
```

Release builds run [`wasm-opt`](https://github.com/WebAssembly/binaryen) when it is on your `PATH`. It ships with [binaryen](https://github.com/WebAssembly/binaryen), and leptoskit needs **binaryen 110 or newer**.

## Check your setup

`leptoskit doctor` checks the tools a build needs and exits with an error if something required is missing:

```bash
leptoskit doctor
```

Inside a project it checks the tools for each native platform the app ships — Xcode and its simulator runtimes, Swift, Java and the Android SDK, GTK 4 on Linux, CocoaPods while a plugin needs it, and the Rust target each platform compiles for — reporting only the platforms you build. `leptoskit doctor --all` checks every platform this machine could build. It also checks that the project's `wasm-bindgen` version matches the one built into the CLI; a mismatch there is the most common cause of confusing bindgen failures.

That's everything you need to start. **Next: [Creating a project](02-creating.md).**

The rest of this page is for later: completions for your shell, the binaryen release a release build needs, and pinning the CLI inside a repository or a CI image.

## Shell completions

`leptoskit completions` prints a completion script for `bash`, `elvish`, `fish`, `powershell`, or `zsh`:

```bash
leptoskit completions zsh > ~/.zfunc/_leptoskit
```

## Inspect commands offline

To see which commands and flags an installed CLI supports, run `lk snapshot`. It prints the built-in command tree as MonoChange JSON without loading a project or running its plugins. Both `lk` and `leptoskit` report the same tool name, `leptoskit`.

```bash
lk snapshot --view index
lk rpc check --snapshot
leptoskit snapshot rpc check --view light
```

The default `full` view includes descriptions and options. Use `light` to omit descriptions or `index` to list command paths. The last two examples inspect `rpc check` without running it or supplying its required `--against` or `--manifest` argument. Options that take a snapshot identifier, such as `lk infra restore --snapshot ID`, still select a backup.

## Binaryen

> [!WARNING]
> Use binaryen 110 or newer. With an older `wasm-opt`, a release build's page renders but never becomes interactive.

Binaryen 108 and 109 write every WebAssembly table export with index 0. A leptoskit release client exports two tables — its own function table and the growable externref table wasm-bindgen calls `__wbindgen_externrefs` — so after `wasm-opt` runs, that export points at the function table instead. The page's glue then throws `RangeError: WebAssembly.Table.grow(): failed to grow table by 4` while it starts, and the site never hydrates. Every route still renders and answers `200`, so nothing looks broken until someone tries to use the page.

leptoskit builds and tests release clients with **binaryen 132**. A release build checks the `wasm-opt` it will run and stops, before compiling, when it is older than 110. Check the one you have:

```bash
wasm-opt --version  # wasm-opt version 132 (version_132)
leptoskit doctor    # reports the binaryen it finds, and whether it is supported
```

`brew install binaryen` on macOS installs a supported release. Distribution packages can be years behind: Debian bookworm's `binaryen` is 108-1 and Ubuntu 24.04's is the same 108-1, both printing `wasm-opt version 108`. That is what those two images do today: running `apt-get install binaryen && wasm-opt --version` in `debian:bookworm-slim` and in `ubuntu:24.04` prints it. Install binaryen 132 from its [releases page](https://github.com/WebAssembly/binaryen/releases) instead — the Docker snippets below work on any Debian or Ubuntu host too — or set `bundle.wasm_opt = false` under `[bundle]` in `leptoskit.toml` to ship the client unoptimized.

### Binaryen in your own Docker image

`leptoskit generate deploy` writes a `Dockerfile` whose build stage installs binaryen 132 for you. In your own image, install the release archive and check its SHA-256 before unpacking it. This runs on an amd64 or arm64 Debian or Ubuntu build stage:

```dockerfile
FROM debian:bookworm-slim
ARG BINARYEN_VERSION=132
RUN apt-get update \
 && apt-get install --yes --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && case "$(uname -m)" in \
      x86_64) sha256=195ddc94f9bc89f45abdabb0b9eea86023d727ba90eac8b35b80f2544fc30572 ;; \
      aarch64) sha256=c58562417836c5d0493d89bdefc434933bdc097db641b483df86bcfa557a107f ;; \
      *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;; \
    esac \
 && curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
      --output /tmp/binaryen.tar.gz \
      "https://github.com/WebAssembly/binaryen/releases/download/version_${BINARYEN_VERSION}/binaryen-version_${BINARYEN_VERSION}-$(uname -m)-linux.tar.gz" \
 && echo "${sha256}  /tmp/binaryen.tar.gz" | sha256sum --check --strict \
 && tar -xzf /tmp/binaryen.tar.gz -C /opt \
 && rm /tmp/binaryen.tar.gz \
 && ln -s "/opt/binaryen-version_${BINARYEN_VERSION}/bin/wasm-opt" /usr/local/bin/wasm-opt
```

The release archives are statically linked, so the same download works on a musl-based image. Alpine's BusyBox `sha256sum` takes `-c` instead of GNU's `--check --strict`:

```dockerfile
FROM alpine:3
ARG BINARYEN_VERSION=132
RUN apk add --no-cache ca-certificates curl tar \
 && case "$(uname -m)" in \
      x86_64) sha256=195ddc94f9bc89f45abdabb0b9eea86023d727ba90eac8b35b80f2544fc30572 ;; \
      aarch64) sha256=c58562417836c5d0493d89bdefc434933bdc097db641b483df86bcfa557a107f ;; \
      *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;; \
    esac \
 && curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
      --output /tmp/binaryen.tar.gz \
      "https://github.com/WebAssembly/binaryen/releases/download/version_${BINARYEN_VERSION}/binaryen-version_${BINARYEN_VERSION}-$(uname -m)-linux.tar.gz" \
 && echo "${sha256}  /tmp/binaryen.tar.gz" | sha256sum -c \
 && tar -xzf /tmp/binaryen.tar.gz -C /opt \
 && rm /tmp/binaryen.tar.gz \
 && ln -s "/opt/binaryen-version_${BINARYEN_VERSION}/bin/wasm-opt" /usr/local/bin/wasm-opt
```

Those checksums are for `binaryen-version_132-x86_64-linux.tar.gz` and `binaryen-version_132-aarch64-linux.tar.gz`. Change the version and both checksums together.

## Pinning the CLI in a repository (`cargo-run-bin` and `devenv`)

Monorepos and CI images often pin CLI tools inside the repository instead of relying on a global `cargo install`.

### `cargo-run-bin`

Because the crate `leptoskit_cli` ships binaries named `leptoskit` and `lk` (not `leptoskit_cli`), list `bins` explicitly under `[workspace.metadata.bin]` in your root `Cargo.toml`:

```toml
[workspace.metadata.bin]
leptoskit_cli = { version = "0.4.0", bins = ["leptoskit", "lk"], locked = true }
```

Install once and run through `cargo bin`:

```bash
cargo bin --install
cargo bin leptoskit -- --version
cargo bin leptoskit -- lint --workspaces --deny-warnings --no-clippy
```

If your repository nests a second Cargo workspace (for example `app/Cargo.toml` with its own `Cargo.lock`), `cargo bin` invoked inside `app/` cannot read the root `[workspace.metadata.bin]`. Either run `cargo bin leptoskit -- lint --workspaces` from the repository root, or resolve the installed binary path at the root once and call it from the nested workspace:

```bash
LEPTOSKIT_BIN="$(cargo bin --get-binary-path leptoskit)"
(cd app && "$LEPTOSKIT_BIN" doctor)
```

### `devenv` and Nix

To provision Rust, `wasm32-unknown-unknown`, `binaryen` (`wasm-opt`), and `leptoskit` together in a reproducible shell:

```nix
{ pkgs, ... }:
{
  languages.rust = {
    enable = true;
    targets = [ "wasm32-unknown-unknown" ];
  };
  packages = [ pkgs.binaryen ];
  scripts."lint:leptoskit".exec = ''
    cargo bin leptoskit -- lint --workspaces --deny-warnings --no-clippy
  '';
}
```

Keep the pinned `leptoskit_cli` release aligned with the `leptoskit` / `leptoskit_rpc` crate version in `Cargo.toml` (and pin `wasm-bindgen = "=…"` to the version embedded in that CLI) so `leptoskit doctor` stays green offline without unexpected lockfile drift.
