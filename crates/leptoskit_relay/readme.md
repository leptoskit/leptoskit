<h1 align="center">leptoskit_relay</h1>

<p align="center">
  <strong>leptoskit_relay</strong> gives servers on a computer nobody can reach public addresses.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_relay"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_relay"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_relay"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_relay.svg"></a>
  <a href="https://docs.rs/leptoskit_relay"><img alt="docs.rs" src="https://docs.rs/leptoskit_relay/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

A computer calls the relay and gets a name there for each of its servers. The relay passes on what comes to those names, over the one connection the computer made. So the computer opens no port, and works from behind a proxy.

## How it fits

`leptoskit review --share` uses it to give a [guided review](https://leptoskit.dev/docs/guide/45-guided-reviews.html) a link that opens anywhere. `leptoskit review relay` runs the other side. You only need the crate itself to share something else, or to decide who gets in your own way.

## Use it

The computer's side:

```rust,no_run
use std::sync::Arc;

use leptoskit_relay::Key;
use leptoskit_relay::client::{self, Options, Origin, Pass, Token};

# async fn share() -> Result<(), Box<dyn std::error::Error>> {
let tunnel = client::open(Options {
	passes: Arc::new(|| {
		Box::pin(async {
			Ok(Pass {
				relay: "https://reviews.example.com".parse().expect("an address"),
				token: Token::new("the relay's secret"),
			})
		})
	}),
	// Keep the key to get the same address next time.
	key: Key::fresh()?,
	origins: vec![Origin { name: String::new(), address: ([127, 0, 0, 1], 3000).into() }],
})
.await?;
println!("{}", tunnel.origin("").unwrap_or_default());
tunnel.serve(|event| eprintln!("{event:?}")).await;
# Ok(())
# }
```

With the `server` feature, `server::Relay` is the other side. `server::Admit` decides who gets an address, and `server::SharedSecret` lets in whoever has one secret. Serve `Relay::router` behind something that ends TLS for the domain and every name right under it.

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_relay)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
