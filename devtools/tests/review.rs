//! The review page on the headless backend: the tour, the two versions, what
//! is different, notes, and how a review ends. Every screen renders with
//! classes the toolkit supports, and every control asks for what it says.

use leptoskit::native::NativeKind;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SourceLocation;
use leptoskit_devtools_ui::review;
use leptoskit_devtools_ui::review::Layout;
use leptoskit_devtools_ui::review::Model;
use leptoskit_devtools_ui::review::Phase;
use leptoskit_devtools_ui::review::Tab;
use leptoskit_devtools_ui::review::browser;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Change;
use leptoskit_review::Device;
use leptoskit_review::Difference;
use leptoskit_review::Links;
use leptoskit_review::Live;
use leptoskit_review::Media;
use leptoskit_review::Opening;
use leptoskit_review::Pin;
use leptoskit_review::Review;
use leptoskit_review::Room;
use leptoskit_review::Screen;
use leptoskit_review::Side;
use leptoskit_review::Stop;
use leptoskit_review::Update;
use leptoskit_review::Verdict;
use leptoskit_review::What;
use leptoskit_testing::Finder;
use leptoskit_testing::WidgetTester;

fn stop(title: &str, route: &str) -> Stop {
	Stop {
		title: title.into(),
		changed: format!("What changed in {title}."),
		tries: vec!["Press the button.".into()],
		route: Some(route.into()),
		..Stop::default()
	}
}

fn room() -> Room {
	let mut room = Room::default();
	let mut settings = stop("Settings", "/settings");
	settings.media = vec![
		Media {
			file: "slow.mp4".into(),
			caption: "On a slow network".into(),
			side: Side::After,
		},
		Media {
			file: "old.png".into(),
			..Media::default()
		},
	];
	room.act(
		By::Agent,
		1,
		Action::Plan {
			review: Box::new(Review {
				title: "A calmer home".into(),
				summary: "Fewer things ask for attention.".into(),
				change: Change {
					pull_request: Some(12),
					branch: Some("calmer-home".into()),
					base: "0123456789abcdef".into(),
					files: vec!["src/home.rs".into()],
					..Change::default()
				},
				stops: vec![stop("Home", "/"), settings],
			}),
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

	room
}

fn device(side: Side, route: &str) -> Device {
	Device {
		session: SessionId::new(format!("{side}-session")),
		side,
		platform: Platform::Web,
		name: None,
		route: Some(route.into()),
		navigates: true,
	}
}

fn pin() -> Pin {
	Pin {
		side: Side::After,
		label: "“Water a plant” button".into(),
		key: MatchKey::new("src/home.rs:42:5#0"),
		kind: "Button".into(),
		component: None,
		source: Some(SourceLocation {
			file: "src/home.rs".into(),
			line: 42,
			column: 5,
		}),
		classes: Vec::new(),
		route: Some("/".into()),
		platform: Platform::Web,
	}
}

fn live() -> Live {
	let difference = |what, label: &str, details: &[&str]| Difference {
		what,
		label: label.into(),
		details: details.iter().map(|&detail| detail.to_owned()).collect(),
		before: None,
		after: None,
		count: 1,
	};
	Live {
		devices: vec![device(Side::Before, "/"), device(Side::After, "/")],
		screen: Some(Screen {
			route: Some("/".into()),
			differences: vec![
				difference(
					What::Changed,
					"“Water a plant” button",
					&["background: indigo-500 → emerald-500"],
				),
				difference(What::Added, "“The ferns are thirsty.”", &[]),
			],
		}),
		outline: true,
		in_step: true,
		..Live::default()
	}
}

/// Opens the page on `room`, after `change`.
fn open(room: Room, change: impl FnOnce(&mut Model)) -> WidgetTester {
	open_sized(room, 1280.0, 860.0, change)
}

fn open_sized(
	room: Room,
	width: f32,
	height: f32,
	change: impl FnOnce(&mut Model),
) -> WidgetTester {
	review::update(|model| {
		*model = Model::default();
		model.open(Opening {
			room,
			live: live(),
			links: Links {
				guide: "http://192.168.1.20:7350/r/token".into(),
				before: "http://192.168.1.20:7350/r/token/before".into(),
				after: "http://192.168.1.20:7350/r/token/after".into(),
				shared: true,
				..Links::default()
			},
		});
		change(model);
	});
	let _ = browser::take_asked();
	WidgetTester::new(review::view::page, width, height).unwrap()
}

fn acted() -> Vec<Action> {
	browser::take_asked()
		.into_iter()
		.filter_map(|ask| match ask {
			Ask::Act { action } => Some(action),
			_ => None,
		})
		.collect()
}

fn shows(tester: &WidgetTester, text: &str) -> bool {
	!tester.find_all(&Finder::text(text)).is_empty()
}

#[test]
fn the_page_says_when_the_review_is_not_there() {
	review::update(|model| {
		*model = Model {
			phase: Phase::Refused("open the review's link first".into()),
			..Model::default()
		};
	});
	let tester = WidgetTester::new(review::view::page, 800.0, 600.0).unwrap();
	assert!(shows(&tester, "The review isn't answering"));
}

#[test]
fn the_tour_opens_at_its_first_stop() {
	let tester = open(room(), |_| ());

	for text in [
		"A calmer home",
		"Pull request 12 · 1 file · compared with 0123456",
		"Fewer things ask for attention.",
		"Step 1 of 2",
		"What changed in Home.",
		"Press the button.",
		"Settings",
	] {
		assert!(shows(&tester, text), "{text}");
	}

	assert!(!shows(&tester, "What changed in Settings."));
}

#[test]
fn the_next_step_and_any_other_are_one_press_away() {
	let mut tester = open(room(), |_| ());
	tester.tap(&Finder::text("Next step")).unwrap();
	tester.tap(&Finder::label("Step 2: Settings")).unwrap();
	let there = Action::Go {
		stop: "settings".into(),
	};
	assert_eq!(acted(), [there.clone(), there]);
}

#[test]
fn a_stop_shows_its_pictures_and_videos() {
	let mut room = room();
	room.act(
		By::Reviewer,
		3,
		Action::Go {
			stop: "settings".into(),
		},
	)
	.unwrap();
	let tester = open(room, |_| ());
	assert!(shows(&tester, "Play the video (After: On a slow network)"));
	assert!(shows(&tester, "Before"));
	assert!(!shows(&tester, "Next step"), "it is the last");
}

#[test]
fn either_version_or_both_can_be_shown() {
	let mut tester = open(room(), |_| ());
	tester.tap(&Finder::text("Side by side")).unwrap();
	assert_eq!(review::peek(|model| model.layout), Layout::Both);
	tester
		.tap(&Finder::role(NativeKind::Button, "Before"))
		.unwrap();
	assert_eq!(review::peek(|model| model.layout), Layout::One);
	assert_eq!(acted(), [Action::Show { side: Side::Before }]);
}

#[test]
fn both_versions_take_the_same_place() {
	let frame = |room: Room, side: Side| {
		open(room, |_| ())
			.find(&Finder::test_id(browser::slot(side)))
			.unwrap()
			.frame
	};
	let after = frame(room(), Side::After);
	let mut room = room();
	room.act(By::Reviewer, 3, Action::Show { side: Side::Before })
		.unwrap();
	assert_eq!(frame(room, Side::Before), after);
	assert!(after.width > 700.0 && after.height > 600.0, "{after:?}");
}

#[test]
fn what_is_different_is_listed_and_pointed_at() {
	let mut tester = open(room(), |_| ());
	assert!(shows(&tester, "background: indigo-500 → emerald-500"));
	let row = Finder::label("New: “The ferns are thirsty.”. Show it in the app");
	tester.tap(&row).unwrap();
	tester.tap(&row).unwrap();
	assert_eq!(
		browser::take_asked(),
		[
			Ask::PointAt {
				difference: Some(1)
			},
			Ask::PointAt { difference: None },
		]
	);
}

#[test]
fn versions_on_different_screens_are_not_compared() {
	let tester = open(room(), |model| {
		model.live.screen = None;
		model.live.devices[1].route = Some("/kit".into());
	});
	assert!(shows(
		&tester,
		"The versions are on different screens: / before, and /kit after. Open the same one in both to compare them."
	));
}

#[test]
fn an_app_that_reports_nothing_says_how_it_could() {
	let tester = open(room(), |model| model.live = Live::default());
	assert!(shows(
		&tester,
		"The app doesn't say what it shows, so what's different can't be listed. It does once it's built with its devtools feature, as new projects are."
	));
}

#[test]
fn a_comment_is_about_the_element_that_was_tapped() {
	let mut tester = open(room(), |_| ());
	tester.tap(&Finder::text("Comment")).unwrap();
	assert_eq!(browser::take_asked(), [Ask::Point { on: true }]);
	assert!(shows(&tester, "Tap what it's about…"));

	let picked = Live {
		picked: Some(pin()),
		..live()
	};
	assert!(review::receive(Update::Live {
		live: Box::new(picked),
	}));
	tester.pump();
	assert!(shows(&tester, "About the “Water a plant” button"));
	assert!(shows(&tester, "src/home.rs:42"));

	review::edit_draft("Make it blue again");
	tester.pump();
	tester.tap(&Finder::text("Send to the agent")).unwrap();
	assert_eq!(
		acted(),
		[Action::Note {
			text: "Make it blue again".into(),
			stop: Some("home".into()),
			pin: Some(Box::new(pin())),
		}]
	);
	assert_eq!(review::peek(|model| model.tab), Tab::Notes);
	assert!(review::peek(|model| model.draft.is_empty()));
}

#[test]
fn notes_show_what_the_agent_answered() {
	let mut room = room();
	let note = room
		.act(
			By::Reviewer,
			3,
			Action::Note {
				text: "Make it blue again".into(),
				stop: Some("home".into()),
				pin: Some(Box::new(pin())),
			},
		)
		.unwrap()
		.seq;
	room.act(
		By::Agent,
		4,
		Action::Answer {
			note,
			text: "It is blue now.".into(),
			done: true,
		},
	)
	.unwrap();
	let tester = open(room, |model| model.tab = Tab::Notes);

	for text in [
		"Make it blue again",
		"About the “Water a plant” button",
		"After · / · src/home.rs:42",
		"At “Home”",
		"The agent",
		"It is blue now.",
		"Done",
	] {
		assert!(shows(&tester, text), "{text}");
	}
}

#[test]
fn a_mark_can_be_taken_back() {
	let mut room = room();
	let mut tester = open(room.clone(), |_| ());
	tester.tap(&Finder::text("Looks good")).unwrap();
	assert_eq!(
		acted(),
		[Action::Mark {
			stop: "home".into(),
			verdict: Some(Verdict::Good),
		}]
	);

	room.act(
		By::Reviewer,
		3,
		Action::Mark {
			stop: "home".into(),
			verdict: Some(Verdict::Good),
		},
	)
	.unwrap();
	let mut tester = open(room, |_| ());
	tester.tap(&Finder::text("Looks good")).unwrap();
	assert_eq!(
		acted(),
		[Action::Mark {
			stop: "home".into(),
			verdict: None,
		}]
	);
}

#[test]
fn asking_for_changes_takes_words_or_notes() {
	let mut tester = open(room(), |_| ());
	tester.tap(&Finder::text("Ask for changes")).unwrap();
	assert!(shows(
		&tester,
		"Say what has to change before this can go in."
	));
	review::edit_reason(" Too green ");
	tester.pump();
	tester.tap(&Finder::text("Ask for changes")).unwrap();
	assert_eq!(
		acted(),
		[Action::Decide {
			verdict: Verdict::NeedsWork,
			text: "Too green".into(),
		}]
	);
}

#[test]
fn an_approval_is_of_the_build_you_saw() {
	let mut room = room();
	room.act(
		By::Reviewer,
		3,
		Action::Decide {
			verdict: Verdict::Good,
			text: String::new(),
		},
	)
	.unwrap();
	let tester = open(room.clone(), |_| ());
	assert!(shows(&tester, "You approved this."));
	assert!(!shows(&tester, "Approve"));

	room.act(
		By::System,
		4,
		Action::Build {
			side: Side::After,
			state: BuildState::Ready,
		},
	)
	.unwrap();
	let tester = open(room, |_| ());
	assert!(shows(&tester, "Approve"));
}

#[test]
fn a_build_that_failed_says_why_and_keeps_the_last_one() {
	let mut room = room();
	room.act(
		By::System,
		3,
		Action::Build {
			side: Side::After,
			state: BuildState::Failed {
				reason: "error: expected `;`".into(),
			},
		},
	)
	.unwrap();
	let tester = open(room, |_| ());
	assert!(shows(&tester, "error: expected `;`"));
	assert!(shows(
		&tester,
		"The newest build failed; this is the one before"
	));
}

#[test]
fn the_codes_open_the_review_and_each_version_elsewhere() {
	let mut tester = open(room(), |_| ());
	tester.tap(&Finder::text("Open on a phone")).unwrap();

	for text in ["This review", "Before, by itself", "After, by itself"] {
		assert!(shows(&tester, text), "{text}");
	}

	tester.tap(&Finder::text("Close")).unwrap();
	assert!(!shows(&tester, "This review"));
}

#[test]
fn a_phone_can_go_on_in_the_app() {
	let on_phone = |app: Option<&str>| {
		let app = app.map(str::to_owned);
		open_sized(room(), 390.0, 844.0, move |model| {
			model.on_phone = true;
			model.links.app = app;
		})
	};
	assert!(shows(
		&on_phone(Some("leptoskit://open?url=")),
		"Open in the app"
	));
	// Without `--phone` there is no app to open, and a computer has none.
	assert!(!shows(&on_phone(None), "Open in the app"));
	let computer = open(room(), |model| {
		model.links.app = Some("leptoskit://open".into())
	});
	assert!(!shows(&computer, "Open in the app"));
}

#[test]
fn on_a_phone_the_app_fills_the_screen() {
	let mut tester = open_sized(room(), 390.0, 844.0, |_| ());
	let app = |tester: &WidgetTester| {
		tester
			.find(&Finder::test_id(browser::slot(Side::After)))
			.unwrap()
			.frame
	};
	let folded = app(&tester);
	assert!(folded.width >= 390.0 && folded.height > 640.0, "{folded:?}");
	assert!(shows(&tester, "1 of 2 · Home"));

	tester.tap(&Finder::label("Open the guide")).unwrap();
	assert!(app(&tester).height < 300.0);
	assert!(shows(&tester, "What changed in Home."));
}
