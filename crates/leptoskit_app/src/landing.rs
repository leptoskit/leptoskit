//! The public site's content uses the same component builders as the apps,
//! and its motion uses the same declarative [`Motion`] they do: entrances
//! when the page loads, and choreography that follows scrolling.
use std::time::Duration;

use leptoskit::native::Live;
use leptoskit::native::Role;
use leptoskit::prelude::*;

pub const REPOSITORY: &str = "https://github.com/leptoskit/leptoskit";

/// Which site renders. Both share the landing page's design, sections, and
/// live component example; only console entry points and hosted-service copy
/// differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	/// The public website: documentation and source links only. It offers no
	/// console, account, or checkout action because the public artifact has
	/// no backend to sign into.
	Public,
	/// The operator-hosted pilot, which also serves the management console
	/// and its API from the same origin.
	Hosted,
}

/// How a platform's window looks, for its drawing on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
	Browser,
	Phone,
	Window,
	Terminal,
}

/// One platform the same component tree renders on, and the widgets it
/// renders as: the container, the heading, the text, and the button.
struct Platform {
	id: &'static str,
	name: &'static str,
	toolkit: &'static str,
	/// Where the platform stands, as the docs' maturity table says.
	status: &'static str,
	form: Form,
	widgets: [&'static str; 4],
}

/// Every platform, in the order the stage visits them. The widget names are
/// what each renderer creates for `View`, `Heading`, `Text`, and `Button`.
const PLATFORMS: [Platform; 8] = [
	Platform {
		id: "web",
		name: "Web",
		toolkit: "HTML and the DOM",
		status: "in production",
		form: Form::Browser,
		widgets: ["<div>", "<h3>", "<span>", "<button>"],
	},
	Platform {
		id: "ios",
		name: "iOS",
		toolkit: "UIKit",
		status: "in development",
		form: Form::Phone,
		widgets: ["UIView", "UILabel", "UILabel", "UIButton"],
	},
	Platform {
		id: "android",
		name: "Android",
		toolkit: "Android views",
		status: "in development",
		form: Form::Phone,
		widgets: ["FrameLayout", "TextView", "TextView", "Button"],
	},
	Platform {
		id: "macos",
		name: "macOS",
		toolkit: "AppKit",
		status: "in development",
		form: Form::Window,
		widgets: ["NSView", "NSTextField", "NSTextField", "NSButton"],
	},
	Platform {
		id: "windows",
		name: "Windows",
		toolkit: "Win32",
		status: "in development",
		form: Form::Window,
		widgets: ["child window", "STATIC", "STATIC", "BUTTON"],
	},
	Platform {
		id: "linux",
		name: "Linux",
		toolkit: "GTK 4",
		status: "in development",
		form: Form::Window,
		widgets: ["GtkWidget", "GtkLabel", "GtkLabel", "GtkButton"],
	},
	Platform {
		id: "terminal",
		name: "Terminal",
		toolkit: "terminal cells",
		status: "in development",
		form: Form::Terminal,
		widgets: [
			"a box of cells",
			"a line of text",
			"a line of text",
			"[ One more idea ]",
		],
	},
	Platform {
		id: "harmonyos",
		name: "HarmonyOS",
		toolkit: "ArkUI",
		status: "experimental",
		form: Form::Phone,
		widgets: ["Stack", "Text", "Text", "Button"],
	},
];

/// The example component a line at a time, as builder calls, each with the
/// index in [`Platform::widgets`] of the widget the call adds. The hero's card
/// and the stage's map both show it.
const TREE_LINES: [(&str, usize); 4] = [
	("View()", 0),
	("  .child(Heading(3, \"Little wins\"))", 1),
	("  .child(Text(shipped))", 2),
	("  .child(Button(\"One more idea\"))", 3),
];

/// The live example's code, as the source panel shows it.
const SOURCE: &str = "let count = RwSignal::new(0);
let shipped = count.get();
let ideas = match shipped {
  1 => \"idea\",
  _ => \"ideas\",
};
let pop = Motion::enter(
  Pose::new().scale(1.35),
)
.spring(Spring::BOUNCY)
.key(shipped);

View()
  .child(Heading(3, \"Little wins\"))
  .child(
    Text(format!(
      \"{shipped} {ideas} shipped\"
    ))
    .motion(pop),
  )
  .child(
    Button(\"One more idea\")
      .on_press(move || {
        count.update(|n| *n += 1);
      }),
  )";

/// The kind of each piece of Rust in `code`, for the docs' token colours:
/// `k` keywords, `s` strings, `n` numbers and constants, `t` types, `f`
/// calls, `a` macros, `p` punctuation and operators, and `None` for names
/// and spaces. Enough Rust for the page's own example, not a highlighter.
fn tokens(code: &str) -> Vec<(Option<&'static str>, &str)> {
	const KEYWORDS: [&str; 5] = ["let", "match", "move", "fn", "mut"];
	let bytes = code.as_bytes();
	let mut pieces: Vec<(Option<&'static str>, &str)> = Vec::new();
	let mut at = 0;

	while at < bytes.len() {
		let start = at;
		let byte = bytes[at];
		let kind = if byte == b'"' {
			at += 1;

			while at < bytes.len() && bytes[at] != b'"' {
				at += if bytes[at] == b'\\' { 2 } else { 1 };
			}

			at = (at + 1).min(bytes.len());
			Some("s")
		} else if byte.is_ascii_digit() {
			while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'.') {
				at += 1;
			}

			Some("n")
		} else if byte.is_ascii_alphabetic() || byte == b'_' {
			while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
				at += 1;
			}

			let word = &code[start..at];

			if KEYWORDS.contains(&word) {
				Some("k")
			} else if bytes.get(at) == Some(&b'!') {
				at += 1;
				Some("a")
			} else if word.len() > 1 && word.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
				Some("n")
			} else if byte.is_ascii_uppercase() {
				Some("t")
			} else if bytes.get(at) == Some(&b'(') {
				Some("f")
			} else {
				None
			}
		} else if byte.is_ascii_whitespace() {
			while at < bytes.len() && bytes[at].is_ascii_whitespace() {
				at += 1;
			}

			None
		} else {
			// Punctuation, one character at a time (all of it ASCII here).
			at += code[at..].chars().next().map_or(1, char::len_utf8);
			Some("p")
		};

		let piece = &code[start..at];

		match pieces.last_mut() {
			// Runs of one kind join, so the page holds a span a token.
			Some((last, text)) if *last == kind && (kind.is_none() || kind == Some("p")) => {
				let from = text.as_ptr() as usize - code.as_ptr() as usize;
				*text = &code[from..at];
			}

			_ => pieces.push((kind, piece)),
		}
	}

	pieces
}

/// The live example's source in the docs' token colours, each token a run
/// of text with its kind in `data-tok`.
fn source_code() -> Element {
	tokens(SOURCE)
		.into_iter()
		.fold(View().id("source-code"), |code, (kind, piece)| {
			let run = Text(piece);
			code.child(match kind {
				Some(kind) => run.data("tok", kind),
				None => run,
			})
		})
}

/// The example component's tree, a call a line.
fn tree() -> String {
	TREE_LINES.map(|(code, _)| code).join("\n")
}

/// The stage's scroll timeline, which every part of the morph follows.
const STAGE: &str = "stage";

/// How much of the stage's scroll each change of platform takes: about a
/// sixth of a turn for the wipe, so a scroll that stops anywhere (a key's
/// page, a dragged scrollbar) mostly stops on a scene at rest.
const CHANGE: f32 = 0.02;

/// How much of it a label takes to swap: a few pixels of scroll, so a
/// reader who stops anywhere sees one platform's words whole, never two
/// sets half faded.
const SWAP: f32 = CHANGE / 16.0;

fn ms(millis: u64) -> Duration {
	Duration::from_millis(millis)
}

/// Where on the stage's timeline the change to platform `index` is
/// centered. The first platform is there from the start.
fn change_at(index: usize) -> f32 {
	index as f32 / PLATFORMS.len() as f32
}

/// A pose `index`'s part of the stage takes while another platform shows,
/// before (`ahead`) or after it.
fn offstage(ahead: bool) -> Pose {
	Pose::new().opacity(0.0).y(if ahead { 4.0 } else { -4.0 })
}

/// Shows something only while platform `index` is on stage: it arrives
/// with that platform's change and leaves with the next. The outgoing label
/// is gone before the incoming one starts, so a reader who stops scrolling
/// mid-change never sees two labels on top of each other.
fn while_on_stage(index: usize) -> Motion {
	let last = PLATFORMS.len() - 1;
	let arrive = change_at(index);
	let leave = change_at(index + 1);
	let mut poses = Vec::with_capacity(6);

	if index > 0 {
		poses.extend([
			(0.0, offstage(true)),
			(arrive, offstage(true)),
			(arrive + SWAP, Pose::REST),
		]);
	} else {
		poses.push((0.0, Pose::REST));
	}

	if index < last {
		poses.extend([
			(leave - SWAP, Pose::REST),
			(leave, offstage(false)),
			(1.0, offstage(false)),
		]);
	} else {
		poses.push((1.0, Pose::REST));
	}

	Motion::keyframes(poses)
		.easing(Easing::Linear)
		.follow(STAGE, ViewRange::contain())
}

/// The ink under a platform's name: drawn in from the left when the
/// platform arrives, and wiped away to the right when it leaves.
fn underline_on_stage(index: usize) -> Motion {
	let last = PLATFORMS.len() - 1;
	let arrive = change_at(index);
	let leave = change_at(index + 1);
	let hidden = Pose::new().clip(Inset::from_left(0.0));
	let gone = Pose::new().clip(Inset::from_right(0.0));
	let shown = Pose::new().clip(Inset::NONE);
	let mut poses = Vec::with_capacity(6);

	if index > 0 {
		poses.extend([
			(0.0, hidden),
			(arrive, hidden),
			(arrive + CHANGE / 2.0, shown),
		]);
	} else {
		poses.push((0.0, shown));
	}

	if index < last {
		poses.extend([(leave - CHANGE / 2.0, shown), (leave, gone), (1.0, gone)]);
	} else {
		poses.push((1.0, shown));
	}

	Motion::keyframes(poses)
		.easing(Easing::Linear)
		.follow(STAGE, ViewRange::contain())
}

/// A platform's whole scene is drawn over the one before it, from the left,
/// as its change begins.
fn wipe_on_stage(index: usize) -> Motion {
	let at = change_at(index);
	let hidden = Pose::new().clip(Inset::from_left(0.0));
	Motion::keyframes([
		(0.0, hidden),
		(at - CHANGE / 2.0, hidden),
		(at + CHANGE / 2.0, Pose::new().clip(Inset::NONE)),
		(1.0, Pose::new().clip(Inset::NONE)),
	])
	.easing(Easing::InOut)
	.follow(STAGE, ViewRange::contain())
}

/// A part of a scene that settles into place just behind its scene's wipe,
/// `lag` of a change later.
fn settle_on_stage(index: usize, from: Pose, lag: f32) -> Motion {
	let at = change_at(index) - CHANGE / 2.0 + lag * CHANGE;
	Motion::keyframes([(0.0, from), (at, from), (at + CHANGE, Pose::REST)])
		.follow(STAGE, ViewRange::contain())
}

/// Rises into place as the page loads. Only the position moves: the copy is
/// readable from the first paint, so the largest text never waits on motion.
fn rise(delay: u64) -> Motion {
	Motion::enter(Pose::new().y(22.0))
		.spring(Spring::GENTLE)
		.delay(ms(delay))
}

/// Moves into place as it scrolls into view; `column` starts a little later
/// for things side by side.
fn arrive(from: Pose, column: usize) -> Motion {
	let start = 0.08 * column as f32;
	Motion::enter(from).in_view(ViewRange::new(
		ViewPhase::Entry,
		start,
		ViewPhase::Entry,
		(0.7 + start).min(1.0),
	))
}

/// The release the site describes, as major.minor: "0.4".
fn release() -> &'static str {
	let version = env!("CARGO_PKG_VERSION");
	version
		.match_indices('.')
		.nth(1)
		.map_or(version, |(at, _)| &version[..at])
}

fn text(id: &str, content: &str) -> Element {
	Text(content).id(id)
}

/// A paragraph of plain prose: a `<p>` on the web, so a screen reader's
/// move-by-paragraph stops at it.
fn paragraph(id: &str, content: &str) -> Element {
	prose(content).id(id)
}

/// Prose with commands and file names in it: each `` `…` `` part is set as
/// code (`data-code`), so `leptoskit infra` reads as a command, not as a word that
/// starts with a capital I.
///
/// Every run is a span of its own (`data-run`; plain text would join the
/// parent's own text, ahead of the code), and landing.css flows them inline
/// as one paragraph (`data-prose`). It is a paragraph (`<p>`) for assistive
/// technology too, so a screen reader can move by paragraphs.
fn prose(content: &str) -> Element {
	let mut element = View().role(Role::Paragraph).data("prose", "");

	for (index, part) in content.split('`').enumerate() {
		if part.is_empty() {
			continue;
		}

		let piece = Text(part);
		element = element.child(if index % 2 == 1 {
			piece.data("code", "")
		} else {
			piece.data("run", "")
		});
	}

	element
}

/// A link whose arrow is drawn for the eye only: `→` stays on the site, `↗`
/// leaves it, and `↓` moves down the page. Screen readers hear the words,
/// and for `↗` that the link leaves the site ("GitHub, external").
fn link(id: &str, label: &str, href: &str) -> Element {
	let words = label.trim_end_matches(|c: char| c.is_whitespace() || "→↗↓".contains(c));
	let name = if label.ends_with('↗') {
		format!("{words}, external")
	} else {
		words.to_owned()
	};

	Pressable(name)
		.id(id)
		.href(href)
		.child(Text(keep_arrow(label)))
}

/// `label` with its trailing arrow bound to the last word by a no-break
/// space, so a wrapped link never leaves its arrow alone on a line.
fn keep_arrow(label: &str) -> String {
	match label.char_indices().last() {
		Some((at, arrow)) if "→↗↓".contains(arrow) => {
			let words = label[..at].trim_end();
			// The same gap as before, in no-break spaces.
			let gap = label[words.len()..at].chars().count().max(1);
			format!("{words}{}{arrow}", "\u{a0}".repeat(gap))
		}

		_ => label.to_owned(),
	}
}

/// A section's eyebrow, title, and description. Each `\n`-separated line of
/// the title is a block of its own, so a line too long for the column wraps
/// evenly rather than leaving one word behind. Its id keeps it an element of
/// its own rather than text joined into the heading's, and the space after
/// it keeps the lines apart for assistive technology.
fn intro(id: &str, eyebrow: &str, title: &str, description: &str) -> Element {
	View()
		.id(id)
		.class("gap-5")
		.child(
			text(&format!("{id}-eyebrow"), eyebrow)
				.motion(arrive(Pose::new().x(-16.0).clip(Inset::from_left(0.0)), 0)),
		)
		.child(
			Heading(2, "")
				.id(format!("{id}-title"))
				.children(
					title.split('\n').enumerate().map(|(index, line)| {
						text(&format!("{id}-title-{index}"), &format!("{line} "))
					}),
				)
				.motion(arrive(Pose::new().y(48.0).clip(Inset::from_bottom(0.0)), 1)),
		)
		.child(
			prose(description)
				.id(format!("{id}-description"))
				.motion(arrive(Pose::new().y(28.0), 2)),
		)
}

pub fn screen(mode: Mode) -> Element {
	View()
		.id("site")
		.child(link("skip", "Skip to content", "#main"))
		.child(header(mode))
		.child(
			View()
				.role(Role::Main)
				.id("main")
				// The skip link moves focus here, not only the scroll.
				.tab_index(-1)
				.child(hero())
				.child(stage())
				.child(studio())
				.child(proof())
				.child(workflow())
				.child(capabilities())
				.child(cloud(mode))
				.child(start()),
		)
		.child(footer(mode))
}

fn header(mode: Mode) -> Element {
	View()
		.role(Role::Banner)
		.id("header")
		.child(
			Pressable("leptoskit home")
				.href("/")
				.id("brand")
				.child(
					Image("/docs/assets/mark.svg")
						.id("brand-mark")
						.class("w-9 h-9")
						.aria_hidden(true)
						.motion(
							Motion::enter(Pose::new().rotate(-80.0).scale(0.4))
								.spring(Spring::BOUNCY)
								.delay(ms(120)),
						),
				)
				// One weight: the drawn face has no bold, so a heavier one
				// asked for would never show.
				.child(Text("leptoskit")),
		)
		.child(
			View()
				.role(Role::Navigation)
				.accessibility_label("Main")
				.id("nav")
				// The docs' pages come first, where a phone's row of links
				// shows them without a swipe, then the sections of this page,
				// together; the row brings the current section into sight.
				.child(link("nav-docs", "Docs", "/docs/"))
				.child(link("nav-examples", "Examples", "/docs/examples.html"))
				// A phone's row has room for the pages and "Get started"
				// only, so this page's sections are in a menu there: the
				// button, then its list, next in reading and tab order.
				// landing.mjs makes the list a popover (above the row's
				// fades), and without script the button is hidden.
				.child(
					Button("Sections")
						.id("nav-sections")
						.aria_expanded(false)
						.aria_controls(["nav-menu"]),
				)
				.child(
					View()
						.id("nav-menu")
						// A group, so its name (the button's) is read.
						.role(Role::Group)
						.aria_labelled_by(["nav-sections"])
						.child(link("menu-examples", "Examples", "/docs/examples.html"))
						.child(link("menu-tree", "Platforms", "#tree"))
						// The menu serves screens the board doesn't fit, so
						// its link lands on the section's title; the row's,
						// on a laptop, on the board itself, whole under the
						// header.
						.child(link("menu-toolkit", "Live demo", "#toolkit"))
						.child(link("menu-proof", "Benchmarks", "#proof"))
						.child(link("menu-features", "Features", "#capabilities"))
						.child(link("menu-cloud", "Deploy", "#cloud"))
						// Phones drop GitHub from the buttons above; it
						// stays in reach here (and in the footer).
						.child(link("menu-repository", "GitHub ↗", REPOSITORY))
						// The top row scrolls away with the page, so its
						// switches are here too (landing.mjs passes a press
						// on to them and keeps the words in step): the
						// lettering, and on a phone the theme.
						.child(Button("Switch to plain lettering").id("menu-lettering"))
						.child(Button("Switch to the dark theme").id("menu-theme")),
				)
				.child(link("nav-tree", "Platforms", "#tree"))
				.child(link("nav-toolkit", "Live demo", "#studio-board"))
				.child(link("nav-proof", "Benchmarks", "#proof"))
				.child(link("nav-features", "Features", "#capabilities"))
				.child(link("nav-cloud", "Deploy", "#cloud")),
		)
		.child(
			View()
				.id("header-actions")
				// In the docs' order: the repository, then the lettering and
				// the theme. The first two are a group of their own, which
				// stays in the top row where the theme moves down to the row
				// that stays in view (landing.css).
				.child(
					View()
						.id("header-top")
						.child(link("nav-github", "GitHub ↗", REPOSITORY))
						// The docs' lettering switch: every word but the brand
						// in the system's face, saved where the docs read it.
						// It is named for what it does, as the theme switch is
						// (landing.mjs keeps the name in step), and landing.css
						// writes the lettering it switches to beside "Aa".
						.child(
							Button("Aa")
								.id("nav-lettering")
								.data("lettering-toggle", "")
								.accessibility_label("Switch to plain lettering"),
						),
				)
				// landing.mjs names the theme it switches to and saves the
				// choice where the docs read it.
				.child(
					Button("Theme")
						.id("nav-theme")
						.data("theme-toggle", "")
						.accessibility_label("Switch between light and dark"),
				),
		)
		// The call to action is the header's last item, outside the actions,
		// so on narrow screens it can sit at the end of the row of links,
		// the row that stays in view.
		.child(match mode {
			Mode::Hosted => link("nav-console", "Open console →", "/console/"),
			Mode::Public => link(
				"nav-start",
				"Get started →",
				"/docs/guide/01-installation.html",
			),
		})
}

fn hero() -> Element {
	// The title is visible from the first paint: its lines only settle, so
	// the page's largest text never waits for motion.
	let settle = || {
		Motion::enter(Pose::new().y(18.0).rotate(-1.5))
			.spring(Spring::GENTLE)
			.delay(ms(40))
	};
	View()
		.id("hero")
		.child(
			View()
				.id("hero-copy")
				.child(
					text(
						"hero-eyebrow",
						"A Rust toolkit for web, mobile, desktop, and terminal apps",
					)
					.motion(rise(0)),
				)
				.child(
					Heading(1, "")
						.id("hero-title")
						.stagger(ms(90))
						.child(text("hero-line-1", "One tree. ").motion(settle()))
						.child(text("hero-line-2", "Every screen. ").motion(settle()))
						.child(text("hero-line-3", "Your cloud.").motion(settle())),
				)
				.child(
					View().id("hero-underline").aria_hidden(true).motion(
						Motion::enter(Pose::new().clip(Inset::from_left(0.0)))
							.duration(ms(500))
							.delay(ms(150))
							.easing(Easing::InOut),
					),
				)
				.child(
					paragraph(
						"hero-description",
						"Write your interface once, as one tree of components, and watch it \
						 become real native widgets on every screen — with the backend and the \
						 deployment in the same Rust codebase.",
					)
					.motion(rise(220)),
				)
				.child(
					View()
						.id("hero-actions")
						.motion(rise(320))
						.child(link(
							"hero-primary",
							"Get started →",
							"/docs/guide/01-installation.html",
						))
						// The second action needs nothing installed: the
						// playground runs the toolkit in the browser.
						.child(link("hero-secondary", "Try it in your browser →", "/play/")),
				)
				.child(
					View()
						.id("hero-install")
						.motion(rise(380))
						.child(text("hero-install-prompt", "$").aria_hidden(true))
						// Each word of the command is a run of its own, so a
						// narrow phone wraps it between words, never inside
						// `--locked`.
						.child(
							Text("")
								.id("hero-install-command")
								.data("prose", "")
								.children(
									// Each word never breaks; the spaces between
									// them, outside the words, are where it wraps.
									[
										"cargo",
										" ",
										"install",
										" ",
										"leptoskit_cli",
										" ",
										"--locked",
									]
									.map(|run| {
										let text = Text(run).data("run", "");
										if run == " " {
											text
										} else {
											text.data("word", "")
										}
									}),
								),
						)
						// landing.mjs copies the command and says so; without
						// a script the button hides.
						.child(
							Button("Copy")
								.id("hero-install-copy")
								.accessibility_label("Copy the install command"),
						),
				)
				.child(
					View()
						.id("hero-note")
						.motion(rise(420))
						// Two quiet rows under the install line: the links on
						// (a Rust reader's first question, answered, and the
						// tour of the platforms below), then the facts (the
						// version, the licence, where the platforms stand).
						// Each scene's caption and its "Platform details" say
						// more about the platforms.
						.child(
							View()
								.id("hero-links")
								.child(link(
									"hero-compare",
									"Not Leptos, not a web view: how it compares →",
									// Beside Leptos, Dioxus, Tauri, Flutter and
									// React Native; the figures are further down
									// this page.
									"/docs/overview.html#how-it-compares",
								))
								.child(link("hero-tour", "See it on every platform ↓", "#tree")),
						)
						.child(
							View()
								.role(Role::Paragraph)
								.id("hero-version")
								// The phrases are items of a wrapping row, and
								// landing.css draws the dot between two of them
								// in the gap, hiding the one that would start a
								// line: no line ends or starts on a dot. Where
								// things stand comes first, on a line of its
								// own ("Native in development" alone on a last
								// line read as an afterthought), and the
								// version and the licence take the next
								// (landing.css breaks the row between them).
								// The status names browser extensions, the
								// other target in production, and is two
								// phrases, so a phone breaks it between them.
								.child(
									Text("Web and browser extensions in production")
										.id("hero-status"),
								)
								.child(Text("Native in development").id("hero-native"))
								// The version leads to its release notes.
								.child(link(
									"hero-release",
									&format!("Version {} ↗", release()),
									&format!("{REPOSITORY}/releases"),
								))
								.child(Text("Unlicense").id("hero-license")),
						),
				),
		)
		.child(fan())
}

/// One component tree in front, and the screens it becomes fanned out
/// behind it. Each card jumps to its platform on the stage; the stage's own
/// platform list is the keyboard's way there.
fn fan() -> Element {
	// The cards open without overshoot: a bouncy swing carried the outer
	// cards past the screen's edge on a laptop for a moment.
	let swing = || {
		Motion::enter(Pose::new().rotate(0.0).scale(0.94))
			.spring(Spring::GENTLE)
			.delay(ms(120))
	};
	View()
		.id("hero-fan")
		.aria_hidden(true)
		.child(
			View()
				.id("fan-cards")
				.stagger(ms(25))
				.children(PLATFORMS.iter().map(|platform| {
					Pressable(format!("See {} on the stage", platform.name))
						.id(format!("fan-{}", platform.id))
						.href(format!("#on-{}", platform.id))
						.tab_index(-1)
						.motion(swing())
						.child(device("fan", platform, None))
						.child(text(&format!("fan-{}-name", platform.id), platform.name))
				})),
		)
		.child(
			View()
				.id("fan-tree")
				.motion(
					Motion::enter(Pose::new().y(-70.0).rotate(-9.0))
						.spring(Spring::BOUNCY)
						.delay(ms(160)),
				)
				.child(text("fan-tree-label", "One component tree"))
				.child(text("fan-tree-code", &tree())),
		)
}

/// A drawing of the example component as `platform` shows it: its window
/// or device, and the heading, text, and button inside. On the stage, at
/// `turn`, the parts land one after another behind the scene's wipe, the
/// button last, with a bounce.
fn device(prefix: &str, platform: &Platform, turn: Option<usize>) -> Element {
	let id = format!("{prefix}-{}-device", platform.id);
	let part = |name: &str| format!("{id}-{name}");
	let chrome = View().id(part("chrome"));

	let chrome = match platform.form {
		Form::Browser => chrome
			.child(View().id(part("dots")))
			.child(text(&part("address"), "leptoskit.dev")),
		Form::Phone => chrome
			.child(text(&part("time"), "9:41"))
			.child(View().id(part("camera"))),
		Form::Window => chrome
			.child(View().id(part("controls")))
			.child(text(&part("caption"), "Little wins")),
		Form::Terminal => chrome.child(text(&part("prompt"), "$ leptoskit dev --platform tui")),
	};
	let button = if platform.form == Form::Terminal {
		"[ One more idea ]"
	} else {
		"One more idea"
	};

	let lands = |element: Element, from: Pose, lag: f32, easing: Easing| match turn {
		Some(turn) => element.motion(settle_on_stage(turn, from, lag).easing(easing)),
		None => element,
	};

	View().id(id.clone()).child(chrome).child(
		View()
			.id(part("body"))
			.child(lands(
				text(&part("title"), "Little wins"),
				Pose::new().y(16.0).opacity(0.0),
				0.4,
				Easing::Out,
			))
			.child(lands(
				text(&part("count"), "3 ideas shipped"),
				Pose::new().y(16.0).opacity(0.0),
				0.55,
				Easing::Out,
			))
			.child(lands(
				View()
					.id(part("button"))
					.child(text(&part("label"), button)),
				Pose::new().scale(0.5).opacity(0.0),
				0.7,
				Easing::Spring(Spring::BOUNCY),
			)),
	)
}

/// The same component tree, redrawn by every platform's renderer as the
/// page scrolls past a stage. Without scroll timelines, or with reduced
/// motion, the stage lays every platform out side by side instead.
fn stage() -> Element {
	let mut stage = View().id("tree").timeline(STAGE);

	for platform in &PLATFORMS {
		stage = stage.child(View().id(format!("on-{}", platform.id)).aria_hidden(true));
	}

	stage.child(
		View()
			.id("stage")
			.child(intro(
				"stage-intro",
				"Platforms",
				"Same tree.\nDifferent worlds.",
				"One component becomes each platform’s own widgets: a `UIButton` on iOS, an \
				 `NSButton` on the Mac, a `<button>` on the web. The code never changes; the \
				 renderer does. Each screen here is a sketch of what its renderer draws, and \
				 its caption says how far along that renderer is.",
			))
			.child(widget_map())
			// The platform names come before the scenes: on a phone, where
			// the three stack, a name tapped changes the map just above it,
			// and "Skip to the live example" skips the scenes. A pinned
			// stage places each by its grid area.
			.child(ticker())
			.child(scenes())
			.child(
				View().id("stage-progress").aria_hidden(true).motion(
					Motion::keyframes([
						(0.0, Pose::new().clip(Inset::from_left(0.0))),
						(1.0, Pose::new().clip(Inset::NONE)),
					])
					.easing(Easing::Linear)
					.follow(STAGE, ViewRange::contain()),
				),
			),
	)
}

/// The component's tree beside what each platform makes of it, a call at a
/// time. It draws what the scenes' captions say, so assistive technology
/// reads the captions instead.
fn widget_map() -> Element {
	let mut map = View().id("widget-map").child(
		View()
			.id("map-head")
			.child(
				View()
					.id("map-head-code")
					.child(text("map-head-tree", "One Rust tree").aria_hidden(true)),
			)
			.child(
				View()
					.id("map-head-platforms")
					.aria_hidden(true)
					.child(text("map-head-becomes", "Becomes, on"))
					.child(swapping("map-head", |platform| platform.name.to_owned())),
			),
	);

	for (row, (code, widget)) in TREE_LINES.into_iter().enumerate() {
		let id = format!("map-row-{row}");

		map = map.child(
			View()
				.id(id.clone())
				.aria_hidden(true)
				.child(text(&format!("{id}-call"), code))
				.child(swapping(&id, move |platform| {
					platform.widgets[widget].to_owned()
				})),
		);
	}

	map
}

/// Every platform's version of one label, stacked in one place: each shows
/// only while its platform is on stage. Without motion they read as a list.
fn swapping(id: &str, label: impl Fn(&Platform) -> String) -> Element {
	View()
		.id(format!("{id}-swap"))
		.children(PLATFORMS.iter().enumerate().map(|(index, platform)| {
			Text(label(platform))
				.id(format!("{id}-{}", platform.id))
				.motion(while_on_stage(index))
		}))
}

/// Every platform's scene: its drawing of the component, and a caption
/// naming the toolkit and the widgets it makes. Each scene is drawn over the
/// one before as the stage scrolls; read in order, the captions say what the
/// stage shows.
fn scenes() -> Element {
	View()
		.id("scenes")
		// On a phone the scenes are a row that scrolls sideways (landing.mjs
		// makes it focusable there), named for a screen reader: a list, so
		// a screen reader counts the platforms and steps from one to the
		// next instead of reading one run of captions.
		.role(Role::List)
		.aria_label("Each platform’s screen")
		.children(PLATFORMS.iter().enumerate().map(|(index, platform)| {
			let id = format!("scene-{}", platform.id);
			// The first platform is on stage from the start, finished: a reader
			// who follows "See it on every platform" lands on a whole scene, not one
			// still drawing itself.
			let first = index == 0;
			let device = device("stage", platform, (!first).then_some(index)).aria_hidden(true);
			// The caption is punctuated as a sentence ("Web: HTML and the DOM,
			// in production"), so a narrow one breaks after its colon or comma,
			// never inside a part, and no line starts or ends on a bare dot.
			let whole = |part: &str| part.replace(' ', "\u{a0}");
			let caption = text(
				&format!("{id}-caption"),
				&format!(
					"{}: {}, {}",
					whole(platform.name),
					whole(platform.toolkit),
					whole(platform.status)
				),
			);
			let scene = View()
				.id(id.clone())
				.role(Role::ListItem)
				.child(if first {
					device
				} else {
					device.motion(settle_on_stage(
						index,
						Pose::new().scale(0.92).rotate(-2.0),
						0.2,
					))
				})
				.child(if first {
					caption
				} else {
					caption.motion(settle_on_stage(
						index,
						Pose::new().y(12.0).opacity(0.0),
						0.5,
					))
				})
				.child(text(
					&format!("{id}-widgets"),
					&format!(
						"View, Heading, Text, and Button become {}.",
						platform.widgets.join(", ")
					),
				));

			if index > 0 {
				scene.motion(wipe_on_stage(index))
			} else {
				scene
			}
		}))
}

/// The platforms in order, each a jump to its place on the stage. The ink
/// under a name follows whichever platform is showing.
fn ticker() -> Element {
	View()
		.id("ticker")
		.role(Role::Navigation)
		.accessibility_label("Platforms on the stage")
		.children(PLATFORMS.iter().enumerate().map(|(index, platform)| {
			Pressable(platform.name)
				.id(format!("ticker-{}", platform.id))
				.href(format!("#on-{}", platform.id))
				.child(Text(platform.name))
				.child(
					View()
						.id(format!("ticker-{}-ink", platform.id))
						.aria_hidden(true)
						.motion(underline_on_stage(index)),
				)
		}))
		.child(link(
			"ticker-more",
			"Platform details →",
			"/docs/platforms/index.html#where-each-platform-stands",
		))
		.child(link(
			"ticker-skip",
			"Skip to the live example ↓",
			"#studio-board",
		))
}

fn studio() -> Element {
	View()
		.id("toolkit")
		.child(intro(
			"studio-intro",
			"Live demo",
			"Not a mock-up.\nThe real thing.",
			"This card is leptoskit’s web renderer running the code that comes with it. \
			 Press its button and the count springs to its new value.",
		))
		.child(
			View()
				.id("studio-board")
				// It fades in where it stands: the page's links jump to it, and
				// a board still rising into place would end under the header.
				.motion(arrive(Pose::new().opacity(0.0), 0))
				// The card comes first, in reading order and on screen, with the
				// code that makes it beside or under it.
				.child(
					View()
						.id("preview-panel")
						// "· try it" holds together, and only shows where the
						// button can count (site.rs hides it without script).
						.child(
							View()
								.id("preview-caption")
								.data("prose", "")
								.child(Text("A real leptoskit component ").data("run", ""))
								.child(Text("· try it").id("preview-try")),
						)
						// The static preview waits for the Wasm event handlers:
						// landing.mjs marks its button unavailable, which keeps
						// it focusable, and focusing it starts the load.
						.child(View().id("live-demo").child(demo(RwSignal::new(0))))
						// Shown only without script (site.rs), where the button
						// can't count: said beside it, not at the page's end.
						.child(text(
							"preview-nojs",
							"This example needs JavaScript to count. The docs and every link \
							 work without it.",
						))
						.child(paragraph(
							"preview-note",
							"It runs in your browser with WebAssembly and changes only local \
							 state. Native builds draw the same tree with their platform’s widgets. \
							 Its signals come from leptoskit’s own reactive core: it isn’t built \
							 on Leptos.",
						))
						// The docs' examples switch between the web build and
						// the same screens rendered as real AppKit views.
						.child(link(
							"preview-native",
							"See the screens as native macOS views →",
							"/docs/examples.html#app-screens",
						)),
				)
				.child(
					View()
						.id("source-panel")
						.child(
							View()
								.id("source-head")
								.child(text("source-caption", "The card’s heart, in Rust")),
						)
						// Narrow screens scroll the source sideways, so a
						// keyboard can reach and scroll it as a named region.
						.child(
							source_code()
								.role(Role::Region)
								.aria_label("The component’s source")
								.tab_index(0),
						)
						// Where to go from the code, in one row under it, so
						// the two panes end together.
						.child(
							View()
								.id("source-links")
								.child(link(
									"source-guide",
									"Components and Tailwind →",
									"/docs/guide/07-shared-components.html",
								))
								.child(link(
									"source-motion",
									"Motion on the web →",
									"/docs/guide/32-motion.html",
								))
								.child(link("edit-code", "Playground →", "/play/")),
						),
				),
		)
}

/// A benchmark figure: the number at display size and its unit after it
/// in a run of its own (`data-unit`), set smaller so the unit qualifies the
/// number instead of competing with it. The space stays in the text, so
/// it reads "108 ms", not "108ms".
fn figure(id: &str, value: &str) -> Element {
	let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
	let mut element = View().id(id).child(Text(number));

	if !unit.is_empty() {
		element = element.child(Text(format!(" {unit}")).data("unit", ""));
	}

	element
}

/// Three figures from the benchmarks page, with the frameworks they were
/// measured against and the row where leptoskit is behind, so the proof is
/// a measurement rather than a claim. A line breaks only after a comma,
/// so no separator is left at the start or end of a line.
fn proof() -> Element {
	let mut figures = View().role(Role::List).id("proof-figures");
	for (index, (value, label, against)) in [
		(
			"108 ms",
			"for leptoskit to put 1,000 cards on the screen: the next fastest takes \
			 2.3\u{a0}times as long.",
			"Flutter\u{a0}253, Lynx\u{a0}443, React\u{a0}Native\u{a0}745\u{a0}ms",
		),
		(
			"5 ms/s",
			"of stutter in leptoskit while 300 numbers change on every frame: the next \
			 smoothest has 26\u{a0}times as much.",
			"Lynx\u{a0}130, React\u{a0}Native\u{a0}478, Flutter\u{a0}579\u{a0}ms/s",
		),
		(
			"0 ms/s",
			"of stutter in leptoskit’s native scroll while your code is busy: every other \
			 framework stutters.",
			"React\u{a0}Native\u{a0}314, Flutter\u{a0}342, Lynx\u{a0}579\u{a0}ms/s",
		),
	]
	.into_iter()
	.enumerate()
	{
		figures = figures.child(
			View()
				.role(Role::ListItem)
				.id(format!("proof-{index}"))
				.motion(arrive(Pose::new().y(32.0), index))
				.child(figure(&format!("proof-{index}-value"), value))
				.child(prose(label).id(format!("proof-{index}-label")))
				.child(text(&format!("proof-{index}-against"), against)),
		);
	}
	// A numbered section of its own, which the hero's "How it compares"
	// leads to: how it was measured, the figures, then how to read them.
	View()
		.id("proof")
		.child(intro(
			"proof-intro",
			"Benchmarks",
			"Measured on a phone,\nnot promised.",
			"The same app in each framework, timed from screen recordings on an \
			 Android\u{a0}16 phone (medians of five runs, 1\u{a0}November 2026).",
		))
		.child(figures)
		// How to read the figures follows them: what a stutter figure
		// counts, then the rows that are not wins.
		.child(
			prose(
				"Stutter is how many milliseconds late the frames run per second of motion \
				 (ms/s); over\u{a0}10, people see it stutter. Not every row is a win: when \
				 your code drives a scroll itself, Flutter and Lynx run smoother.",
			)
			.id("proof-caveat"),
		)
		.child(link(
			"proof-link",
			"Every figure, and how it was measured →",
			"/docs/benchmarks.html#android",
		))
}

/// A small, working example mounted by the public page's browser client.
///
/// Each press answers three ways at once: the count pops, a `+1` floats
/// away, and the mark wiggles. Their motions carry the count as a replay
/// key, so every new count plays them again.
pub fn demo(count: RwSignal<u32>) -> Element {
	let shipped = count.get();
	let key = u64::from(shipped);
	let pressed = shipped > 0;

	let mut mark = crate::motion::mark().id("demo-mark");
	// Screen readers hear the new count after each press.
	let label = if shipped == 1 {
		String::from("1 idea shipped")
	} else {
		format!("{shipped} ideas shipped")
	};

	let mut tally = Text(label).id("demo-count").aria_live(Live::Polite);

	if pressed {
		mark = mark.motion(
			Motion::keyframes([
				(0.0, Pose::new().rotate(0.0)),
				(0.2, Pose::new().rotate(-14.0)),
				(0.45, Pose::new().rotate(10.0)),
				(0.7, Pose::new().rotate(-5.0)),
				(1.0, Pose::new().rotate(0.0)),
			])
			.duration(ms(700))
			.easing(Easing::InOut)
			.key(key),
		);
		tally = tally.motion(
			Motion::enter(Pose::new().scale(1.35))
				.spring(Spring::BOUNCY)
				.key(key),
		);
	}

	View()
		.id("demo-card")
		.class("gap-4 rounded-2xl p-6")
		.child(mark)
		.child(Heading(3, "Little wins").id("demo-title"))
		.child(
			View()
				.id("demo-tally")
				.child(tally)
				.children(pressed.then(|| {
					Text("+1").id("demo-plus").aria_hidden(true).motion(
						Motion::keyframes([
							(0.0, Pose::new().opacity(0.0).y(6.0).scale(0.7)),
							(0.25, Pose::new().opacity(1.0).y(-8.0).scale(1.0)),
							(1.0, Pose::new().opacity(0.0).y(-34.0).scale(1.0)),
						])
						.duration(ms(900))
						.key(key),
					)
				})),
		)
		.child(paragraph(
			"demo-description",
			"Big things start with one small, well-made thing.",
		))
		.child(
			Button("One more idea +")
				.id("demo-increment")
				// The "+" is drawing; the button says what it does.
				.accessibility_label("One more idea")
				.test_id("demo-increment")
				.on_press(move || count.update(|value| *value = value.saturating_add(1))),
		)
}

fn workflow() -> Element {
	// A list of steps, and the cards below a list of features, so a screen
	// reader says how many there are.
	let mut steps = View().role(Role::List).id("workflow-steps");
	for (column, (number, title, command, description, label, href)) in [
		(
			"01",
			"Start an app.",
			"leptoskit new my_app --auth",
			"One crate for the web, phones, and desktops, with sign-in and its tables already \
			 wired.",
			"Creating a project →",
			"/docs/guide/02-creating.html",
		),
		(
			"02",
			"Run it everywhere.",
			"leptoskit dev",
			"Serves the app and keeps the browser, the simulators, and the desktop window \
			 current every time you save.",
			"Building and serving →",
			"/docs/guide/04-building.html",
		),
		(
			"03",
			"Ship it, and keep shipping.",
			"leptoskit deploy",
			"Rolls releases out to LeptosKit Cloud or your own servers, with migration history \
			 and a route back. Native apps take signed code pushes.",
			"Choosing how to deploy →",
			"/docs/guide/39-choosing-how-to-deploy.html",
		),
	]
	.into_iter()
	.enumerate()
	{
		steps = steps.child(
			View()
				.role(Role::ListItem)
				.id(format!("step-{number}"))
				.class("gap-4")
				.child(
					View()
						.id(format!("step-{number}-rule"))
						.aria_hidden(true)
						.motion(arrive(Pose::new().clip(Inset::from_left(0.0)), column)),
				)
				.child(
					Text(number)
						.id(format!("step-{number}-number"))
						.aria_hidden(true)
						.motion(arrive(
							Pose::new().y(20.0).clip(Inset::from_left(0.0)),
							column,
						)),
				)
				.child(
					Heading(3, title)
						.id(format!("step-{number}-title"))
						.accessibility_label(format!("Step {}: {title}", column + 1))
						.motion(arrive(Pose::new().y(32.0), column + 1)),
				)
				// The command the step runs, as the hero's install line shows
				// one: a prompt, then words that wrap only between them.
				.child(
					View()
						.id(format!("step-{number}-command"))
						.motion(arrive(Pose::new().y(32.0), column + 1))
						.child(text(&format!("step-{number}-prompt"), "$").aria_hidden(true))
						.child(Text(command).id(format!("step-{number}-run"))),
				)
				.child(
					prose(description)
						.id(format!("step-{number}-description"))
						.motion(arrive(Pose::new().y(32.0), column + 2)),
				)
				.child(link(&format!("step-{number}-link"), label, href)),
		);
	}
	View()
		.id("workflow")
		.child(intro(
			"workflow-intro",
			"Workflow",
			"From a blank file\nto a living app.",
			"Three commands, from an empty folder to an app people use. Installing \
			 `leptoskit_cli` also adds `lk`, a short name for `leptoskit` that some guides use.",
		))
		.child(steps)
}

fn capabilities() -> Element {
	let mut grid = View().role(Role::List).id("capability-grid");
	for (index, (id, number, title, description, label, href)) in [
		(
			"data",
			"Database",
			"Data with a point of view.",
			"Typed schemas, migrations, row policies, and client-safe projections. Give every \
			 caller exactly the view they need.",
			"The database guide →",
			"/docs/guide/22-database.html",
		),
		(
			"live",
			"Real time",
			"A little more alive.",
			// A word joiner keeps "relay-backed" whole at a line's end.
			"Typed requests, live queries, and relay-\u{2060}backed services that can stay \
			 connected. Build collaboration around real application state.",
			"The real-time guide →",
			"/docs/guide/24-real-time.html",
		),
		(
			"native",
			"Native apps",
			"Native means native.",
			"Your interface runs as signed WebAssembly inside a small native app that draws the \
			 platform’s own widgets, with no web view. That is also how an update arrives \
			 without a store review.",
			"How leptoskit works →",
			"/docs/overview.html",
		),
		(
			"identity",
			"Sign-in",
			"Identity, built in.",
			"Sign-in, passkeys, sessions, and an identity provider. Keep authorization close to \
			 the data and operations it protects.",
			"The sign-in guide →",
			"/docs/guide/23-sign-in.html",
		),
		(
			"motion",
			"Motion",
			"Make it move like yours.",
			"Springs and transitions on each platform’s own compositor, scroll choreography on \
			 the web, plus Rive, vector graphics, themes, and localization.",
			"The animations guide →",
			"/docs/guide/32-animations.html",
		),
		(
			"confidence",
			"Agents and tests",
			"Agents can build it.",
			"Builder code the compiler checks, an MCP server inside your app, and `leptoskit mcp` to \
			 drive DevTools, devices, and component tests from an agent.",
			"Connect agents with MCP →",
			"/docs/guide/43-mcp.html",
		),
	]
	.into_iter()
	.enumerate()
	{
		// Cards land like paper dropped on a desk, each at its own slight
		// angle, a column at a time.
		let tilt = [-3.0, 2.5, -2.0, 3.0, -2.5, 2.0][index];
		grid = grid.child(
			View()
				.role(Role::ListItem)
				.id(format!("feature-{id}"))
				.class("gap-4")
				.motion(arrive(Pose::new().y(64.0).rotate(tilt), index % 3))
				// The topic above the heading is part of its name, so a
				// reader moving by headings hears "Sign-in: Identity, built
				// in.", and hears the topic once.
				.child(
					Text(number)
						.id(format!("feature-{id}-icon"))
						.aria_hidden(true),
				)
				.child(Heading(3, title).accessibility_label(format!("{number}: {title}")))
				.child(prose(description))
				.child(link(&format!("feature-{id}-link"), label, href)),
		);
	}
	View()
		.id("capabilities")
		.child(intro(
			"capabilities-intro",
			"Features",
			"Bring the idea.\nThe rest is here.",
			"Explore the toolkit, choose the features your app needs, and leave the rest out.",
		))
		.child(grid)
}

fn cloud(mode: Mode) -> Element {
	let (description, customer, managed) = match mode {
		Mode::Public => (
			"Run it on servers you own, or hand it to LeptosKit Cloud. Both read the same \
				 `leptoskit.toml`, so changing your mind later is a command, not a rewrite.",
			(
				"Your own machines.",
				"`leptoskit infra` provisions Linux VMs with OpenTofu, and Kamal rolls each release onto \
					 them. The state, the credentials, and the bill stay yours.",
				"Self-hosting a server →",
				"/docs/guide/24-deploying.html",
			),
			(
				"Or let us run it.",
				"`leptoskit cloud launch` builds the same app on LeptosKit Cloud, which leptoskit’s \
					 maintainers run, with managed Postgres, HTTPS, and scale to zero. It’s an \
					 invite-only pilot for now, and leaving takes one command.",
				"Join the pilot →",
				"/docs/guide/41-leptoskit-cloud.html#join-the-pilot",
			),
		),
		Mode::Hosted => (
			"Run the deployment engine yourself, or connect a dedicated worker to the hosted \
				 console. Your infrastructure stays explicit.",
			(
				"Your account.\nYour infrastructure.",
				"Connect your cloud credentials to a dedicated worker. Use the console for \
					 reviewed plans, releases, encrypted state, and deployment history.",
				"Connect your infrastructure →",
				"/docs/guide/41-leptoskit-cloud.html",
			),
			(
				"A dedicated place\nto get started.",
				"LeptosKit-managed capacity starts with an operator-approved quote and an \
					 isolated environment. Cloud usage is separate from the management \
					 subscription.",
				"Read about LeptosKit Cloud →",
				"/docs/guide/41-leptoskit-cloud.html",
			),
		),
	};

	let (customer_title, customer_body, customer_link, customer_href) = customer;
	let (managed_title, managed_body, managed_link, managed_href) = managed;

	let (managed_label, note) = match mode {
		Mode::Public => (
			"LeptosKit Cloud",
			"Not sure which? Compare the two tracks →",
		),
		Mode::Hosted => (
			"Let us help you launch",
			"Hosted access is an operator-enrolled pilot. Contact your service operator for \
				 availability, pricing, and a reviewed infrastructure quote.",
		),
	};

	View()
		.id("cloud")
		.child(intro(
			"cloud-intro",
			"Deploy",
			"Your app.\nYour choice of cloud.",
			description,
		))
		.child(
			View()
				.id("ownership")
				.child(
					View()
						.id("ownership-customer")
						.class("gap-5")
						.motion(arrive(Pose::new().x(-16.0).y(24.0).rotate(-1.5), 0))
						.child(text("ownership-customer-label", "Bring your own").aria_hidden(true))
						.child(Heading(3, customer_title).accessibility_label(format!(
							"Bring your own: {}",
							customer_title.replace('\n', " ")
						)))
						.child(prose(customer_body))
						.child(link(
							"ownership-customer-link",
							customer_link,
							customer_href,
						)),
				)
				.child(
					View()
						.id("ownership-managed")
						.class("gap-5")
						.motion(arrive(Pose::new().x(16.0).y(24.0).rotate(1.5), 1))
						.child(text("ownership-managed-label", managed_label).aria_hidden(true))
						.child(Heading(3, managed_title).accessibility_label(format!(
							"{managed_label}: {}",
							managed_title.replace('\n', " ")
						)))
						.child(prose(managed_body))
						.child(link("ownership-managed-link", managed_link, managed_href)),
				),
		)
		.child(match mode {
			Mode::Public => link(
				"cloud-note",
				note,
				"/docs/guide/39-choosing-how-to-deploy.html",
			),
			Mode::Hosted => text("cloud-note", note),
		})
}

fn start() -> Element {
	// Each line rises out of its own slot as the closing section arrives.
	let line = |id: &str, words: &str, column: usize| {
		Text("")
			.id(format!("{id}-slot"))
			.child(text(id, words).motion(arrive(Pose::new().y(90.0).rotate(2.0), column)))
	};
	View()
		.id("start")
		.child(
			text("start-eyebrow", "What will you make?")
				.motion(arrive(Pose::new().x(-16.0).clip(Inset::from_left(0.0)), 0)),
		)
		.child(
			Heading(2, "")
				.id("start-title")
				.child(line("start-line-1", "One good idea. ", 0))
				.child(line("start-line-2", "Everywhere it belongs.", 2)),
		)
		.child(
			View()
				.id("start-actions")
				.motion(arrive(Pose::new().y(28.0), 3))
				.child(link(
					"start-primary",
					"Get started →",
					"/docs/guide/01-installation.html",
				))
				.child(link("start-source", "Explore the source ↗", REPOSITORY)),
		)
}

fn footer(mode: Mode) -> Element {
	View()
		.role(Role::ContentInfo)
		.id("footer")
		.child(
			View()
				.id("footer-brand")
				.child(
					Image("/docs/assets/mark.svg")
						.id("footer-mark")
						.class("w-7 h-7")
						.aria_hidden(true),
				)
				.child(text("footer-name", "leptoskit")),
		)
		// The site's own source, the plainest proof there is.
		.child(
			View()
				.role(Role::Paragraph)
				.id("footer-tagline")
				.child(Text("Made of Rust. Open by design. "))
				.child(link(
					"footer-source",
					"This site is a leptoskit app too ↗",
					&format!("{REPOSITORY}/tree/main/crates/leptoskit_app"),
				)),
		)
		.child(
			View()
				.role(Role::Navigation)
				.accessibility_label("Resources")
				.id("footer-links")
				.child(
					View().role(Role::List).id("footer-list").children(
						[
							link("footer-docs", "Documentation", "/docs/"),
							link("footer-examples", "Examples", "/docs/examples.html"),
							link(
								"footer-components",
								"Components",
								"/docs/components/index.html",
							),
							link("footer-playground", "Playground", "/play/"),
							link(
								"footer-status",
								"Platform status",
								"/docs/platforms/index.html#where-each-platform-stands",
							),
							link("footer-benchmarks", "Benchmarks", "/docs/benchmarks.html"),
							link(
								"footer-releases",
								"Releases ↗",
								&format!("{REPOSITORY}/releases"),
							),
							link("footer-github", "GitHub ↗", REPOSITORY),
							link("footer-llms", "llms.txt", "/docs/llms.txt"),
						]
						.into_iter()
						.chain(
							(mode == Mode::Hosted)
								.then(|| link("footer-console", "Console", "/console/")),
						)
						// The longest name last, under "Platform status", the
						// other long one: under "Playground" it widened that
						// column and left a gap three times the others.
						.chain([link(
							"footer-issues",
							"Report an issue ↗",
							&format!("{REPOSITORY}/issues"),
						)])
						.map(|link| View().role(Role::ListItem).child(link)),
					),
				),
		)
}

#[cfg(test)]
mod tests {
	use leptoskit_reactive::Owner;

	use super::*;

	/// Builds the code a sample shows, once it is checked to be the code the
	/// page shows, token for token.
	macro_rules! shown {
		($shown:expr, $($code:tt)*) => {{
			same_code($shown, stringify!($($code)*));
			{ $($code)* }
		}};
	}

	fn same_code(shown: &str, built: &str) {
		let tokens = |code: &str| {
			code.parse::<proc_macro2::TokenStream>()
				.expect("samples are Rust tokens")
				.to_string()
		};
		assert_eq!(tokens(shown), tokens(built), "the page shows other code");
	}

	#[test]
	fn the_tree_the_page_shows_builds() {
		Owner::new().with(|| {
			let shipped = "3 ideas shipped";
			let tree = shown!(
				&tree(),
				View()
					.child(Heading(3, "Little wins"))
					.child(Text(shipped))
					.child(Button("One more idea"))
			);
			assert_eq!(tree.children.len(), 3);
		});
	}

	#[test]
	fn every_call_in_the_tree_sits_beside_the_widget_it_adds() {
		let widgets: Vec<usize> = TREE_LINES.iter().map(|(_, widget)| *widget).collect();

		for platform in &PLATFORMS {
			assert_eq!(widgets, (0..platform.widgets.len()).collect::<Vec<_>>());
		}
	}

	#[test]
	fn the_source_is_coloured_without_changing_a_character() {
		let pieces = tokens(SOURCE);
		assert_eq!(
			pieces.iter().map(|(_, text)| *text).collect::<String>(),
			SOURCE
		);
		let kind = |text: &str| {
			pieces
				.iter()
				.find(|(_, piece)| *piece == text)
				.map(|(kind, _)| *kind)
		};
		assert_eq!(kind("let"), Some(Some("k")));
		assert_eq!(kind("RwSignal"), Some(Some("t")));
		assert_eq!(kind("\"idea\""), Some(Some("s")));
		assert_eq!(kind("1.35"), Some(Some("n")));
		assert_eq!(kind("BOUNCY"), Some(Some("n")));

		assert_eq!(kind("format!"), Some(Some("a")));
		assert_eq!(kind("on_press"), Some(Some("f")));
		// Names stay in the ink, joined with the spaces around them.
		assert!(
			pieces
				.iter()
				.all(|(kind, piece)| kind.is_none() || !piece.contains("count"))
		);
	}

	#[test]
	fn the_live_example_the_page_shows_builds() {
		Owner::new().with(|| {
			let example = shown!(
				SOURCE,
				let count = RwSignal::new(0);
				let shipped = count.get();
				let ideas = match shipped {
					1 => "idea",
					_ => "ideas",
				};

				let pop = Motion::enter(
					Pose::new().scale(1.35),
				)
				.spring(Spring::BOUNCY)
				.key(shipped);

				View()
					.child(Heading(3, "Little wins"))
					.child(
						Text(format!(
							"{shipped} {ideas} shipped"
						))
						.motion(pop),
					)
					.child(
						Button("One more idea")
							.on_press(move || {
								count.update(|n| *n += 1);
							}),
					)
			);
			assert_eq!(example.children.len(), 3);
		});
	}

	#[test]
	fn the_stage_gives_every_platform_its_own_turn() {
		let changes: Vec<f32> = (0..PLATFORMS.len()).map(change_at).collect();
		assert!(changes.windows(2).all(|pair| pair[1] - pair[0] > CHANGE));
		assert!(changes.iter().all(|at| (0.0..1.0).contains(at)));
	}

	#[test]
	fn labels_show_one_platform_at_a_time() {
		// The first platform is there from the start and the last stays.
		let first = while_on_stage(0);
		assert_eq!(first.poses().first(), Some(&(0.0, Pose::REST)));
		let last = while_on_stage(PLATFORMS.len() - 1);
		assert_eq!(last.poses().last(), Some(&(1.0, Pose::REST)));

		// Every other platform's label is hidden at both ends.
		for index in 1..PLATFORMS.len() - 1 {
			let poses = while_on_stage(index);
			assert_eq!(poses.poses().first().unwrap().1, offstage(true));
			assert_eq!(poses.poses().last().unwrap().1, offstage(false));
		}
	}
}
