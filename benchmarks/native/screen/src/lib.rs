//! The screen guest: the arena's `ticker`, `mount`, and `autoscroll` screens
//! rendered through the element tree a shipped app uses, on a device and in
//! the browser alike.
//!
//! The hand-written guest beside it calls the rendering ABI directly, so it
//! measures the ABI. This one measures the layer above: `Element` builders,
//! Tailwind resolution, the retained tree, reconciliation, and the wire
//! format — the work a real leptoskit app does per frame.
//!
//! Two builds share these screens:
//!
//! - `guest` (the default) is the native Wasm guest the native-layer bench
//!   embeds. Events drive the steps, so the harness needs no second entry
//!   point: `Press` ticks the ticker one frame (300 tiles rewritten), `Change`
//!   creates 1,000 cards, `Submit` marks every tenth card, `Focus` clears the
//!   cards, and `Blur` shows the feed, 10,000 items in a virtual list. A
//!   `Scroll` reaches the feed's own scroll handler, the way a platform's
//!   scroll view reports a move, and the feed renders the window at the new
//!   offset.
//! - `direct` links the same screens straight into the native host binary
//!   through `leptoskit_native::DirectHost`, with zero Wasm VM or wire ABI.
//! - `web` renders the same screens through the `leptoskit_web` DOM renderer, with a
//!   `step` export the browser harness calls by name.
#![cfg(any(target_arch = "wasm32", feature = "direct"))]
#![cfg_attr(all(target_arch = "wasm32", feature = "guest"), allow(unsafe_code))] // Exported C names form the interpreter's entry points.

#[cfg(all(target_arch = "wasm32", feature = "guest"))]
mod abi;
#[cfg(all(not(target_arch = "wasm32"), feature = "direct"))]
pub mod direct;
#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod web;

use std::cell::RefCell;
use std::ops::RangeInclusive;

use leptoskit_native::Element;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_virtual::Axis;
use leptoskit_virtual::MemoVirtualList;
use leptoskit_virtual::VirtualOptions;
use leptoskit_virtual::Virtualizer;

/// Tiles across the ticker wall.
const COLUMNS: u64 = 15;
/// Rows of tiles.
const ROWS: u64 = 20;
/// Cards the `mount` screen creates.
const CARDS: usize = 1_000;
/// Items in the feed.
pub const FEED_ITEMS: usize = 10_000;
/// Each feed item's height, in points.
pub const FEED_ITEM_HEIGHT: f64 = 72.0;
/// Items built past each edge of the feed's viewport, as the arena's feed
/// does: about `FlashList`'s default 250 pt draw distance.
pub const FEED_OVERSCAN: usize = 4;
/// The header row above the feed, in points.
const HEADER_HEIGHT: f64 = 48.0;

/// One card of the `mount` screen.
struct Card {
	number: usize,
	marked: bool,
}

/// What the screen shows.
enum Screen {
	Ticker(u64),
	Cards(Vec<Card>),
	/// The feed, kept from one scroll to the next so it knows how fast it
	/// moves, and the rows a scroll last rendered: none before the first.
	Feed(Box<Virtualizer>, Option<RangeInclusive<usize>>),
}

impl Screen {
	fn empty_cards() -> Self {
		Self::Cards(Vec::new())
	}
}

thread_local! {
	static SCREEN: RefCell<Screen> = const { RefCell::new(Screen::Ticker(0)) };
}

/// The whole screen: a header row over the scenario's body.
fn screen() -> Element {
	SCREEN.with_borrow(|screen| {
		let body = match screen {
			Screen::Ticker(frame) => ticker(*frame),
			Screen::Cards(cards) => cards_list(cards),
			Screen::Feed(virtualizer, _) => feed(virtualizer),
		};

		View()
			.class("h-screen bg-[#ffffff] text-[#111111]")
			.children([header(), body])
	})
}

fn header() -> Element {
	View()
		.class("h-12 flex-row items-center bg-[#ffffff]")
		.children([View()
			.class("w-8 h-8 m-2 bg-[#000000]")
			.child(Text("ticker idle").class("text-sm"))])
}

fn ticker(frame: u64) -> Element {
	View()
		.class("flex-1")
		.test_id("ticker")
		.children((0..ROWS).map(|row| {
			View()
				.class("h-8 flex-row")
				.children((0..COLUMNS).map(|column| {
					let tile = row * COLUMNS + column;

					View()
						.class("flex-1 items-center justify-center")
						.child(Text((frame + tile).to_string()).class("text-[10px]"))
				}))
		}))
}

fn cards_list(cards: &[Card]) -> Element {
	View()
		.class("flex-1")
		.test_id("cards")
		.children(cards.iter().map(|card| {
			View().class("px-4 py-2").children([
				Text(card_title(card)),
				Text(format!("Subtitle {}", card.number)).class("text-sm"),
			])
		}))
}

/// The feed at the top, as the arena's `autoscroll` feed starts.
fn top_of_feed() -> Virtualizer {
	let mut virtualizer = Virtualizer::new(
		VirtualOptions::fixed(FEED_ITEMS, FEED_ITEM_HEIGHT).with_overscan(FEED_OVERSCAN),
	);
	virtualizer.set_viewport(feed_viewport());
	virtualizer
}

/// The height the feed's viewport has below the header.
fn feed_viewport() -> f64 {
	(viewport_height() - HEADER_HEIGHT).max(0.0)
}

/// The feed's window where it scrolled to.
fn feed(virtualizer: &Virtualizer) -> Element {
	// Each row shows nothing but its index, so the index is all it depends
	// on: a scroll that keeps the window skips the rows entirely.
	MemoVirtualList(
		virtualizer,
		Axis::Vertical,
		scrolled,
		|item| item.index,
		|item| feed_row(item.index),
	)
	.expect("a fixed estimate is valid")
	.class("flex-1")
	.aria_label("Feed")
	.test_id("feed")
}

/// Records where the feed scrolled and renders the window there. A report
/// of the offset the window was already built around changes nothing, and
/// neither does a move that keeps the rows the feed last rendered: the
/// native turn skips its render for both.
fn scrolled(offset: f64) {
	let moved = SCREEN.with_borrow_mut(|screen| match screen {
		Screen::Feed(virtualizer, shown) if (virtualizer.scroll_offset() - offset).abs() >= 0.5 => {
			virtualizer.set_viewport(feed_viewport());
			virtualizer.scroll_to(offset);
			let rows = virtualizer.range().expect("a fixed estimate is valid");

			if rows == *shown {
				false
			} else {
				*shown = rows;
				true
			}
		}
		_ => false,
	});

	if moved {
		changed();
	} else {
		#[cfg(all(target_arch = "wasm32", feature = "guest"))]
		leptoskit_native::guest::unchanged();
		#[cfg(all(not(target_arch = "wasm32"), feature = "direct"))]
		leptoskit_native::direct::unchanged();
	}
}

/// The height the screen fills, in points.
fn viewport_height() -> f64 {
	#[cfg(all(target_arch = "wasm32", feature = "web"))]
	let height = web::viewport_height();
	#[cfg(all(target_arch = "wasm32", not(feature = "web")))]
	let height = leptoskit_native::guest::viewport().map(|(_, height)| f64::from(height));
	#[cfg(all(not(target_arch = "wasm32"), feature = "direct"))]
	let height = leptoskit_native::direct::viewport().map(|(_, height)| f64::from(height));

	height.unwrap_or(844.0)
}

/// Asks for a render after the screen's state changed. A native event's turn
/// settles by rendering a view that keeps its state in plain values, so the
/// guest has nothing to do; the browser renders when a signal says so.
fn changed() {
	#[cfg(all(target_arch = "wasm32", feature = "web"))]
	web::changed();
}

/// One step of the benchmark, by the harness's name for it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
	/// One ticker frame: every tile rewritten.
	Tick,
	/// Show 1,000 cards.
	CreateCards,
	/// Mark every tenth card.
	MarkCards,
	/// Clear the cards.
	ClearCards,
	/// Show the feed at the top.
	ShowFeed,
}

impl Step {
	/// The step a harness names.
	pub fn named(name: &str) -> Option<Self> {
		Some(match name {
			"tick" => Self::Tick,
			"create-cards" => Self::CreateCards,
			"mark-cards" => Self::MarkCards,
			"clear-cards" => Self::ClearCards,
			"show-feed" => Self::ShowFeed,
			_ => return None,
		})
	}
}

/// Applies `step` to the screen's state. Returns false when the screen
/// cannot take it, such as marking cards while the ticker shows.
pub fn apply(step: Step) -> bool {
	SCREEN.with_borrow_mut(|screen| {
		match step {
			Step::Tick => match screen {
				Screen::Ticker(frame) => *frame += 1,
				Screen::Cards(_) | Screen::Feed(..) => *screen = Screen::Ticker(1),
			},
			Step::CreateCards => {
				*screen = Screen::Cards(
					(1..=CARDS)
						.map(|number| Card {
							number,
							marked: false,
						})
						.collect(),
				);
			}
			Step::MarkCards => {
				let Screen::Cards(cards) = &mut *screen else {
					return false;
				};

				for card in cards.iter_mut().filter(|card| card.number % 10 == 0) {
					card.marked = true;
				}
			}
			Step::ClearCards => *screen = Screen::empty_cards(),
			Step::ShowFeed => *screen = Screen::Feed(Box::new(top_of_feed()), None),
		}

		true
	})
}

/// Item `i`: a 40 pt swatch, its title, and its body twice.
fn feed_row(index: usize) -> Element {
	let body = format!("This is the body of item {index}.");

	View()
		.class("h-[72px] flex-row items-center px-4 overflow-hidden")
		.children([
			View()
				.class("w-10 h-10 mr-3 shrink-0")
				.background(swatch(index)),
			View().class("flex-1").children([
				Text(format!("Item {index}")).class("text-[15px] font-semibold"),
				Text(format!("{body} {body}")).class("text-xs"),
			]),
		])
}

/// A distinct colour per item, as the arena's `hsl(i * 37 % 360, 60%, 50%)`.
fn swatch(index: usize) -> leptoskit_native::Color {
	let hue = (index * 37 % 360) as f64 / 60.0;
	let chroma = 0.6;
	let second = chroma * (1.0 - (hue % 2.0 - 1.0).abs());
	let (red, green, blue) = match hue as u32 {
		0 => (chroma, second, 0.0),
		1 => (second, chroma, 0.0),
		2 => (0.0, chroma, second),
		3 => (0.0, second, chroma),
		4 => (second, 0.0, chroma),
		_ => (chroma, 0.0, second),
	};
	let channel = |value: f64| ((value + 0.2) * 255.0).round() as u8;

	leptoskit_native::Color::rgba(channel(red), channel(green), channel(blue), 255)
}

fn card_title(card: &Card) -> String {
	if card.marked {
		format!("Card {} !", card.number)
	} else {
		format!("Card {}", card.number)
	}
}
