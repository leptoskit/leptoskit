//! What the panel in the app on a phone says, and what its buttons do.
//!
//! The phone shows one version of the app and nothing else, so the panel is
//! the guide there: the step you are at, the switch between the versions, and
//! a place to say what should be different. Everything on it is decided here,
//! from what the review knows. The app only draws it.

use leptoskit_devtools_protocol::Panel;
use leptoskit_devtools_protocol::PanelButton;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Live;
use leptoskit_review::Pin;
use leptoskit_review::Room;
use leptoskit_review::Side;
use leptoskit_review::Stop;
use leptoskit_review::Verdict;

/// The most a phone shows of one message, in characters. The review's page has
/// all of it.
const MAX_MESSAGE: usize = 280;

/// What somebody is in the middle of on one phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Doing {
	/// Saying what should be different.
	Commenting,
	/// Deciding about the whole change.
	Ending,
	/// Saying what has to change before it can go in.
	AskingForChanges,
}

/// What the panel says.
///
/// `doing` is what this phone's person is in the middle of, and `problem` why
/// the last button didn't do what it says.
pub(super) fn panel(
	room: &Room,
	live: &Live,
	doing: Option<Doing>,
	problem: Option<&str>,
) -> Panel {
	let mut panel = match doing {
		_ if live.pointing => pointing(doing),
		Some(Doing::Commenting) => writing(room, live.picked.as_ref()),
		Some(Doing::Ending) => ending(room),
		Some(Doing::AskingForChanges) => asking_for_changes(room),
		None => looking(room, live),
	};

	if let Some(problem) = problem {
		problem.clone_into(&mut panel.text);
	}

	panel
}

fn button(id: &str, label: &str) -> PanelButton {
	PanelButton {
		id: id.to_owned(),
		label: label.to_owned(),
		strong: false,
	}
}

fn strong(id: &str, label: &str) -> PanelButton {
	PanelButton {
		strong: true,
		..button(id, label)
	}
}

/// The step you are at.
fn looking(room: &Room, live: &Live) -> Panel {
	let (at, stops) = place(room);
	let step = at.map(|at| &stops[at]);
	let mut buttons = Vec::new();

	if at.is_some_and(|at| at > 0) {
		buttons.push(button("back", "Back"));
	}

	buttons.push(button("comment", "Comment"));

	if at.is_some_and(|at| at + 1 < stops.len()) {
		buttons.push(strong("next", "Next step"));
	} else if decided(room).is_none() {
		buttons.push(strong("finish", "Finish"));
	}

	let about = step.map_or_else(|| without_a_tour(room, live), about);
	Panel {
		caption: caption(room),
		title: match (step, room.review()) {
			(Some(stop), _) => stop.title.clone(),
			(None, Some(review)) if !review.title.is_empty() => review.title.clone(),
			_ => "Use the app before and after the change".to_owned(),
		},
		text: news(room)
			.into_iter()
			.chain((!about.is_empty()).then_some(about))
			.collect::<Vec<_>>()
			.join("\n"),
		choices: Side::ALL
			.map(|side| PanelButton {
				strong: side == room.side(),
				..button(side.name(), name(side))
			})
			.into(),
		field: None,
		buttons,
	}
}

/// The next tap in the app picks what a comment is about.
fn pointing(doing: Option<Doing>) -> Panel {
	let mut buttons = vec![button("cancel", "Cancel")];

	// Somebody who pressed Comment on the computer writes there.
	if doing == Some(Doing::Commenting) {
		buttons.push(button("write", "The whole step"));
	}

	Panel {
		caption: "Comment".to_owned(),
		title: "Tap what it's about".to_owned(),
		buttons,
		..Panel::default()
	}
}

fn writing(room: &Room, about: Option<&Pin>) -> Panel {
	Panel {
		caption: "Comment".to_owned(),
		title: match about {
			Some(pin) => format!("About the {}", pin.label),
			None if room.stop().is_some() => "About this step".to_owned(),
			None => "About the change".to_owned(),
		},
		field: Some("What should be different?".to_owned()),
		buttons: vec![
			button("cancel", "Cancel"),
			strong("send", "Send to the agent"),
		],
		..Panel::default()
	}
}

fn ending(room: &Room) -> Panel {
	Panel {
		caption: caption(room),
		title: "Can this change go in?".to_owned(),
		text: match room.open_notes().count() {
			0 => String::new(),
			1 => "Your comment is still open.".to_owned(),
			count => format!("{count} of your comments are still open."),
		},
		buttons: vec![
			button("cancel", "Back"),
			button("changes", "Ask for changes"),
			strong("approve", "Approve"),
		],
		..Panel::default()
	}
}

fn asking_for_changes(room: &Room) -> Panel {
	Panel {
		caption: caption(room),
		title: "What has to change?".to_owned(),
		text: match room.open_notes().count() {
			0 => String::new(),
			1 => "The agent gets your open comment, and anything you add here.".to_owned(),
			count => {
				format!("The agent gets your {count} open comments, and anything you add here.")
			}
		},
		field: Some("What has to change?".to_owned()),
		buttons: vec![button("cancel", "Cancel"), strong("ask", "Ask for changes")],
		..Panel::default()
	}
}

/// What a button does: what the person is in the middle of from here on, and
/// what to ask of the review.
pub(super) fn press(
	room: &Room,
	picked: Option<&Pin>,
	doing: Option<Doing>,
	button: &str,
	text: &str,
) -> (Option<Doing>, Vec<Ask>) {
	let act = |action| vec![Ask::Act { action }];
	let go = |by: isize| {
		let (at, stops) = place(room);
		at.and_then(|at| stops.get(at.checked_add_signed(by)?))
			.map(|stop| {
				act(Action::Go {
					stop: stop.id.clone(),
				})
			})
			.unwrap_or_default()
	};
	let decide = |verdict| {
		act(Action::Decide {
			verdict,
			text: text.trim().to_owned(),
		})
	};

	match button {
		"before" => (None, act(Action::Show { side: Side::Before })),
		"after" => (None, act(Action::Show { side: Side::After })),
		"back" => (None, go(-1)),
		"next" => (None, go(1)),
		"comment" => (Some(Doing::Commenting), vec![Ask::Point { on: true }]),
		"write" => (Some(Doing::Commenting), vec![Ask::Point { on: false }]),
		// This also lets go of the element.
		"cancel" => (None, vec![Ask::Point { on: false }]),
		// A button pressed twice sends once.
		"send" if doing == Some(Doing::Commenting) => (
			None,
			act(Action::Note {
				text: text.trim().to_owned(),
				stop: room.stop().map(|stop| stop.id.clone()),
				pin: picked.cloned().map(Box::new),
			}),
		),
		"finish" => (Some(Doing::Ending), Vec::new()),
		"changes" if doing == Some(Doing::Ending) => (Some(Doing::AskingForChanges), Vec::new()),
		"approve" if doing == Some(Doing::Ending) => (None, decide(Verdict::Good)),
		"ask" if doing == Some(Doing::AskingForChanges) => (None, decide(Verdict::NeedsWork)),
		// A phone can still show the panel of an earlier review.
		_ => (doing, Vec::new()),
	}
}

/// Why `button` can't do what it says yet.
pub(super) fn missing(room: &Room, button: &str, text: &str) -> Option<&'static str> {
	if !text.trim().is_empty() {
		return None;
	}

	match button {
		"send" => Some("Say what should be different first."),
		"ask" if room.open_notes().next().is_none() => {
			Some("Say what has to change before this can go in.")
		}
		_ => None,
	}
}

/// The step you are at, by its place among all of them.
fn place(room: &Room) -> (Option<usize>, &[Stop]) {
	let stops = room.review().map_or(&[][..], |review| &review.stops);
	let at = room
		.stop()
		.and_then(|stop| stops.iter().position(|known| known.id == stop.id));
	(at, stops)
}

fn name(side: Side) -> &'static str {
	match side {
		Side::Before => "Before",
		Side::After => "After",
	}
}

/// Where you are, in the few words that stay when the panel is folded away.
fn caption(room: &Room) -> String {
	let step = match place(room) {
		(Some(at), stops) => format!("Step {} of {}", at + 1, stops.len()),
		(None, _) => "Review".to_owned(),
	};
	let after = room.build(Side::After);
	let building = if after.runs() && after.state == BuildState::Building {
		" · Building the newest version"
	} else {
		""
	};
	format!("{step} · {}{building}", name(room.side()))
}

/// What changed at a step, and what to try there.
fn about(stop: &Stop) -> String {
	std::iter::once(stop.changed.trim())
		.filter(|changed| !changed.is_empty())
		.map(str::to_owned)
		.chain(stop.tries.iter().map(|action| format!("• {action}")))
		.collect::<Vec<_>>()
		.join("\n")
}

fn without_a_tour(room: &Room, live: &Live) -> String {
	let differences = live
		.screen
		.as_ref()
		.map_or(0, |screen| screen.differences.len());

	match (differences, room.review()) {
		(1, _) => "One thing is different on this screen.".to_owned(),
		(2.., _) => format!("{differences} things are different on this screen."),
		(0, Some(review)) if !review.summary.is_empty() => cut(&review.summary),
		(0, _) => "Switch between the versions, and comment on anything.".to_owned(),
	}
}

/// What the review ended with, while that still holds for the build that runs.
fn decided(room: &Room) -> Option<Verdict> {
	room.decision()
		.filter(|decision| decision.build == room.build(Side::After).number)
		.map(|decision| decision.verdict)
}

/// The newest thing that happened at this step, when it is worth a line.
fn news(room: &Room) -> Option<String> {
	room.entries()
		.iter()
		.rev()
		.take_while(|entry| !matches!(entry.action, Action::Go { .. } | Action::Plan { .. }))
		.find_map(|entry| match &entry.action {
			Action::Say { text } | Action::Answer { text, .. } if entry.by == By::Agent => {
				Some(format!("The agent: {}", cut(text)))
			}
			Action::Note { .. } => Some("The agent has your comment.".to_owned()),
			Action::Decide { verdict, .. } => Some(
				match verdict {
					Verdict::Good => "You approved this.",
					Verdict::NeedsWork => "You asked for changes. The agent has your comments.",
				}
				.to_owned(),
			),
			// The first build is the one the review started with.
			Action::Build {
				side: Side::After,
				state: BuildState::Ready,
			} if room.build(Side::After).number > 1 => {
				Some("There's a new build, so look again.".to_owned())
			}
			_ => None,
		})
}

/// The start of a message, on one line.
fn cut(text: &str) -> String {
	let text = text.split_whitespace().collect::<Vec<_>>().join(" ");

	if text.chars().count() <= MAX_MESSAGE {
		return text;
	}

	let start: String = text.chars().take(MAX_MESSAGE - 1).collect();
	format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
	use leptoskit_devtools_protocol::MatchKey;
	use leptoskit_devtools_protocol::Platform;
	use leptoskit_review::Difference;
	use leptoskit_review::Review;
	use leptoskit_review::Screen;
	use leptoskit_review::What;

	use super::*;

	fn does(room: &mut Room, by: By, action: Action) {
		room.act(by, 0, action).unwrap();
	}

	fn built(room: &mut Room) {
		does(
			room,
			By::System,
			Action::Build {
				side: Side::After,
				state: BuildState::Ready,
			},
		);
	}

	/// A tour with two steps, at the first one.
	fn room() -> Room {
		let mut room = Room::default();
		built(&mut room);
		does(
			&mut room,
			By::Agent,
			Action::Plan {
				review: Box::new(Review {
					title: "Water the plants".into(),
					stops: vec![
						Stop {
							title: "The new button".into(),
							changed: "It says what it does.".into(),
							tries: vec!["Press it.".into()],
							..Stop::default()
						},
						Stop {
							title: "The empty list".into(),
							..Stop::default()
						},
					],
					..Review::default()
				}),
			},
		);
		room
	}

	fn labels(buttons: &[PanelButton]) -> Vec<&str> {
		buttons.iter().map(|button| button.label.as_str()).collect()
	}

	fn pin() -> Pin {
		Pin {
			side: Side::After,
			label: "“Save” button".into(),
			key: MatchKey::new("save"),
			kind: "Button".into(),
			component: None,
			source: None,
			classes: Vec::new(),
			route: None,
			platform: Platform::Ios,
		}
	}

	/// Presses a button the way a phone does, and has the room do it.
	fn pressed(room: &mut Room, doing: Option<Doing>, button: &str, text: &str) -> Option<Doing> {
		let (doing, asks) = press(room, None, doing, button, text);

		for ask in asks {
			if let Ask::Act { action } = ask {
				does(room, By::Reviewer, action);
			}
		}

		doing
	}

	#[test]
	fn a_step_says_where_you_are_and_what_to_try() {
		let mut room = room();
		let live = Live::default();
		let first = panel(&room, &live, None, None);
		assert_eq!(first.caption, "Step 1 of 2 · After");
		assert_eq!(first.title, "The new button");
		assert_eq!(first.text, "It says what it does.\n• Press it.");
		assert_eq!(labels(&first.choices), ["Before", "After"]);
		assert!(first.choices[1].strong);
		assert_eq!(labels(&first.buttons), ["Comment", "Next step"]);

		pressed(&mut room, None, "before", "");
		pressed(&mut room, None, "next", "");
		let last = panel(&room, &live, None, None);
		assert_eq!(last.caption, "Step 2 of 2 · Before");
		assert!(last.choices[0].strong);
		assert_eq!(labels(&last.buttons), ["Back", "Comment", "Finish"]);

		// There is nothing after the last step.
		assert_eq!(press(&room, None, None, "next", ""), (None, Vec::new()));
		pressed(&mut room, None, "back", "");
		assert_eq!(panel(&room, &live, None, None).title, "The new button");
	}

	#[test]
	fn a_comment_is_about_what_was_tapped() {
		let mut room = room();
		let (doing, asks) = press(&room, None, None, "comment", "");
		assert_eq!(asks, [Ask::Point { on: true }]);
		let mut live = Live {
			pointing: true,
			..Live::default()
		};
		let waiting = panel(&room, &live, doing, None);
		assert_eq!(waiting.title, "Tap what it's about");
		assert_eq!(labels(&waiting.buttons), ["Cancel", "The whole step"]);
		// The computer asked for this one, and its page has the field.
		assert_eq!(labels(&panel(&room, &live, None, None).buttons), ["Cancel"]);

		live.pointing = false;
		live.picked = Some(pin());
		let writing = panel(&room, &live, doing, None);
		assert_eq!(writing.title, "About the “Save” button");
		assert_eq!(writing.field.as_deref(), Some("What should be different?"));

		assert!(missing(&room, "send", " ").is_some());
		assert_eq!(missing(&room, "send", "Larger"), None);
		let (doing, asks) = press(&room, live.picked.as_ref(), doing, "send", " Larger ");
		assert_eq!(doing, None);
		let [
			Ask::Act {
				action: action @ Action::Note { text, stop, pin },
			},
		] = &asks[..]
		else {
			panic!("{asks:?}")
		};
		assert_eq!(text, "Larger");
		assert_eq!(stop.as_deref(), room.stop().map(|stop| stop.id.as_str()));
		assert!(pin.is_some());
		does(&mut room, By::Reviewer, action.clone());
		let after = panel(&room, &Live::default(), None, None);
		assert!(
			after
				.text
				.starts_with("The agent has your comment.\nIt says"),
			"{after:?}"
		);
	}

	#[test]
	fn the_agents_newest_words_come_first_until_the_next_step() {
		let mut room = room();
		does(
			&mut room,
			By::Agent,
			Action::Say {
				text: "Try it with\nno plants.".into(),
			},
		);
		let live = Live::default();
		assert!(
			panel(&room, &live, None, None)
				.text
				.starts_with("The agent: Try it with no plants.\n")
		);
		built(&mut room);
		assert!(
			panel(&room, &live, None, None)
				.text
				.starts_with("There's a new build")
		);
		pressed(&mut room, None, "next", "");
		assert_eq!(panel(&room, &live, None, None).text, "");
		does(
			&mut room,
			By::System,
			Action::Build {
				side: Side::After,
				state: BuildState::Building,
			},
		);
		assert_eq!(
			panel(&room, &live, None, None).caption,
			"Step 2 of 2 · After · Building the newest version"
		);
	}

	#[test]
	fn the_end_asks_first_and_wants_a_reason_for_changes() {
		let mut room = room();
		let live = Live::default();
		pressed(&mut room, None, "next", "");
		let doing = pressed(&mut room, None, "finish", "");
		let ending = panel(&room, &live, doing, None);
		assert_eq!(
			labels(&ending.buttons),
			["Back", "Ask for changes", "Approve"]
		);
		assert_eq!(room.decision(), None, "nothing is decided yet");

		let doing = pressed(&mut room, doing, "changes", "");
		let problem = missing(&room, "ask", "");
		assert!(problem.is_some());
		let asking = panel(&room, &live, doing, problem);
		assert_eq!(asking.text, "Say what has to change before this can go in.");
		assert!(asking.field.is_some());
		pressed(&mut room, doing, "ask", "The list is too long");
		assert_eq!(room.decision().unwrap().verdict, Verdict::NeedsWork);
		let after = panel(&room, &live, None, None);
		assert!(after.text.starts_with("You asked for changes."));
		assert_eq!(labels(&after.buttons), ["Back", "Comment"]);

		// A new build is something to decide about again.
		built(&mut room);
		let again = panel(&room, &live, None, None);
		assert_eq!(labels(&again.buttons), ["Back", "Comment", "Finish"]);
		pressed(&mut room, Some(Doing::Ending), "approve", "");
		assert!(room.is_approved());
	}

	#[test]
	fn a_review_without_a_tour_says_what_is_different() {
		let room = Room::default();
		let difference = Difference {
			what: What::Added,
			label: "“Save” button".into(),
			details: Vec::new(),
			before: None,
			after: None,
			count: 1,
		};
		let live = Live {
			screen: Some(Screen {
				route: Some("/".into()),
				differences: vec![difference.clone(), difference],
			}),
			..Live::default()
		};
		let shown = panel(&room, &live, None, None);
		assert_eq!(shown.caption, "Review · After");
		assert_eq!(shown.text, "2 things are different on this screen.");
		assert_eq!(labels(&shown.buttons), ["Comment", "Finish"]);
	}
}
