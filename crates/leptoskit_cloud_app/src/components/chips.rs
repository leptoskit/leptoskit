//! The top bar's chips (shipping, cost, offline) and the environment switcher.

use std::time::Duration;

use leptoskit::native::Current;
use leptoskit::native::Live;
use leptoskit::native::Role;
use leptoskit::prelude::*;

use super::Tone;
use crate::data::InFlight;
use crate::data::Spend;
use crate::data::plan_name;
use crate::style;

/// An environment, as the switcher names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Environment {
	/// `production`.
	Production,
	/// `staging`.
	Staging,
	/// A preview, by name.
	Preview(String),
}

impl Environment {
	/// The environment named `name`.
	#[must_use]
	pub fn named(name: &str) -> Self {
		match name {
			"production" => Self::Production,
			"staging" => Self::Staging,
			other => Self::Preview(other.to_owned()),
		}
	}

	/// Its name.
	#[must_use]
	pub fn name(&self) -> &str {
		match self {
			Self::Production => "production",
			Self::Staging => "staging",
			Self::Preview(name) => name,
		}
	}
}

/// `EnvRow`: a wrapping row of environment pills, each a link. They're
/// alike whatever their kind, but for the one being looked at, which has
/// an ink frame and a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRow {
	/// The environments, production first, then staging, then previews by
	/// recency.
	pub environments: Vec<Environment>,
	/// The one being looked at.
	pub selected: Option<String>,
	/// Where each pill goes: `{env}` is replaced with its name.
	pub href: String,
}

impl EnvRow {
	/// The row.
	#[must_use]
	pub fn build(&self) -> Element {
		let pills = self.environments.iter().map(|environment| {
			let selected = self.selected.as_deref() == Some(environment.name());
			// Named by its words alone: the list is "Environments".
			let mut pill = Pressable(environment.name().to_owned())
				.href(self.href.replace("{env}", environment.name()))
				// Round, so its focus ring follows the pill.
				.class("min-h-11 flex-col items-center justify-center cursor-pointer")
				.class(style::ROUND)
				.class(style::PRESS)
				.child(if selected {
					View()
						.class(style::SWITCH_CURRENT)
						.child(super::glyph(super::ICON_CHECK))
						.child(
							Text(environment.name().to_owned()).class(style::SWITCH_WORDS),
						)
				} else {
					Text(environment.name().to_owned()).class(style::SWITCH)
				});

			// The environment you're in: its pill links to this very page
			// (the switch keeps the section), so it's said as the rail and
			// the section tabs say theirs.
			if selected {
				pill = pill.aria_current(Current::Page);
			}

			View().role(Role::ListItem).child(pill)
		});

		View()
			.class("flex-row flex-wrap items-center gap-2")
			.role(Role::List)
			.accessibility_label("Environments")
			.children(pills)
	}
}

/// `ShippingChip`: releases in flight in the organisation, newest first.
/// Hidden when nothing is shipping, or while the console can't know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShippingChip {
	/// What's in flight.
	pub in_flight: InFlight,
}

impl ShippingChip {
	/// The chip, or nothing.
	#[must_use]
	pub fn build(&self) -> Option<Element> {
		let InFlight::Releases(releases) = &self.in_flight else {
			return None;
		};
		let first = releases.first()?;
		let (words, short) = match releases.len() {
			1 => (
				format!("{} v{} · {}", first.project, first.number, first.stage),
				format!("v{} · {}", first.number, first.stage),
			),
			count => (format!("{count} shipping"), format!("{count} shipping")),
		};

		Some(
			Pressable(format!("Shipping: {words}"))
				.href(first.href.clone())
				.class(style::CHIP)
				.class(style::PRESS)
				.child(
					View()
						.class(style::CHIP_FACE)
						// Still, and named in words: nothing on a working
						// screen moves on its own.
						.child(
							View()
								.class(style::ICON_INK)
								.aria_hidden(true)
								.child(super::glyph(super::ICON_DOT)),
						)
						// A phone's bar has room for the release and its
						// stage; the project's name is the page's.
						.child(Text(short).class("sm:hidden"))
						.child(Text(words).class("hidden sm:flex")),
				),
		)
	}
}

/// `CostMeter` as the top bar's chip: spend against the cap. A number the
/// console doesn't have is never invented: until `billing::usage` exists the
/// chip names the plan and says spend isn't available yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostMeter {
	/// The organisation's plan, such as `hobby`.
	pub plan: String,
	/// What it has spent, when the console can know.
	pub spend: Spend,
	/// Where the chip goes: the organisation's billing page, once there is
	/// one.
	pub href: Option<String>,
	/// Whether that's the page you're on: the chip then has the one
	/// "current" look, a 2px ink edge on sunken, and says so.
	pub current: bool,
}

impl CostMeter {
	/// The words the chip shows, and its tone when it needs one.
	#[must_use]
	pub fn words(&self) -> (String, Option<Tone>) {
		match &self.spend {
			Spend::Known {
				spent_cents,
				cap_cents,
				forecast_cents,
			} => {
				let words = format!("{} of {}", dollars(*spent_cents), dollars(*cap_cents));

				if spent_cents >= cap_cents {
					(words, Some(Tone::Bad))
				} else if forecast_cents > cap_cents {
					(words, Some(Tone::Warn))
				} else {
					(words, None)
				}
			}
			Spend::NotAvailable => (plan_name(&self.plan), None),
		}
	}

	/// What a screen reader hears.
	#[must_use]
	pub fn label(&self) -> String {
		match &self.spend {
			Spend::Known {
				spent_cents,
				cap_cents,
				forecast_cents,
			} => {
				// Its name starts with the words on the chip, so a person
				// who says them reaches it.
				let spent = format!(
					"{} of {} spent this month, against the cap",
					dollars(*spent_cents),
					dollars(*cap_cents)
				);

				if spent_cents >= cap_cents {
					format!("{spent}. The cap is reached.")
				} else if forecast_cents > cap_cents {
					format!("{spent}. On course to pass it.")
				} else {
					format!("{spent}.")
				}
			}
			// The name starts with the words on the chip, so a person who
			// says them reaches it; the rest is its description.
			Spend::NotAvailable => format!("{} plan", plan_name(&self.plan)),
		}
	}

	/// What a screen reader hears after its name.
	fn description(&self) -> Option<&'static str> {
		matches!(self.spend, Spend::NotAvailable).then_some("Billing shows this month's spend.")
	}

	/// The chip.
	#[must_use]
	pub fn build(&self) -> Element {
		let (words, tone) = self.words();
		let mut face = View().class(if self.current {
			style::CHIP_FACE_CURRENT
		} else {
			style::CHIP_FACE
		});

		// Over the cap, or on course to pass it: the state's drawn icon
		// and colour, never colour alone.
		if let Some(tone) = tone {
			face = face
				.class(tone.text())
				.child(crate::components::glyph(tone.icon()));
		}

		let face = face.child(Text(words).aria_hidden(true));

		let chip = match &self.href {
			Some(href) if self.current => Pressable(self.label())
				.href(href.clone())
				.class(style::CHIP)
				.class(style::PRESS)
				.aria_current(Current::Page)
				.test_id("cost-chip")
				.child(face),
			Some(href) => Pressable(self.label())
				.href(href.clone())
				.class(style::CHIP)
				.class(style::PRESS)
				.test_id("cost-chip")
				.child(face),
			None => View()
				.class(style::CHIP)
				.role(Role::Status)
				.accessibility_label(self.label())
				.test_id("cost-chip")
				.child(face),
		};
		match self.description() {
			Some(description) => chip.aria_description(description),
			None => chip,
		}
	}
}

fn dollars(cents: u64) -> String {
	// As every sum is written: `$1,200.00` (`billing::money`).
	leptoskit_cloud::billing::money("usd", cents)
}

/// Where the console's live connection is, as the offline chip reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
	/// Connected, or not yet known: nothing to say.
	Fine,
	/// The connection dropped; the next try is in `next_in`.
	Reconnecting {
		/// How long until the next try.
		next_in: Duration,
	},
	/// Gone, after it had been open.
	Offline,
}

/// `OfflineChip`: says when the console can't reach the cloud, and that what
/// it shows may be out of date. Hidden while connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfflineChip {
	/// The connection.
	pub connection: Connection,
}

impl OfflineChip {
	/// A polite status that's always there, holding the chip while the
	/// connection isn't fine. A screen reader hears the state and what it
	/// means when it changes ("Offline. Showing what was last loaded."),
	/// not each second of the countdown, which is for the eye.
	#[must_use]
	pub fn build(&self) -> Element {
		let face = match self.connection {
			Connection::Fine => None,
			Connection::Reconnecting { next_in } => Some((
				format!(
					"Reconnecting · trying again in {}s",
					next_in.as_secs().max(1)
				),
				"Reconnecting",
				"Reconnecting. What's shown may be out of date.",
			)),
			Connection::Offline => Some((
				"Offline · showing what was last loaded".to_owned(),
				"Offline",
				"Offline. Showing what was last loaded.",
			)),
		};

		View()
			.role(Role::Status)
			.aria_live(Live::Polite)
			.class("flex-row items-center")
			.test_id("offline-status")
			.children(face.map(|(words, short, said)| {
				// The whole sentence from a tablet up; a phone's bar has room
				// for the state alone.
				View()
					.class(style::CHIP_FACE)
					.class(style::CHIP_WORDS)
					.class(Tone::Warn.text())
					.test_id("offline-chip")
					.child(Text(said).test_id("said"))
					.child(Text(short).class("sm:hidden").aria_hidden(true))
					.child(Text(words).class("hidden sm:flex").aria_hidden(true))
			}))
	}
}
