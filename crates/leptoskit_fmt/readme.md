<h1 align="center">leptoskit_fmt</h1>

<p align="center">
  <a href="https://leptoskit.dev/"><img src="https://raw.githubusercontent.com/leptoskit/leptoskit/main/docs/src/assets/mark.svg" alt="leptoskit" width="64"></a>
</p>

<p align="center">
  <strong>leptoskit_fmt</strong> is the formatter behind `leptoskit format`: parallel, content-cached `rustfmt` for builder-based leptoskit projects.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_fmt"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_fmt"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_fmt"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_fmt.svg"></a>
  <a href="https://docs.rs/leptoskit_fmt"><img alt="docs.rs" src="https://docs.rs/leptoskit_fmt/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

leptoskit trees are ordinary Rust builder expressions, so `rustfmt` formats every file directly with your project's `rustfmt.toml`. `leptoskit_fmt` wraps `rustfmt` with parallel file walks, content-hash caching, `--check` diffs, and stdin formatting.

- **rustfmt does the Rust.** Stable `rustfmt` by default; `--toolchain` or `rustfmt_toolchain` selects another installed rustup toolchain when desired. Width, tabs, and indentation come from `rustfmt.toml`.
- **Fast.** Files are formatted in parallel, and files a previous run left formatted are skipped by content hash.

Settings live in the `[format]` table of `leptoskit.toml`:

```toml
[format]
rustfmt_toolchain = "stable"
```

See the [formatter guide](https://leptoskit.dev/docs/guide/12-formatting.html) for configuration options.

## How it fits

<!-- {=fmtSummary} -->

Parallel, content-cached `rustfmt` behind `leptoskit format`. It runs in editor integrations,
pre-commit, and CI with the project's own `rustfmt.toml`.

<!-- {/fmtSummary} -->

## Use it

```sh
leptoskit format            # format every Rust file under the current directory
leptoskit format --check    # print a diff and fail if anything would change
leptoskit format --stdin --stdin-filepath src/app.rs < src/app.rs
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_fmt)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
- [Formatting](https://leptoskit.dev/docs/guide/12-formatting.html)
