//! The review page's screens: the tour on one side, the running app on the
//! other. On a phone the app fills the screen and the tour folds into a bar
//! under it.

use leptoskit::native::FocusRequest;
use leptoskit::native::Role;
use leptoskit::native::shortcut::Shortcut;
use leptoskit::native::shortcut::use_shortcut;
use leptoskit::prelude::*;
use leptoskit_devtools_protocol::Platform;
use leptoskit_review::Action;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Decision;
use leptoskit_review::Difference;
use leptoskit_review::Note;
use leptoskit_review::Pin;
use leptoskit_review::Side;
use leptoskit_review::Stop;
use leptoskit_review::Verdict;
use leptoskit_review::What;

use super::Layout;
use super::Model;
use super::Phase;
use super::Size;
use super::Tab;
use super::browser;
use crate::model::platform_name;
use crate::style;
use crate::style::BODY;
use crate::style::BODY_QUIET;
use crate::style::BUTTON;
use crate::style::BUTTON_ON;
use crate::style::BUTTON_QUIET;
use crate::style::CARD;
use crate::style::CODE_QUIET;
use crate::style::EYEBROW;
use crate::style::FIELD;
use crate::style::HINT;
use crate::style::LINE;
use crate::style::MONO;
use crate::style::PAGE;
use crate::style::TITLE;
use crate::style::WELL;
use crate::view::ARROW;
use crate::view::CROSS;
use crate::view::LEFT;
use crate::view::icon_in;
use crate::view::line_icon;

/// The id of the field a note is written in.
const NOTE_FIELD: &str = "review-note";

thread_local! {
	/// Where the words about a picked element go.
	static NOTE: std::cell::Cell<Option<FocusRequest>> = const { std::cell::Cell::new(None) };
}

/// Moves the keyboard to the words about the picked element.
pub(super) fn write_note() {
	if let Some(note) = NOTE.get() {
		note.request();
	}
}

/// The id of the title of the codes to scan.
const SHARE_TITLE: &str = "review-share-title";

/// The page, from the current state.
#[must_use]
pub fn page() -> Element {
	style::install();
	super::read(screen)
}

/// The page for `model`.
#[must_use]
pub fn screen(model: &Model) -> Element {
	let note = FocusRequest::new();
	NOTE.set(Some(note));
	shortcuts();
	name_the_tab(model);

	if model.phase == Phase::Opening {
		return waiting("Opening the review…", None);
	}

	if let Phase::Refused(why) = &model.phase {
		return waiting("The review isn't answering", Some(why));
	}

	View()
		.class(PAGE)
		.class("flex-col")
		.child(header(model))
		.child(notices(model))
		.child(
			View()
				.class("min-h-0 flex-1 flex-row max-[800px]:flex-col-reverse")
				.child(side_panel(model))
				.child(stage(model)),
		)
		.child(codes(model))
}

/// Before there is anything to show.
fn waiting(title: &str, why: Option<&str>) -> Element {
	View()
		.class(PAGE)
		.class("flex-col items-center justify-center gap-2 px-6")
		.child(Heading(1, title.to_owned()).class(TITLE))
		.children(why.map(|why| {
			Text(format!(
				"{why}. Is `lk review` still running? This page tries again by itself."
			))
			.class(BODY_QUIET)
			.class("max-w-[32rem] text-center")
		}))
}

/// Keys that work outside a text field. The apps have the keyboard to
/// themselves while they have focus.
fn shortcuts() {
	use_shortcut(Shortcut::key("ArrowRight").unless_typing(), || {
		super::step(1)
	});
	use_shortcut(Shortcut::key("ArrowLeft").unless_typing(), || {
		super::step(-1)
	});
	use_shortcut(Shortcut::key("b").unless_typing(), || {
		super::show(Side::Before)
	});
	use_shortcut(Shortcut::key("a").unless_typing(), || {
		super::show(Side::After)
	});
	use_shortcut(Shortcut::key("c").unless_typing(), || {
		super::point(!super::peek(|model| model.live.pointing));
	});
	use_shortcut(Shortcut::key("Escape"), || {
		if super::peek(|model| model.live.pointing) {
			super::point(false);
		} else if super::peek(|model| model.live.picked.is_some()) {
			super::let_go();
		}
	});
}

fn name_the_tab(model: &Model) {
	#[cfg(feature = "web")]
	if let Some(document) = web_sys::window().and_then(|window| window.document()) {
		let title = format!("{} · Review", title(model));

		if document.title() != title {
			document.set_title(&title);
		}
	}
	#[cfg(not(feature = "web"))]
	let _ = model;
}

/// What the change does, in one line.
fn title(model: &Model) -> String {
	model
		.room
		.review()
		.map(|review| review.title.trim())
		.filter(|title| !title.is_empty())
		.unwrap_or("Review")
		.to_owned()
}

/// The change under review: which one it is, and what it is compared with.
fn subject(model: &Model) -> String {
	let Some(change) = model.room.review().map(|review| &review.change) else {
		return String::new();
	};
	let name = match (&change.pull_request, &change.branch) {
		(Some(number), _) => format!("Pull request {number}"),
		(None, Some(branch)) => branch.clone(),
		(None, None) => String::new(),
	};
	let base = change.base.get(..7).unwrap_or(&change.base);
	let files = match change.files.len() {
		0 => String::new(),
		1 => "1 file".to_owned(),
		count => format!("{count} files"),
	};
	let compared = if base.is_empty() {
		String::new()
	} else {
		format!("compared with {base}")
	};
	[name, files, compared]
		.into_iter()
		.filter(|part| !part.is_empty())
		.collect::<Vec<_>>()
		.join(" · ")
}

fn header(model: &Model) -> Element {
	View()
		.role(Role::Banner)
		.class(
			"min-h-14 shrink-0 flex-row items-center gap-3 border-b px-4 py-2 max-[800px]:min-h-12 max-[800px]:py-1",
		)
		.class(LINE)
		.child(
			View()
				.class("min-w-0 flex-1")
				.child(Heading(1, title(model)).class(TITLE).class("truncate"))
				.child(
					Text(subject(model))
						.class(CODE_QUIET)
						.class("truncate max-[800px]:hidden"),
				),
		)
		.child(following(model))
		.child(
			Button("Open on a phone")
				.class(BUTTON)
				.class("shrink-0 max-[800px]:hidden")
				.on_press(|| super::share(true)),
		)
		.children((model.on_phone && model.links.app.is_some()).then(|| {
			Button("Open in the app")
				.class(BUTTON)
				.class("min-h-10 shrink-0")
				.accessibility_label("Open the review in the LeptosKit app")
				.on_press(super::open_app)
		}))
}

/// Every other device that has the app open, and where it is.
fn following(model: &Model) -> Element {
	let devices: Vec<Element> = model
		.live
		.devices
		.iter()
		.filter(|device| device.platform != Platform::Web)
		.map(|device| {
			let name = device
				.name
				.clone()
				.unwrap_or_else(|| platform_name(device.platform).to_owned());
			let place = device
				.route
				.as_deref()
				.map(|route| format!(" on {route}"))
				.unwrap_or_default();
			View()
				.key(device.session.as_str())
				.class("flex-row items-center gap-1.5 rounded-full border px-2.5 py-0.5")
				.class(style::EDGE)
				.child(
					View()
						.class("h-2 w-2 shrink-0 rounded-full")
						.class(style::platform_tint(device.platform))
						.aria_hidden(true),
				)
				.child(
					Text(format!("{name}{place} · {}", side_name(device.side)))
						.class(HINT)
						.class("truncate"),
				)
		})
		.collect();
	View()
		.class("min-w-0 flex-row gap-2 max-[800px]:hidden")
		.children(devices)
}

/// What the page has to say about itself, kept in its place when there is
/// nothing.
fn notices(model: &Model) -> Element {
	let lost = model.phase == Phase::Lost;
	let words = if lost {
		Some("The review stopped answering. This page keeps trying, and catches up once it's back.")
	} else {
		model.problem.as_deref()
	};
	let Some(words) = words else {
		return View().class("hidden");
	};
	View()
		.class("shrink-0 flex-row items-center gap-3 border-b bg-[var(--dt-warn-wash)] px-4 py-2")
		.class(LINE)
		.child(Status(words.to_owned()).class(BODY).class("min-w-0 flex-1"))
		.children((!lost).then(|| {
			Button("Dismiss")
				.class(BUTTON_QUIET)
				.on_press(super::dismiss)
		}))
}

// The tour.

fn side_panel(model: &Model) -> Element {
	View()
		.role(Role::Complementary)
		.accessibility_label("The review")
		.class(
			"min-h-0 w-[26rem] shrink-0 border-r max-[800px]:w-full max-[800px]:border-r-0 max-[800px]:border-t",
		)
		.class(LINE)
		.class(if model.unfolded {
			"max-[800px]:h-[72%]"
		} else {
			""
		})
		.child(folded(model))
		.child(
			View()
				.class("min-h-0 flex-1")
				// On a phone the bar above is all there is until it is
				// opened.
				.class(if model.unfolded {
					""
				} else {
					"max-[800px]:hidden"
				})
				.child(tabs(model))
				.child(
					ScrollView().class("min-h-0 flex-1").child(match model.tab {
						Tab::Guide => guide(model),
						Tab::Notes => notes(model),
					}),
				)
				.child(ending(model)),
		)
}

/// On a phone: where you are in the tour, over the app.
fn folded(model: &Model) -> Element {
	let place = match (model.position(), model.room.stop()) {
		(Some(at), Some(stop)) => format!("{} of {} · {}", at + 1, model.stops().len(), stop.title),
		_ => title(model),
	};
	View()
		.class("hidden shrink-0 gap-2 px-3 py-2 max-[800px]:flex")
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(
					Pressable(if model.unfolded {
						"Close the guide"
					} else {
						"Open the guide"
					})
					.aria_expanded(model.unfolded)
					.class("min-h-10 min-w-0 flex-1 justify-center cursor-pointer")
					.child(Text(place).class(BODY).class("truncate"))
					.on_press(|| super::unfold(!super::peek(|model| model.unfolded))),
				)
				.child(step_button("Back", LEFT, -1, model))
				.child(step_button("Next", ARROW, 1, model)),
		)
		.child(
			View()
				.class("flex-row items-center gap-2")
				.children(Side::ALL.map(|side| {
					choice(
						side_name(side),
						model.layout == Layout::One && model.room.side() == side,
						move || super::show(side),
					)
					.class("min-h-10 flex-1")
				}))
				.child(comment_button(model).class("min-h-10 flex-1")),
		)
}

fn step_button(label: &str, arrow: &str, by: isize, model: &Model) -> Element {
	let there = model.stop_by(by).is_some();
	Pressable(format!("{label} step"))
		.class(if there { BUTTON } else { style::BUTTON_OFF })
		.class("min-h-10 w-10")
		.enabled(there)
		.child(line_icon(arrow, "", "h-4 w-4"))
		.on_press(move || super::step(by))
}

fn tabs(model: &Model) -> Element {
	let notes = match model.open_notes() {
		0 => "Notes".to_owned(),
		count => format!("Notes ({count} open)"),
	};
	View()
		.class("h-11 shrink-0 flex-row items-center gap-2 border-b px-4")
		.class(LINE)
		.child(choice("Guide", model.tab == Tab::Guide, || {
			super::open_tab(Tab::Guide);
		}))
		.child(choice(&notes, model.tab == Tab::Notes, || {
			super::open_tab(Tab::Notes);
		}))
}

/// One of a few choices, pressed when it is the one.
fn choice(label: &str, on: bool, press: impl Fn() + Send + Sync + 'static) -> Element {
	Button(label.to_owned())
		.aria_pressed(on)
		.class(if on { BUTTON_ON } else { BUTTON })
		.on_press(press)
}

fn guide(model: &Model) -> Element {
	let review = model.room.review();
	let here = model.position();
	View()
		.class("gap-4 px-4 py-4")
		.children(
			review
				.filter(|review| !review.summary.is_empty())
				.map(|review| Text(review.summary.clone()).class(BODY)),
		)
		.children(model.stops().is_empty().then(|| {
			Text(
				"There is no tour yet. The agent can write one; until then, use the app and see what's different on each screen below.",
			)
			.class(BODY_QUIET)
		}))
		.children(said_here(model).map(|words| agent_said(&words)))
		.child(
			View()
				.role(Role::List)
				.class("gap-2")
				.children(model.stops().iter().enumerate().map(|(index, stop)| {
					let row = if here == Some(index) {
						open_stop(model, index, stop)
					} else {
						closed_stop(model, index, stop)
					};
					row.key(&stop.id)
				})),
		)
		.child(on_this_screen(model))
		.child(settings(model))
}

/// What the agent said last since everybody came to this stop.
fn said_here(model: &Model) -> Option<String> {
	model
		.room
		.entries()
		.iter()
		.rev()
		.take_while(|entry| !matches!(entry.action, Action::Go { .. } | Action::Plan { .. }))
		.find_map(|entry| match &entry.action {
			Action::Say { text } if entry.by == By::Agent => Some(text.clone()),
			_ => None,
		})
}

fn agent_said(words: &str) -> Element {
	View()
		.class("gap-1 rounded-xl bg-[var(--dt-mint-wash)] px-3 py-2")
		.child(Text("The agent says").class(HINT))
		.child(Status(words.to_owned()).class(BODY))
}

/// The icon in front of a stop: its number, or what the reviewer thought.
fn stop_mark(model: &Model, index: usize, stop: &Stop) -> Element {
	let mark = model.room.mark(&stop.id);
	let stale = mark.is_some_and(|mark| model.room.is_stale(mark));
	let (inside, frame, words) = match mark.filter(|_| !stale).map(|mark| mark.verdict) {
		Some(Verdict::Good) => (
			icon_in(crate::view::Tone::Good, "text-[var(--dt-good)]"),
			"border-[var(--dt-good)]",
			"Looks good",
		),
		Some(Verdict::NeedsWork) => (
			icon_in(crate::view::Tone::Warn, "text-[var(--dt-warn)]"),
			"border-[var(--dt-warn)]",
			"Needs work",
		),
		None => (
			Text((index + 1).to_string())
				.class(MONO)
				.class("text-[12px] leading-4 text-[var(--dt-ink)]"),
			"border-[var(--dt-surface-line)]",
			if stale {
				"Changed since you looked"
			} else {
				""
			},
		),
	};
	let mut mark = View()
		.class("h-6 w-6 shrink-0 items-center justify-center rounded-full border-[1.5px]")
		.class(frame)
		.child(inside);

	if words.is_empty() {
		mark = mark.aria_hidden(true);
	} else {
		mark = mark.role(Role::Img).accessibility_label(words);
	}

	mark
}

fn closed_stop(model: &Model, index: usize, stop: &Stop) -> Element {
	let id = stop.id.clone();
	let stale = model
		.room
		.mark(&stop.id)
		.is_some_and(|mark| model.room.is_stale(mark));
	View().role(Role::ListItem).child(
		Pressable(format!("Step {}: {}", index + 1, stop.title))
			.class(
				"min-h-10 flex-row items-center gap-3 rounded-lg px-3 py-1.5 cursor-pointer hover:bg-[var(--dt-hover)] active:bg-[var(--dt-mark)]",
			)
			.child(stop_mark(model, index, stop))
			.child(
				View()
					.class("min-w-0 flex-1")
					.child(Text(stop.title.clone()).class(BODY))
					.children(stale.then(|| {
						Text("Built again since you looked").class(HINT)
					})),
			)
			.on_press(move || super::go(&id)),
	)
}

fn open_stop(model: &Model, index: usize, stop: &Stop) -> Element {
	let mark = model
		.room
		.mark(&stop.id)
		.filter(|mark| !model.room.is_stale(*mark))
		.map(|mark| mark.verdict);
	View()
		.role(Role::ListItem)
		.aria_current(leptoskit::native::Current::Step)
		.class(CARD.replace(style::EDGE, "border-[var(--dt-ink)]"))
		.child(
			View()
				.class("flex-row items-start gap-3")
				.child(stop_mark(model, index, stop))
				.child(
					View()
						.class("min-w-0 flex-1")
						.child(
							Text(format!("Step {} of {}", index + 1, model.stops().len()))
								.class(HINT),
						)
						.child(Heading(2, stop.title.clone()).class(TITLE)),
				),
		)
		.children((!stop.changed.is_empty()).then(|| Text(stop.changed.clone()).class(BODY)))
		.children((!stop.tries.is_empty()).then(|| tries(&stop.tries)))
		.children((!stop.media.is_empty()).then(|| media(stop)))
		.children(super::notes_at(model, &stop.id).next().is_some().then(|| {
			let count = super::notes_at(model, &stop.id).count();
			Button(if count == 1 {
				"Your note here".to_owned()
			} else {
				format!("Your {count} notes here")
			})
			.class(BUTTON_QUIET)
			.class("self-start")
			.on_press(|| super::open_tab(Tab::Notes))
		}))
		.child(
			View()
				.class("flex-row flex-wrap items-center justify-between gap-2")
				.child(
					View()
						.class("flex-row gap-2")
						.child(choice("Looks good", mark == Some(Verdict::Good), || {
							super::mark(Verdict::Good);
						}))
						.child(choice(
							"Needs work",
							mark == Some(Verdict::NeedsWork),
							|| {
								super::mark(Verdict::NeedsWork);
							},
						)),
				)
				.children(
					model
						.stop_by(1)
						.map(|_| primary("Next step", || super::step(1))),
				),
		)
}

fn primary(label: &str, press: impl Fn() + Send + Sync + 'static) -> Element {
	View()
		.class(style::PRIMARY_FRAME)
		.child(View().class(style::PRIMARY_BLOCK).aria_hidden(true))
		.child(
			Button(label.to_owned())
				.class(style::PRIMARY)
				.on_press(press),
		)
}

fn tries(tries: &[String]) -> Element {
	View()
		.class("gap-1.5")
		.child(
			Heading(3, "TRY THIS")
				.class(EYEBROW)
				.accessibility_label("Try this"),
		)
		.child(
			View()
				.role(Role::List)
				.class("gap-1.5")
				.children(tries.iter().enumerate().map(|(index, words)| {
					View()
						.role(Role::ListItem)
						.class("flex-row items-start gap-2")
						.child(Text(format!("{}.", index + 1)).class(MONO).class(
							"w-5 shrink-0 text-[13px] leading-[22.5px] text-[var(--dt-quiet)]",
						))
						.child(Text(words.clone()).class(BODY).class("min-w-0 flex-1"))
				})),
		)
}

/// The tour's own pictures and videos: how to see what can't be tried here.
fn media(stop: &Stop) -> Element {
	View()
		.class("gap-3")
		.children(stop.media.iter().enumerate().map(|(index, media)| {
			let address = format!("/api/review/media/{}/{index}", stop.id);
			let caption = if media.caption.is_empty() {
				side_name(media.side).to_owned()
			} else {
				format!("{}: {}", side_name(media.side), media.caption)
			};
			let is_video = [".mp4", ".webm", ".mov"]
				.iter()
				.any(|kind| media.file.to_ascii_lowercase().ends_with(kind));

			if is_video {
				return Link(format!("Play the video ({caption})"), address)
					.target(leptoskit::native::LinkTarget::NewTab)
					.class(BUTTON)
					.class("self-start");
			}

			View()
				.class("gap-1")
				.child(
					Image(address)
						.accessibility_label(caption.clone())
						.class("w-full rounded-lg border")
						.class(style::EDGE),
				)
				.child(Text(caption).class(HINT))
		}))
}

/// What is different on the screen both versions show.
fn on_this_screen(model: &Model) -> Element {
	let differences = model.differences();
	let body = match &model.live.screen {
		Some(_) if differences.is_empty() => {
			vec![Text("Nothing looks different on this screen.").class(BODY_QUIET)]
		}
		Some(_) => {
			vec![
				View().role(Role::List).class("gap-1").children(
					differences
						.iter()
						.enumerate()
						.map(|(index, difference)| difference_row(model, index, difference)),
				),
			]
		}
		None => vec![Text(uncompared(model)).class(BODY_QUIET)],
	};
	View()
		.class("gap-2")
		.child(
			Heading(2, "DIFFERENT ON THIS SCREEN")
				.class(EYEBROW)
				.accessibility_label("Different on this screen"),
		)
		.children(body)
}

/// Why there is nothing to compare.
fn uncompared(model: &Model) -> String {
	if let Some(side) = Side::ALL
		.into_iter()
		.find(|side| !model.room.build(*side).runs())
	{
		return format!(
			"The version {} the change is still being built.",
			side_name(side).to_lowercase()
		);
	}

	match (model.route(Side::Before), model.route(Side::After)) {
		(Some(before), Some(after)) if browser::path(before) != browser::path(after) => format!(
			"The versions are on different screens: {before} before, and {after} after. Open the same one in both to compare them."
		),
		_ if Side::ALL.into_iter().all(|side| {
			model.reports(side) || model.room.build(side).state != BuildState::Ready
		}) =>
		{
			"The two versions are opening this screen.".to_owned()
		}
		_ => {
			"The app doesn't say what it shows, so what's different can't be listed. It does once it's built with its devtools feature, as new projects are.".to_owned()
		}
	}
}

fn difference_row(model: &Model, index: usize, difference: &Difference) -> Element {
	let on = model.pointed_at == Some(index);
	let (word, colour) = match difference.what {
		What::Added => ("New", "text-[var(--dt-good)] border-[var(--dt-good)]"),
		What::Removed => ("Gone", "text-[var(--dt-bad)] border-[var(--dt-bad)]"),
		What::Changed => ("Changed", "text-[var(--dt-warn)] border-[var(--dt-warn)]"),
		What::Moved => (
			"Moved",
			"text-[var(--dt-quiet)] border-[var(--dt-surface-line)]",
		),
	};
	let label = if difference.count > 1 {
		format!("{} × {}", difference.label, difference.count)
	} else {
		difference.label.clone()
	};
	View().role(Role::ListItem).child(
		Pressable(format!("{word}: {label}. Show it in the app"))
			.aria_pressed(on)
			.class(
				"flex-row items-start gap-2 rounded-lg px-2 py-1.5 cursor-pointer hover:bg-[var(--dt-hover)]",
			)
			.class(if on { "bg-[var(--dt-mark)]" } else { "" })
			.child(
				Text(word)
					.class(MONO)
					.class("mt-0.5 shrink-0 rounded-[4px] border px-1.5 text-[12px] leading-[18px]")
					.class(colour),
			)
			.child(
				View()
					.class("min-w-0 flex-1")
					.child(Text(label).class(BODY))
					.children(
						difference
							.details
							.iter()
							.map(|detail| Text(detail.clone()).class(CODE_QUIET)),
					),
			)
			.on_press(move || super::point_at(index)),
	)
}

/// How the page follows the app.
fn settings(model: &Model) -> Element {
	let switch = |label: &str, hint: &str, on: bool, set: fn(bool)| {
		View()
			.class("flex-row items-center gap-3")
			.child(
				View()
					.class("min-w-0 flex-1")
					.child(Text(label.to_owned()).class(BODY).aria_hidden(true))
					.child(Text(hint.to_owned()).class(HINT)),
			)
			.child(Switch(on).accessibility_label(label).on_toggle(set))
	};
	View()
		.class("gap-3 border-t pt-4")
		.class(LINE)
		.child(switch(
			"Outline what's different",
			"Drawn over the app, in both versions.",
			model.live.outline,
			super::outline,
		))
		.child(switch(
			"Keep both on the same screen",
			"Open a screen in one, and the other follows.",
			model.live.in_step,
			super::in_step,
		))
}

// The notes.

fn notes(model: &Model) -> Element {
	let notes = model.room.notes();
	View()
		.class("gap-4 px-4 py-4")
		.children(notes.is_empty().then(|| {
			Text(
				"Nothing yet. Press Comment, tap anything in the app, and say what should be different. The agent gets your words and the line of code that made it.",
			)
			.class(BODY_QUIET)
		}))
		// Before it is about an element, a note is about the whole change.
		.children(model.live.picked.is_none().then(|| {
			View()
				.key("write")
				.class("gap-2")
				.child(note_field(model, "Say something about the whole change"))
				.child(send_button(model))
		}))
		.children(
			notes
				.iter()
				.rev()
				.map(|note| note_card(model, note).key(note.id)),
		)
}

fn note_card(model: &Model, note: &Note) -> Element {
	let (word, colour) = if note.done {
		("Done", "text-[var(--dt-good)] border-[var(--dt-good)]")
	} else if note.answers.is_empty() {
		(
			"Sent",
			"text-[var(--dt-quiet)] border-[var(--dt-surface-line)]",
		)
	} else {
		("Open", "text-[var(--dt-warn)] border-[var(--dt-warn)]")
	};
	let stop = note.stop.as_deref().and_then(|id| {
		model
			.stops()
			.iter()
			.find(|stop| stop.id == id)
			.map(|stop| stop.title.clone())
	});
	View()
		.class(CARD)
		.child(
			View()
				.class("flex-row items-start gap-2")
				.child(Text(note.text.clone()).class(BODY).class("min-w-0 flex-1"))
				.child(
					Text(word)
						.class(MONO)
						.class("shrink-0 rounded-[4px] border px-1.5 text-[12px] leading-[18px]")
						.class(colour),
				),
		)
		.children(note.pin.as_deref().map(about))
		.children(stop.map(|stop| Text(format!("At “{stop}”")).class(HINT)))
		.children(note.answers.iter().map(|answer| {
			let who = match answer.by {
				By::Agent => "The agent",
				By::Reviewer => "You",
				By::System => "The review",
			};
			View()
				.class("rounded-lg bg-[var(--dt-mint-wash)] px-3 py-2")
				.child(Text(who).class(HINT))
				.child(Text(answer.text.clone()).class(BODY))
		}))
}

/// The element a note is about, and the code that made it.
fn about(pin: &Pin) -> Element {
	let place = pin
		.source
		.as_ref()
		.map(|source| format!("{}:{}", source.file, source.line));
	let from = [
		Some(side_name(pin.side).to_owned()),
		pin.route.clone(),
		place,
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(" · ");
	View()
		.class("gap-0.5")
		.child(Text(format!("About the {}", pin.label)).class(HINT))
		.child(Text(from).class(CODE_QUIET))
}

fn note_field(model: &Model, label: &str) -> Element {
	TextArea()
		.id(NOTE_FIELD)
		.class(FIELD)
		.class("min-h-20 w-full py-2")
		.accessibility_label(label)
		.placeholder("What should be different?")
		.value(model.draft.clone())
		.on_change(super::edit_draft)
		.on_key(|key| {
			if key.key == "Enter" && key.is_primary() {
				super::send_note();
				leptoskit::native::EventOutcome::Handled
			} else {
				leptoskit::native::EventOutcome::Unhandled
			}
		})
}

fn send_button(model: &Model) -> Element {
	let ready = !model.draft.trim().is_empty();
	Button("Send to the agent")
		.class(if ready { BUTTON } else { style::BUTTON_OFF })
		.class("self-start")
		.enabled(ready)
		.on_press(super::send_note)
}

/// The end of the review.
fn ending(model: &Model) -> Element {
	let footer = View()
		.class("shrink-0 gap-2 border-t bg-[var(--dt-surface)] px-4 py-3")
		.class(LINE);

	if model.deciding {
		let notes = model.open_notes();
		let hint = match notes {
			0 => "Say what has to change before this can go in.".to_owned(),
			1 => "The agent gets your open note, and anything you add here.".to_owned(),
			count => format!("The agent gets your {count} open notes, and anything you add here."),
		};
		let ready = notes > 0 || !model.reason.trim().is_empty();
		return footer
			.child(Text(hint).class(HINT))
			.child(
				TextArea()
					.class(FIELD)
					.class("min-h-16 w-full py-2")
					.accessibility_label("What has to change")
					.value(model.reason.clone())
					.on_change(super::edit_reason),
			)
			.child(
				View()
					.class("flex-row gap-2")
					.child(
						Button("Ask for changes")
							.class(if ready { BUTTON_ON } else { style::BUTTON_OFF })
							.enabled(ready)
							.on_press(super::ask_for_changes),
					)
					.child(
						Button("Cancel")
							.class(BUTTON_QUIET)
							.on_press(|| super::decide(false)),
					),
			);
	}

	footer
		.children(
			model
				.room
				.decision()
				.map(|decision| Status(decided(model, decision)).class(BODY)),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-2")
				.children((!model.room.is_approved()).then(|| {
					let ready = model.room.build(Side::After).runs();
					Button("Approve")
						.class(if ready { BUTTON } else { style::BUTTON_OFF })
						.enabled(ready)
						.on_press(super::approve)
				}))
				.child(
					Button("Ask for changes")
						.class(BUTTON)
						.on_press(|| super::decide(true)),
				),
		)
}

fn decided(model: &Model, decision: &Decision) -> &'static str {
	let newer = model.room.build(Side::After).number != decision.build;

	match (decision.verdict, newer) {
		(Verdict::Good, false) => "You approved this.",
		(Verdict::Good, true) => {
			"You approved an earlier build. The app was built again since, so look once more."
		}
		(Verdict::NeedsWork, false) => "You asked for changes. The agent has your notes.",
		(Verdict::NeedsWork, true) => "You asked for changes, and there's a new build to look at.",
	}
}

// The app.

fn stage(model: &Model) -> Element {
	let both = model.layout == Layout::Both;
	View()
		.role(Role::Main)
		.class("relative min-h-0 min-w-0 flex-1 bg-[var(--dt-surface)]")
		.child(toolbar(model))
		.child(
			View()
				.class("relative min-h-0 flex-1 flex-row gap-3 p-3 max-[800px]:p-0")
				.children(Side::ALL.map(|side| pane(model, side, both).key(side.name()))),
		)
		.child(composer(model))
}

fn toolbar(model: &Model) -> Element {
	let one = model.layout == Layout::One;
	View()
		.role(Role::Toolbar)
		.accessibility_label("How to look at the app")
		.class(
			"min-h-11 shrink-0 flex-row flex-wrap items-center gap-2 border-b bg-[var(--dt-paper)] px-3 py-1.5 max-[800px]:hidden",
		)
		.class(LINE)
		.children(Side::ALL.map(|side| {
			choice(
				side_name(side),
				one && model.room.side() == side,
				move || super::show(side),
			)
		}))
		.child(choice("Side by side", !one, super::show_both))
		.child(View().class("h-5 w-px bg-[var(--dt-line)]").aria_hidden(true))
		.child(choice(
			"Phone size",
			model.size == Size::Phone,
			|| {
				let next = match super::peek(|model| model.size) {
					Size::Fit => Size::Phone,
					Size::Phone => Size::Fit,
				};
				super::resize(next);
			},
		))
		.child(View().class("flex-1"))
		.child(comment_button(model))
}

fn comment_button(model: &Model) -> Element {
	let on = model.live.pointing;
	choice(
		if on {
			"Tap what it's about…"
		} else {
			"Comment"
		},
		on,
		move || super::point(!on),
	)
	.aria_description("Then tap anything in the app, and say what should be different.")
}

/// One version of the app. Both are always there, in the same place when
/// they are shown one at a time: only what is in front changes, so nothing
/// you did in either is lost.
fn pane(model: &Model, side: Side, both: bool) -> Element {
	let build = model.room.build(side);
	let shows = model.shows(side);
	let change = model.room.review().map(|review| &review.change);
	let version = match side {
		Side::Before => {
			change.map(|change| change.base.get(..7).unwrap_or(&change.base).to_owned())
		}
		Side::After => change.and_then(|change| change.branch.clone()),
	}
	.unwrap_or_default();
	let state = match (&build.state, build.runs()) {
		(BuildState::Building, true) => "Building the newest version…",
		(BuildState::Failed { .. }, true) => "The newest build failed; this is the one before",
		_ => "",
	};
	let failure = match &build.state {
		BuildState::Failed { reason } => Some(reason.as_str()),
		_ => None,
	};
	let mut pane = View()
		.class("min-h-0 min-w-0 gap-2")
		.class(match (both, shows) {
			(true, _) => "flex-1",
			(false, true) => "absolute inset-3 z-10 max-[800px]:inset-0",
			(false, false) => "absolute inset-3 z-0 opacity-0 max-[800px]:inset-0",
		});

	if !shows {
		pane = pane.aria_hidden(true);
	}

	pane.child(
		View()
			.class("shrink-0 flex-row items-center gap-2 max-[800px]:hidden")
			.child(Heading(2, side_name(side)).class(BODY))
			.child(Text(version).class(CODE_QUIET).class("min-w-0 truncate"))
			.child(Text(state).class(HINT).class("min-w-0 truncate")),
	)
	.children(failure.filter(|_| build.runs() && shows).map(|reason| {
		failed("The newest build failed", reason, "max-h-40")
			.class("max-[800px]:px-3 max-[800px]:pt-3")
	}))
	.child(
		View()
			.class("relative min-h-0 bg-[var(--dt-paper)] overflow-hidden")
			.class(match model.size {
				Size::Fit => "w-full flex-1 border max-[800px]:border-0",
				Size::Phone => {
					"h-[844px] max-h-full w-[390px] max-w-full self-center border max-[800px]:border-0"
				}
			})
			.class(style::EDGE)
			// The app's own frame goes in here.
			.child(
				View()
					.id(browser::slot(side))
					.test_id(browser::slot(side))
					.class("absolute inset-0"),
			)
			.children((!build.runs()).then(|| {
				View()
					.class(
						"absolute inset-0 z-10 items-center justify-center gap-3 bg-[var(--dt-paper)] p-6",
					)
					.child(match failure {
						Some(reason) => failed("This version didn't build", reason, "max-h-full"),
						None => building(side),
					})
			})),
	)
}

fn building(side: Side) -> Element {
	View()
		.class("items-center gap-3")
		.child(ActivityIndicator(true).accessibility_label("Building"))
		.child(
			Status(match side {
				Side::Before => "Building the app as it was before the change…",
				Side::After => "Building the app with the change…",
			})
			.class(BODY),
		)
		.child(
			Text(
				"The first build of a version takes the longest. The page opens it when it's ready.",
			)
			.class(HINT)
			.class("max-w-[24rem] text-center"),
		)
}

fn failed(title: &str, reason: &str, height: &str) -> Element {
	View()
		.class("w-full max-w-[60rem] min-h-0 shrink gap-2")
		.class(height)
		.child(Alert(title.to_owned()).class(BODY))
		.child(
			ScrollView().class(WELL).class("min-h-0 shrink").child(
				Text(reason.to_owned())
					.class(MONO)
					.class("text-[13px] leading-normal text-[var(--dt-ink)]"),
			),
		)
}

/// What to do after pointing at something: say what should be different.
fn composer(model: &Model) -> Element {
	let Some(pin) = &model.live.picked else {
		return View().class("hidden");
	};
	let place = pin
		.source
		.as_ref()
		.map(|source| format!("{}:{}", source.file, source.line));
	View()
		.class(
			"absolute bottom-5 z-20 w-[28rem] max-w-[92%] self-center gap-2 rounded-xl border-2 border-[var(--dt-ink)] bg-[var(--dt-paper)] p-3 max-[800px]:bottom-2",
		)
		.role(Role::Region)
		.accessibility_label("Your comment")
		.child(
			View()
				.class("flex-row items-start gap-2")
				.child(
					View()
						.class("min-w-0 flex-1")
						.child(Heading(2, format!("About the {}", pin.label)).class(BODY))
						.children(place.map(|place| Text(place).class(CODE_QUIET).class("truncate"))),
				)
				.child(
					Pressable("Let go of it")
						.class(BUTTON_QUIET)
						.child(line_icon(CROSS, "", "h-4 w-4"))
						.on_press(super::let_go),
				),
		)
		.child(match NOTE.get() {
			Some(note) => note_field(model, "What should be different?").focus_on(note),
			None => note_field(model, "What should be different?"),
		})
		.child(send_button(model))
}

/// The links as codes to scan.
fn codes(model: &Model) -> Element {
	let mut sheet = Modal(model.sharing).role(Role::Dialog);

	if model.sharing {
		sheet = sheet
			.aria_labelled_by([SHARE_TITLE])
			.initial_focus("review-share-close");
	}

	sheet
		.class("items-center justify-center bg-[var(--dt-scrim)] px-4 py-8")
		.on_dismiss(|| super::share(false))
		.children(model.sharing.then(|| {
			let links = &model.links;
			View()
				.class(CARD.replace(style::EDGE, "border-[var(--dt-ink)]"))
				.class("w-full max-w-[46rem] max-h-full overflow-y-scroll")
				.child(
					View()
						.class("flex-row items-center gap-3")
						.child(
							Heading(2, "Open it on another device")
								.id(SHARE_TITLE)
								.class(TITLE)
								.class("flex-1"),
						)
						.child(
							Button("Close")
								.id("review-share-close")
								.class(BUTTON_QUIET)
								.on_press(|| super::share(false)),
						),
				)
				.children((!links.shared).then(|| {
					Text(
						"Only this computer can open these now. Start the review with `lk review --expose` to open it on a phone on the same network.",
					)
					.class(BODY)
				}))
				.child(
					View()
						.class("flex-row flex-wrap gap-4")
						.children(links.phone.as_ref().map(|link| {
							code("In the app", "phone", link, "The review in the app itself, on a phone.")
						}))
						.child(code(
							"This review",
							"guide",
							&links.guide,
							"The tour, with both versions in a browser.",
						))
						.child(code(
							"Before, by itself",
							"before",
							&links.before,
							"The app without the change.",
						))
						.child(code(
							"After, by itself",
							"after",
							&links.after,
							"The app with the change.",
						)),
				)
		}))
}

fn code(title: &str, what: &str, link: &str, hint: &str) -> Element {
	let copied = link.to_owned();
	View()
		.class("w-[13rem] gap-1.5")
		.child(Heading(3, title.to_owned()).class(BODY))
		.child(
			Image(format!("/api/review/qr/{what}"))
				.accessibility_label(format!("A code to scan: {link}"))
				.class("h-[13rem] w-[13rem] rounded-lg"),
		)
		.child(Text(hint.to_owned()).class(HINT))
		.child(
			Button("Copy the link")
				.class(BUTTON)
				.class("self-start")
				.accessibility_label(format!("Copy the link: {title}"))
				.on_press(move || browser::copy(&copied)),
		)
}

fn side_name(side: Side) -> &'static str {
	match side {
		Side::Before => "Before",
		Side::After => "After",
	}
}
