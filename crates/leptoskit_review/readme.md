<h1 align="center">leptoskit_review</h1>

<p align="center">
  <strong>leptoskit_review</strong> holds the tour of a change, the room a reviewer and an agent share, and the comparison of two versions of a screen.
</p>

<br>

<p align="center">
  <a href="#overview"><strong>Overview</strong></a> ·
  <a href="#how-it-fits"><strong>How it fits</strong></a> ·
  <a href="#use-it"><strong>Use it</strong></a> ·
  <a href="#learn-more"><strong>Learn more</strong></a> ·
  <a href="https://docs.rs/leptoskit_review"><strong>Docs</strong></a> ·
  <a href="https://github.com/leptoskit/leptoskit"><strong>Repository</strong></a>
</p>

<br>

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_review"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_review"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_review.svg"></a>
  <a href="https://docs.rs/leptoskit_review"><img alt="docs.rs" src="https://docs.rs/leptoskit_review/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<br>

## Overview

A guided review lets a person use the app before and after a change, while whoever made the change shows them around. `leptoskit_review` holds the parts that every side of that agrees on: the tour, everything that is said and marked along the way, and what is different on screen.

## How it fits

<!-- {=reviewSummary} -->

Guided reviews for leptoskit apps: the tour of a change, the room that the reviewer and the agent share while they walk through it, and what changed on screen between the version before the change and the one after it.

<!-- {/reviewSummary} -->

`lk review` runs the review, and its page and the agent's tools use this crate through it. You only need the crate itself to build another front end.

## Use it

```rust
use leptoskit_review::{Action, By, Review, Room, Stop};

let mut room = Room::default();
let review = Review {
	title: "Readers can pin an article".into(),
	stops: vec![Stop {
		title: "Pin from the list".into(),
		route: Some("/reading".into()),
		..Stop::default()
	}],
	..Review::default()
};
room.act(By::Agent, 0, Action::Plan { review: Box::new(review) })?;
assert_eq!(room.stop().unwrap().id, "pin-from-the-list");
# Ok::<(), leptoskit_review::Refused>(())
```

## Learn more

- [Crate documentation](https://docs.rs/leptoskit_review)
- [leptoskit documentation](https://leptoskit.dev/docs/)
- [Repository](https://github.com/leptoskit/leptoskit)
