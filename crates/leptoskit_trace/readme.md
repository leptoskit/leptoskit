<h1 align="center">leptoskit_trace</h1>

<p align="center">
  <strong>leptoskit_trace</strong> holds the portable trace format, compressed codec, redaction helpers, and replay outcome types for deterministic Wasm guest record-and-replay.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_trace"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_trace"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_trace"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_trace.svg"></a>
  <a href="https://docs.rs/leptoskit_trace"><img alt="docs.rs" src="https://docs.rs/leptoskit_trace/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

A native leptoskit Wasm guest is deterministic given its inputs. `leptoskit_trace` defines the portable `.lktrace` file format that records those inputs, observations for verifying replay, and the session outcome.

## How it fits

<!-- {=traceSummary} -->

Portable trace format, compressed codec, text redaction, and replay outcome types for deterministic record-and-replay of native Wasm guests. It has no platform code, so hosts, replayers, CLI commands, and debugger front ends share one format.

<!-- {/traceSummary} -->

## Use it

```rust
use leptoskit_trace::{FORMAT_VERSION, Redaction, redact_text};

assert_eq!(FORMAT_VERSION, 1);
assert_eq!(redact_text("Jo3!"), "Aa0!");
assert_eq!(Redaction::default(), Redaction::None);
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_trace)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
