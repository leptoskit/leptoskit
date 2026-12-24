//! Where a review stands, in words an agent or a person at a terminal reads.

use std::fmt::Write as _;

use leptoskit_review::Action;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Difference;
use leptoskit_review::Entry;
use leptoskit_review::Links;
use leptoskit_review::Live;
use leptoskit_review::Pin;
use leptoskit_review::Room;
use leptoskit_review::Side;
use leptoskit_review::Verdict;
use leptoskit_review::What;

/// Whether the agent should know about an entry at once. Moving around only
/// counts when it asks for every step.
pub(super) fn is_news(entry: &Entry, every_step: bool) -> bool {
	match (&entry.by, &entry.action) {
		(By::Reviewer, Action::Go { .. } | Action::Show { .. }) => every_step,
		(By::Reviewer, _)
		| (
			By::System,
			Action::Build {
				state: BuildState::Failed { .. },
				..
			},
		) => true,
		(By::System | By::Agent, _) => false,
	}
}

/// Everything an agent needs to go on with the review.
pub(super) fn status(room: &Room, live: &Live, links: &Links) -> String {
	let mut text = String::new();

	if let Some(review) = room.review() {
		let _ = writeln!(text, "{}", review.title);

		if let Some(url) = &review.change.url {
			let _ = writeln!(text, "{url}");
		}
	}

	let _ = writeln!(text, "Open: {}", links.guide);

	for side in Side::ALL {
		let build = room.build(side);
		let state = match (&build.state, build.runs()) {
			(BuildState::Ready, _) => format!("runs (build {})", build.number),
			(BuildState::Building, false) => "is being built".to_owned(),
			(BuildState::Stopped, _) => "isn't running yet".to_owned(),
			(BuildState::Building, true) => {
				format!(
					"runs (build {}), and a newer one is on its way",
					build.number
				)
			}
			(BuildState::Failed { reason }, _) => format!("didn't build: {reason}"),
		};
		let _ = writeln!(text, "The {side} version {state}.");
	}

	stops(&mut text, room);
	devices(&mut text, live);
	notes(&mut text, room);

	if let Some(decision) = room.decision() {
		let said = if decision.text.is_empty() {
			String::new()
		} else {
			format!(" “{}”", decision.text)
		};
		let verdict = match decision.verdict {
			Verdict::Good if room.is_approved() => "approved this build.",
			Verdict::Good => "approved an earlier build, so they should look again.",
			Verdict::NeedsWork => "wants changes before this goes in.",
		};
		let _ = writeln!(text, "\nThe reviewer {verdict}{said}");
	}

	let last = room.entries().last().map_or(0, |entry| entry.seq);
	let _ = writeln!(
		text,
		"\nLast entry: {last}. `lk review wait --after {last}` returns when the reviewer does \
		 something."
	);
	text
}

fn stops(text: &mut String, room: &Room) {
	let Some(review) = room.review().filter(|review| !review.stops.is_empty()) else {
		return;
	};
	let _ = writeln!(text, "\nStops:");

	for stop in &review.stops {
		let here = if room.stop().is_some_and(|at| at.id == stop.id) {
			"→"
		} else {
			" "
		};
		let mark = match room.mark(&stop.id) {
			Some(mark) if room.is_stale(mark) => "marked before the newest build",
			Some(mark) if mark.verdict == Verdict::Good => "good",
			Some(_) => "needs work",
			None => "not marked",
		};
		let _ = writeln!(text, "{here} {} ({}): {mark}", stop.title, stop.id);
	}
}

fn devices(text: &mut String, live: &Live) {
	if live.devices.is_empty() {
		let _ = writeln!(text, "\nNobody has the app open.");
		return;
	}

	let _ = writeln!(text, "\nOpen now:");

	for device in &live.devices {
		let name = device
			.name
			.clone()
			.unwrap_or_else(|| super::platform(device.platform).to_owned());
		let route = device.route.as_deref().unwrap_or("an unknown screen");
		let _ = writeln!(text, "- {name}, the {} version, on {route}", device.side);
	}

	if let Some(screen) = &live.screen {
		let _ = writeln!(text, "\n{}", differences(&screen.differences));
	}
}

/// The differences on the screen both versions show.
fn differences(differences: &[Difference]) -> String {
	if differences.is_empty() {
		return "Both versions show the same on this screen.".to_owned();
	}

	let mut text = "Different on this screen:".to_owned();

	for difference in differences {
		let what = match difference.what {
			What::Added => "new",
			What::Removed => "gone",
			What::Changed => "changed",
			What::Moved => "moved",
		};
		let _ = write!(text, "\n- {what}: {}", difference.label);

		if difference.count > 1 {
			let _ = write!(text, " ×{}", difference.count);
		}

		if !difference.details.is_empty() {
			let _ = write!(text, " ({})", difference.details.join("; "));
		}

		let source = difference
			.after
			.as_ref()
			.or(difference.before.as_ref())
			.and_then(|spot| spot.source.as_ref());

		if let Some(source) = source {
			let _ = write!(text, " at {}:{}", source.file, source.line);
		}
	}

	text
}

fn notes(text: &mut String, room: &Room) {
	let mut open = room.open_notes().peekable();

	if open.peek().is_none() {
		return;
	}

	let _ = writeln!(text, "\nAsked for, and not done:");

	for note in open {
		let _ = writeln!(text, "- note {}: “{}”", note.id, note.text);

		if let Some(pin) = &note.pin {
			let _ = writeln!(text, "  about {}", about(pin));
		}

		for answer in &note.answers {
			let who = match answer.by {
				By::Reviewer => "the reviewer",
				By::Agent | By::System => "you",
			};
			let _ = writeln!(text, "  {who}: “{}”", answer.text);
		}
	}
}

/// An element, with where to find it in the code.
fn about(pin: &Pin) -> String {
	let mut text = format!("{} in the {} version", pin.label, pin.side);

	if let Some(route) = &pin.route {
		let _ = write!(text, ", on {route}");
	}

	if let Some(component) = &pin.component {
		let _ = write!(text, ", made by {component}");
	}

	if let Some(source) = &pin.source {
		let _ = write!(text, ", at {}:{}", source.file, source.line);
	}

	if !pin.classes.is_empty() {
		let _ = write!(text, ", with the classes `{}`", pin.classes.join(" "));
	}

	text
}

/// What happened, one line for each entry, for somebody who waited.
pub(super) fn entries(entries: &[Entry]) -> String {
	let mut text = String::new();

	for entry in entries {
		let who = match entry.by {
			By::Agent => "you",
			By::Reviewer => "the reviewer",
			By::System => "the review",
		};
		let what = match &entry.action {
			Action::Plan { review } => format!("wrote the tour “{}”", review.title),
			Action::Go { stop } => format!("went to the stop {stop}"),
			Action::Show { side } => format!("switched to the {side} version"),
			Action::Say { text } => format!("said “{text}”"),
			Action::Note { text, stop, pin } => {
				let mut what = format!("asked for a change: “{text}”");

				if let Some(pin) = pin {
					let _ = write!(what, ", about {}", about(pin));
				} else if let Some(stop) = stop {
					let _ = write!(what, ", at the stop {stop}");
				}

				what
			}
			Action::Answer { note, text, done } => {
				let done = if *done { ", done" } else { "" };
				format!("answered note {note}{done}: “{text}”")
			}
			Action::Mark { stop, verdict } => match verdict {
				Some(Verdict::Good) => format!("marked the stop {stop} good"),
				Some(Verdict::NeedsWork) => format!("marked that the stop {stop} needs work"),
				None => format!("took back the mark on the stop {stop}"),
			},
			Action::Decide { verdict, text } => {
				let verdict = match verdict {
					Verdict::Good => "approved the change",
					Verdict::NeedsWork => "asked for changes before this goes in",
				};

				if text.is_empty() {
					verdict.to_owned()
				} else {
					format!("{verdict}: “{text}”")
				}
			}
			Action::Build { side, state } => match state {
				BuildState::Building => format!("started building the {side} version"),
				BuildState::Ready => format!("finished building the {side} version"),
				BuildState::Failed { reason } => {
					format!("couldn't build the {side} version: {reason}")
				}
				BuildState::Stopped => {
					format!("started again, and has to build the {side} version")
				}
			},
		};
		let _ = writeln!(text, "{}. {who} {what}", entry.seq);
	}

	text
}

#[cfg(test)]
mod tests {
	use leptoskit_devtools_protocol::MatchKey;
	use leptoskit_devtools_protocol::Platform;
	use leptoskit_devtools_protocol::SourceLocation;
	use leptoskit_review::Review;
	use leptoskit_review::Stop;

	use super::*;

	fn room() -> Room {
		let mut room = Room::default();
		let review = Review {
			title: "Pin an article".into(),
			stops: vec![Stop {
				title: "The list".into(),
				..Stop::default()
			}],
			..Review::default()
		};
		room.act(
			By::Agent,
			1,
			Action::Plan {
				review: Box::new(review),
			},
		)
		.unwrap();

		for side in Side::ALL {
			room.act(
				By::System,
				2,
				Action::Build {
					side,
					state: BuildState::Ready,
				},
			)
			.unwrap();
		}

		room.act(
			By::Reviewer,
			3,
			Action::Note {
				text: "Too loud".into(),
				stop: Some("the-list".into()),
				pin: Some(Box::new(Pin {
					side: Side::After,
					label: "“Pin” button".into(),
					key: MatchKey::new("k"),
					kind: "Button".into(),
					component: Some("ArticleRow".into()),
					source: Some(SourceLocation {
						file: "src/list.rs".into(),
						line: 12,
						column: 3,
					}),
					classes: vec!["bg-red-500".into()],
					route: Some("/reading".into()),
					platform: Platform::Web,
				})),
			},
		)
		.unwrap();
		room
	}

	#[test]
	fn a_note_says_where_to_find_what_it_is_about() {
		let room = room();
		let text = status(&room, &Live::default(), &Links::default());
		assert!(text.contains("→ The list (the-list): not marked"), "{text}");
		assert!(
			text.contains(
				"about “Pin” button in the after version, on /reading, made by ArticleRow, at \
				 src/list.rs:12, with the classes `bg-red-500`"
			),
			"{text}"
		);
		assert!(text.contains("wait --after 4"), "{text}");
		assert!(entries(room.since(3)).starts_with("4. the reviewer asked for a change"));
	}

	#[test]
	fn walking_around_is_news_only_when_asked_for() {
		let mut room = room();
		room.act(By::Reviewer, 4, Action::Show { side: Side::Before })
			.unwrap();
		let shown = &room.entries()[4];
		assert!(!is_news(shown, false));
		assert!(is_news(shown, true));
		assert!(is_news(&room.entries()[3], false), "a note is");
		assert!(
			!is_news(&room.entries()[1], true),
			"a build that worked isn't"
		);
	}
}
