//! The page of a guided review, `lk review`.
//!
//! The same app as `DevTools`, on another route: `lk review` serves this
//! build at `/review`. The page shows the app before and after a change, both
//! running, beside a tour the agent wrote. The reviewer walks through it,
//! uses either version, points at anything, and says what should be
//! different. The agent hears it, changes the app, and the page shows the new
//! build.
//!
//! This module holds what the page knows and what its controls do, [`view`]
//! draws it, and [`browser`] talks to the review and keeps the two running
//! apps in the page.

pub mod browser;
pub mod view;

use leptoskit::reactive::prelude::*;
use leptoskit::reactive::traits::Update as _;
use leptoskit_devtools_protocol::Platform;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::Difference;
use leptoskit_review::Links;
use leptoskit_review::Live;
use leptoskit_review::Note;
use leptoskit_review::Opening;
use leptoskit_review::Room;
use leptoskit_review::Side;
use leptoskit_review::Stop;
use leptoskit_review::Update;
use leptoskit_review::Verdict;

/// The path the review's page is on.
pub const ROUTE: &str = "/review";

/// How the page is getting on with the review.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
	/// It asked for the review.
	#[default]
	Opening,
	/// It has it, and follows it.
	Open,
	/// It had it, and the review stopped answering.
	Lost,
	/// It never got it.
	Refused(String),
}

/// How the two versions share the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
	/// One at a time, in the same place.
	#[default]
	One,
	/// Next to each other, where there is room.
	Both,
}

/// How large the apps are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
	/// As large as fits.
	#[default]
	Fit,
	/// A phone's screen.
	Phone,
}

/// What the side panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
	/// The tour.
	#[default]
	Guide,
	/// What the reviewer asked for, and what the agent said.
	Notes,
}

/// Everything the page knows.
#[derive(Clone, Debug, Default)]
pub struct Model {
	/// How it is getting on.
	pub phase: Phase,
	/// The review, and everything that happened in it.
	pub room: Room,
	/// What is going on right now.
	pub live: Live,
	/// How to reach the review from somewhere else.
	pub links: Links,
	/// How the versions share the page.
	pub layout: Layout,
	/// How large the apps are.
	pub size: Size,
	/// What the side panel shows.
	pub tab: Tab,
	/// Whether the side panel is open on a phone, over the app.
	pub unfolded: bool,
	/// Whether the codes to scan are shown.
	pub sharing: bool,
	/// Whether this page is on a phone, where the LeptosKit app may be too.
	pub on_phone: bool,
	/// Whether the reviewer is saying what has to change before it can go in.
	pub deciding: bool,
	/// The words for the next note.
	pub draft: String,
	/// The words that go with asking for changes.
	pub reason: String,
	/// The difference pointed at in the app, by its place in the list.
	pub pointed_at: Option<usize>,
	/// The last thing that didn't work.
	pub problem: Option<String>,
}

impl Model {
	/// Starts over from what the review says now. What the reviewer was
	/// doing on this page stays.
	pub fn open(&mut self, opening: Opening) {
		self.phase = Phase::Open;
		self.room = opening.room;
		self.live = opening.live;
		self.links = opening.links;
	}

	/// Takes in one update. `false` when some were missed, and the review
	/// has to be asked for again.
	pub fn receive(&mut self, update: Update) -> bool {
		match update {
			Update::Entry { entry } => {
				let last = self.room.entries().last().map_or(0, |entry| entry.seq);

				// The stream starts with what this page may have already.
				if entry.seq <= last {
					return true;
				}

				if matches!(entry.action, Action::Go { .. } | Action::Plan { .. }) {
					self.pointed_at = None;
				}

				self.room.receive(*entry).is_ok()
			}
			Update::Live { live } => {
				let screen = |live: &Live| live.screen.as_ref().map(|screen| screen.route.clone());

				if screen(&self.live) != screen(&live) {
					self.pointed_at = None;
				}

				self.live = *live;
				true
			}
		}
	}

	/// The stops of the tour.
	#[must_use]
	pub fn stops(&self) -> &[Stop] {
		self.room.review().map_or(&[], |review| &review.stops)
	}

	/// The place of the stop everybody is at, from zero.
	#[must_use]
	pub fn position(&self) -> Option<usize> {
		let here = &self.room.stop()?.id;
		self.stops().iter().position(|stop| stop.id == *here)
	}

	/// The stop `by` steps away, when there is one.
	#[must_use]
	pub fn stop_by(&self, by: isize) -> Option<&Stop> {
		let at = self.position()?.checked_add_signed(by)?;
		self.stops().get(at)
	}

	/// What is different on the screen both versions show.
	#[must_use]
	pub fn differences(&self) -> &[Difference] {
		self.live
			.screen
			.as_ref()
			.map_or(&[], |screen| &screen.differences)
	}

	/// How many of the reviewer's notes the agent hasn't finished.
	#[must_use]
	pub fn open_notes(&self) -> usize {
		self.room.open_notes().count()
	}

	/// The screen one version is on, as its running copy in a browser says.
	#[must_use]
	pub fn route(&self, side: Side) -> Option<&str> {
		self.live
			.devices
			.iter()
			.filter(|device| device.side == side && device.platform == Platform::Web)
			.find_map(|device| device.route.as_deref())
	}

	/// Whether a version tells the review what it shows.
	#[must_use]
	pub fn reports(&self, side: Side) -> bool {
		self.live.devices.iter().any(|device| device.side == side)
	}

	/// Whether a version is on screen, on a page with room for both.
	#[must_use]
	pub fn shows(&self, side: Side) -> bool {
		self.layout == Layout::Both || self.room.side() == side
	}
}

/// The notes made at a stop, oldest first.
pub fn notes_at<'model>(
	model: &'model Model,
	stop: &'model str,
) -> impl Iterator<Item = &'model Note> {
	model
		.room
		.notes()
		.iter()
		.filter(move |note| note.stop.as_deref() == Some(stop))
}

thread_local! {
	static MODEL: ArcRwSignal<Model> = ArcRwSignal::new(Model::default());
}

/// Reads the model, so the page renders again when it changes.
pub fn read<T>(read: impl FnOnce(&Model) -> T) -> T {
	MODEL.with(|model| model.with(read))
}

/// Reads the model without subscribing to it.
pub fn peek<T>(read: impl FnOnce(&Model) -> T) -> T {
	MODEL.with(|model| model.with_untracked(read))
}

/// Changes the model.
pub fn update<T>(change: impl FnOnce(&mut Model) -> T) -> T {
	let result = MODEL.with(|model| {
		let mut result = None;
		model.update(|model| result = Some(change(model)));
		result.expect("the update ran")
	});
	browser::settle();
	result
}

/// Takes in one update from the review. `false` when some were missed.
pub fn receive(change: Update) -> bool {
	let picked = |model: &Model| model.live.picked.clone();
	let had = peek(picked);
	let is_whole = update(|model| model.receive(change));
	let has = peek(picked);

	// The tap was in the app, and the app would get the words too: a space
	// presses the button that was just picked.
	if has.is_some() && has != had {
		view::write_note();
	}

	is_whole
}

fn act(action: Action) {
	browser::ask(Ask::Act { action });
}

/// Goes to a stop of the tour.
pub fn go(stop: &str) {
	act(Action::Go {
		stop: stop.to_owned(),
	});
}

/// Goes to the next or the previous stop.
pub fn step(by: isize) {
	if let Some(stop) = peek(|model| model.stop_by(by).map(|stop| stop.id.clone())) {
		go(&stop);
	}
}

/// Shows one version, by itself.
pub fn show(side: Side) {
	update(|model| model.layout = Layout::One);

	if peek(|model| model.room.side() != side) {
		act(Action::Show { side });
	}
}

/// Shows both versions next to each other.
pub fn show_both() {
	update(|model| model.layout = Layout::Both);
}

/// Sets how large the apps are.
pub fn resize(size: Size) {
	update(|model| model.size = size);
}

/// Opens one of the side panel's tabs.
pub fn open_tab(tab: Tab) {
	update(|model| {
		model.tab = tab;
		model.unfolded = true;
	});
}

/// Opens or closes the side panel on a phone.
pub fn unfold(open: bool) {
	update(|model| model.unfolded = open);
}

/// Opens or closes the codes to scan.
pub fn share(open: bool) {
	update(|model| model.sharing = open);
}

/// Leaves for the LeptosKit app, which takes the review from here.
pub fn open_app() {
	if let Some(link) = peek(|model| model.links.app.clone()) {
		browser::leave(&link);
	}
}

/// Waits for a tap on an element in the app, or stops waiting.
pub fn point(on: bool) {
	update(|model| {
		// The app has to be in sight to tap it.
		model.unfolded = false;
		model.live.pointing = on;
		model.live.picked = None;
	});
	browser::ask(Ask::Point { on });
}

/// Lets go of the picked element, and of the words about it.
pub fn let_go() {
	update(|model| {
		model.live.picked = None;
		model.draft.clear();
	});
	browser::ask(Ask::Unpick);
}

/// Edits the next note.
pub fn edit_draft(text: &str) {
	update(|model| text.clone_into(&mut model.draft));
}

/// Sends the note, with the element it is about when one is picked.
pub fn send_note() {
	let note = peek(|model| {
		let text = model.draft.trim();
		(!text.is_empty()).then(|| Action::Note {
			text: text.to_owned(),
			stop: model.room.stop().map(|stop| stop.id.clone()),
			pin: model.live.picked.clone().map(Box::new),
		})
	});

	if let Some(note) = note {
		update(|model| {
			model.draft.clear();
			model.live.picked = None;
			model.tab = Tab::Notes;
		});
		act(note);
	}
}

/// Says whether the stop everybody is at is good, or takes that back when it
/// was said already.
pub fn mark(verdict: Verdict) {
	let action = peek(|model| {
		let stop = model.room.stop()?.id.clone();
		let marked = model
			.room
			.mark(&stop)
			.filter(|mark| !model.room.is_stale(*mark))
			.is_some_and(|mark| mark.verdict == verdict);
		Some(Action::Mark {
			stop,
			verdict: (!marked).then_some(verdict),
		})
	});

	if let Some(action) = action {
		act(action);
	}
}

/// Approves the change.
pub fn approve() {
	update(|model| model.deciding = false);
	act(Action::Decide {
		verdict: Verdict::Good,
		text: String::new(),
	});
}

/// Opens or closes the words that go with asking for changes.
pub fn decide(open: bool) {
	update(|model| model.deciding = open);
}

/// Edits the words that go with asking for changes.
pub fn edit_reason(text: &str) {
	update(|model| text.clone_into(&mut model.reason));
}

/// Asks for changes.
pub fn ask_for_changes() {
	let text = update(|model| {
		model.deciding = false;
		std::mem::take(&mut model.reason)
	});
	act(Action::Decide {
		verdict: Verdict::NeedsWork,
		text: text.trim().to_owned(),
	});
}

/// Outlines what is different in the app, or stops.
pub fn outline(on: bool) {
	update(|model| {
		model.live.outline = on;
		model.pointed_at = None;
	});
	browser::ask(Ask::Outline { on });
}

/// Keeps both versions on the same screen, or lets them go their own way.
pub fn in_step(on: bool) {
	update(|model| model.live.in_step = on);
	browser::ask(Ask::InStep { on });
}

/// Points at one difference in the app, or at all of them again when it is
/// the one pointed at.
pub fn point_at(difference: usize) {
	let (pointed_at, side) = update(|model| {
		model.pointed_at = (model.pointed_at != Some(difference)).then_some(difference);
		// Something that is gone can only be seen before, and something new
		// only after.
		let side = model
			.pointed_at
			.and_then(|at| model.differences().get(at))
			.and_then(|difference| match (&difference.before, &difference.after) {
				(Some(_), None) => Some(Side::Before),
				(None, Some(_)) => Some(Side::After),
				_ => None,
			});
		(model.pointed_at, side.filter(|side| !model.shows(*side)))
	});

	if let Some(side) = side {
		act(Action::Show { side });
	}

	browser::ask(Ask::PointAt {
		difference: pointed_at,
	});
}

/// Puts away the last problem.
pub fn dismiss() {
	update(|model| model.problem = None);
}

/// Says that something didn't work.
pub fn problem(message: impl Into<String>) {
	update(|model| model.problem = Some(message.into()));
}
