//! Finding elements on the screen, by snapshot ref or by name, and acting on
//! them where they are.
//!
//! Phones are read the way `snapshot` prints them, so whatever a snapshot
//! shows can be named: a wide switch is touched where it toggles, a cell and
//! the button that fills it are one element, and what a sheet covers isn't
//! there. So are the texts of a Mac's apps, whose driver also knows ids that a
//! snapshot leaves out. Other desktops and browsers look names up in their
//! driver.

use std::fmt::Write as _;
use std::hash::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::time::Duration;
use std::time::Instant;

use super::Error;
use super::ExecutionContext;
use super::Locator;
use super::Point;
use super::StepValue;
use super::TargetKind;
use super::device;
use super::gestures;
use super::mac;
use super::mouse;
use super::scroll::Direction;
use super::snapshot;
use super::snapshot::Bounds;
use super::snapshot::RefEntry;
use super::snapshot::SnapshotOptions;
use super::snapshot::SnapshotResult;
use super::snapshot::SnapshotSource;
use super::wda;

/// How often an element under the keyboard is scrolled towards the open part
/// of the screen.
const MAX_UNCOVER_SCROLLS: usize = 4;

/// The least height of an element's part above the keyboard that a finger
/// still hits.
const MIN_TOUCH_HEIGHT: i64 = 16;

/// How long to rest between two looks at the screen.
pub(super) const POLL: Duration = Duration::from_millis(250);

/// How long something can take to show up on a Mac before a closed menu's item
/// of that name is taken for what was meant.
const BEFORE_MENUS: Duration = Duration::from_secs(3);

/// How long a web page on a Mac may take to select the text of an input.
const BUSY: Duration = Duration::from_secs(1);

/// How long an iPhone's animations are waited out after an action, and how
/// long an app may take to open.
const SETTLE: Duration = Duration::from_secs(3);
const OPENING: Duration = Duration::from_secs(8);

/// How long after an action the screen is looked at again before it counts as
/// at rest, and how long when nothing on it has changed yet.
const REACTION: Duration = Duration::from_millis(400);
const SLOW_REACTION: Duration = Duration::from_millis(1200);
/// `apksim input` delivers events synchronously on the UI thread, so a screen
/// that shows no change needs a shorter grace window than an emulator.
const APKSIM_SLOW_REACTION: Duration = Duration::from_millis(350);

/// Names an error lists when nothing matched.
const MAX_LISTED_NAMES: usize = 20;

/// What tells one reading of the screen from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
	fingerprint: u64,
	/// Whether Safari is still loading the page.
	loading: bool,
}

impl Seen {
	fn new(tree: &str) -> Self {
		let mut hasher = DefaultHasher::new();
		tree.hash(&mut hasher);
		Self {
			fingerprint: hasher.finish(),
			loading: tree.contains("IsPageLoaded=false"),
		}
	}
}

/// What an action set in motion.
#[derive(Debug, Clone, Copy)]
pub(super) struct Motion {
	since: Instant,
	/// The screen as it was last read before the action.
	before: Option<Seen>,
}

impl Motion {
	/// Whether the screen has changed since the action, or has had the time to.
	fn has_shown(self, now: Option<&Seen>, wait: Duration) -> bool {
		now != self.before.as_ref() || self.since.elapsed() >= wait
	}

	/// Whether a screen that no longer changes has reacted to the action, or
	/// has had the time to.
	fn is_over(self, now: Option<&Seen>) -> bool {
		let needed = if now == self.before.as_ref() {
			SLOW_REACTION
		} else {
			REACTION
		};

		self.since.elapsed() >= needed && now.is_none_or(|now| !now.loading)
	}
}

/// The answer to a ref where only a name can be waited for.
pub(super) fn expectation_error() -> Error {
	Error::Configuration(
		"a ref names an element that a snapshot already found, so there is nothing to wait for; \
		 expect a `text` or `id` instead"
			.to_owned(),
	)
}

/// What an element is looked for, which decides between several with one name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wants {
	/// To touch it: a control rather than the words beside it.
	Touch,
	/// To give it a value: an input, a slider, or a picker.
	Value,
}

impl Wants {
	fn pick(self, found: Vec<RefEntry>) -> Vec<RefEntry> {
		let suits = |entry: &RefEntry| {
			let role = entry.role.as_deref().unwrap_or_default();
			entry.actionable
				&& match self {
					Self::Touch => role != "text",
					Self::Value => matches!(
						role,
						"combobox"
							| "datepicker" | "picker"
							| "popupbutton" | "select"
							| "slider" | "textfield"
					),
				}
		};

		if found.len() > 1 && found.iter().any(suits) {
			found.into_iter().filter(suits).collect()
		} else {
			found
		}
	}
}

/// An element found on the screen, and how it was read.
pub(super) struct Found {
	source: SnapshotSource,
	/// `e3`, or nothing for an element found by name.
	id: String,
	entry: RefEntry,
	x: i64,
	y: i64,
}

impl Found {
	/// The first element with this id on a screen that the driver read.
	pub(super) fn with_id(screen: &SnapshotResult, id: &str) -> Option<Self> {
		let entry = screen
			.shown
			.iter()
			.find(|entry| entry.id.as_deref() == Some(id))?;
		let (x, y) = entry.bounds.center();
		Some(Self {
			source: SnapshotSource::Driver,
			id: String::new(),
			entry: entry.clone(),
			x,
			y,
		})
	}

	pub(super) fn bounds(&self) -> Bounds {
		self.entry.bounds
	}

	pub(super) fn entry(&self) -> &RefEntry {
		&self.entry
	}

	/// The same element on a later screen, unless it has moved.
	pub(super) fn again<'a>(&self, screen: &'a SnapshotResult) -> Option<&'a RefEntry> {
		screen
			.shown
			.iter()
			.find(|entry| entry.role == self.entry.role && entry.bounds == self.entry.bounds)
	}

	/// What a finger can press: the element, or a point of it when something
	/// covers its middle.
	pub(super) fn touchable(&self) -> Bounds {
		if self.entry.bounds.center() == (self.x, self.y) {
			return self.entry.bounds;
		}

		Bounds {
			x1: self.x,
			y1: self.y,
			x2: self.x,
			y2: self.y,
		}
	}

	/// What the element is and where, after `verb`.
	pub(super) fn words(&self, verb: &str) -> String {
		snapshot::format_ref_action(verb, &self.id, &self.entry, self.x, self.y)
	}

	fn report(&self, verb: &str) -> StepValue {
		StepValue::text(self.words(verb))
	}
}

impl ExecutionContext {
	/// Whether names are looked up in the snapshot's own tree: always on
	/// iPhones, and on Android until a step needs the driver.
	pub(super) fn reads_tree(&self) -> bool {
		match self.target.kind {
			TargetKind::IosSimulator | TargetKind::IosDevice => true,
			TargetKind::Android => self.driver.is_none(),
			_ => false,
		}
	}

	/// Whether an expectation about `locator` is answered from the tree. Most
	/// ids of a Mac's app are only in its driver.
	pub(super) fn expects_from_tree(&self, locator: &Locator) -> bool {
		self.reads_tree()
			|| (self.target.kind == TargetKind::Macos && matches!(locator, Locator::Text(_)))
	}

	/// Reads the screen and prints it with `options`.
	pub(super) fn read_screen(
		&mut self,
		options: &SnapshotOptions,
		use_driver: bool,
	) -> Result<(SnapshotResult, SnapshotSource), Error> {
		let (seen, source) = self.read_tree(options, use_driver)?;
		Ok((self.without_covered(seen, options), source))
	}

	/// The same screen without the elements that others cover. An iPhone tells
	/// which those are, but only when asked, and that takes it longer.
	fn without_covered(
		&mut self,
		seen: SnapshotResult,
		options: &SnapshotOptions,
	) -> SnapshotResult {
		if !seen.overlapping || !self.is_apple_phone() {
			return seen;
		}

		self.driver()
			.ok()
			.and_then(|driver| wda::tree(driver, true).ok())
			.and_then(|tree| snapshot::render_snapshot(&tree, options).ok())
			.unwrap_or(seen)
	}

	pub(super) fn is_apple_phone(&self) -> bool {
		matches!(
			self.target.kind,
			TargetKind::IosSimulator | TargetKind::IosDevice
		)
	}

	/// Reads the screen as the device lists it, covered elements included.
	pub(super) fn read_tree(
		&mut self,
		options: &SnapshotOptions,
		use_driver: bool,
	) -> Result<(SnapshotResult, SnapshotSource), Error> {
		let (xml, source) = match self.target.kind {
			TargetKind::Android if self.driver.is_none() && !use_driver => (
				device::android_screen_with_cache(
					&self.target,
					self.remote.as_ref(),
					self.tool_timeout(),
					&mut self.android_cache,
				)?,
				SnapshotSource::Adb,
			),
			TargetKind::IosSimulator | TargetKind::IosDevice => {
				let driver = self.driver()?;
				let tree = match wda::tree(driver, false) {
					// What the driver can't do in time it can't do more slowly.
					Err(error @ Error::Timeout(_)) => return Err(error),
					Err(_) => driver.source()?,
					Ok(tree) => tree,
				};

				(tree, SnapshotSource::Driver)
			}
			TargetKind::Android => (self.driver()?.source()?, SnapshotSource::Driver),
			TargetKind::Macos => (
				mac::keep_line_breaks(&self.driver()?.source()?),
				SnapshotSource::Driver,
			),
			kind => {
				return Err(Error::Configuration(format!(
					"snapshot is not supported on {} targets; use the `source` step instead",
					kind.as_str()
				)));
			}
		};

		self.seen = Some(Seen::new(&mac::without_game_center(&xml)));
		let (shown, hints) = snapshot::render_snapshot_with_hints(&xml, options)?;
		self.pages.clone_from(&shown.pages);
		self.empty_inputs = hints.empty_inputs;

		if self.target.kind == TargetKind::Android
			&& let Some(serial) = self.target.device.as_deref()
			&& shown.width > 0
			&& shown.height > 0
		{
			self.android_cache
				.set_display_size(serial, (shown.width, shown.height));
		}

		Ok((shown, source))
	}

	/// Notes that something was just done to the screen, which shows a moment
	/// later.
	pub(super) fn acted(&mut self) {
		self.motion = Some(Motion {
			since: Instant::now(),
			before: self.seen,
		});
	}

	/// [`Self::read_screen`], once what the last action set in motion is over:
	/// a page that slides in is somewhere else a moment later.
	pub(super) fn read_settled(
		&mut self,
		options: &SnapshotOptions,
		use_driver: bool,
	) -> Result<(SnapshotResult, SnapshotSource), Error> {
		let mut seen = self.read_tree(options, use_driver)?;
		let start = Instant::now();
		let motion = self.motion.take();
		let reaction_wait = if self.target.kind == TargetKind::Android
			&& self
				.target
				.device
				.as_deref()
				.is_some_and(|serial| self.android_cache.is_apksim(serial))
		{
			APKSIM_SLOW_REACTION
		} else {
			SLOW_REACTION
		};

		// Android's reader waits until nothing moves, but what was done may not
		// have shown by then.
		while self.target.kind == TargetKind::Android
			&& motion.is_some_and(|motion| !motion.has_shown(self.seen.as_ref(), reaction_wait))
		{
			std::thread::sleep(POLL);
			seen = self.read_tree(options, use_driver)?;
		}

		if !self.is_apple_phone() && self.target.kind != TargetKind::Macos {
			return Ok(seen);
		}

		let mut rests = motion.is_none();

		while (!rests && start.elapsed() < SETTLE)
			|| (seen.0.is_opening_app() && start.elapsed() < OPENING)
		{
			std::thread::sleep(POLL);
			let next = self.read_tree(options, use_driver)?;
			rests = next.0.hash == seen.0.hash
				&& motion.is_none_or(|motion| motion.is_over(self.seen.as_ref()));
			seen = next;
		}

		Ok((self.without_covered(seen.0, options), seen.1))
	}

	/// Captures a compact accessibility tree with refs and saves the ref table
	/// for the steps and commands that follow.
	pub(super) fn capture_snapshot(
		&mut self,
		index: usize,
		options: &SnapshotOptions,
		use_driver: bool,
	) -> Result<StepValue, Error> {
		let before = self.motion.and_then(|motion| motion.before);
		let (rendered, source) = self.read_settled(options, use_driver)?;
		let is_idle = std::mem::take(&mut self.clicked)
			&& self.target.kind == TargetKind::Macos
			&& before.is_some()
			&& before == self.seen;
		let table = snapshot::RefTable {
			target: snapshot::RefTarget::from_target_and_remote(&self.target, self.remote.as_ref()),
			source,
			hash: rendered.hash,
			width: rendered.width,
			height: rendered.height,
			refs: rendered.refs,
			application: self.target.application.clone(),
			interactive: options.interactive,
			depth: options.depth,
		};

		let artifact = if rendered.unchanged {
			None
		} else {
			snapshot::save_ref_table(&snapshot::ref_table_path(&self.target), &table)?;
			let path = self.artifacts.join(format!("{index:02}-snapshot.txt"));
			std::fs::write(&path, &rendered.output)?;
			Some(path)
		};

		self.refs = Some(table);

		Ok(StepValue {
			artifact,
			..StepValue::text(if is_idle {
				after_an_idle_click(&rendered.output)
			} else {
				rendered.output
			})
		})
	}

	/// Finds the element behind a ref on the screen as it is now.
	fn find_ref(&mut self, raw: &str) -> Result<Found, Error> {
		let target =
			snapshot::RefTarget::from_target_and_remote(&self.target, self.remote.as_ref());

		let table = match self.refs.take() {
			Some(table) => table,
			None => snapshot::load_ref_table(&snapshot::ref_table_path(&self.target))?,
		};

		let resolved = table
			.resolve_with_id(&target, raw)
			.map(|(id, entry)| (id.to_owned(), entry.clone()));

		let (id, before) = match resolved {
			Ok(found) => found,
			Err(error) => {
				self.refs = Some(table);
				return Err(error);
			}
		};

		if self.target.application.is_none() {
			self.target.application.clone_from(&table.application);
		}

		let use_driver = table.source == SnapshotSource::Driver;
		let look = |context: &mut Self| -> Result<(RefEntry, SnapshotResult), Error> {
			let (now, _) = context.read_settled(&table.options(), use_driver)?;
			Ok((table.relocate(&id, &now)?, now))
		};

		let found = match look(self) {
			Ok((entry, now)) => self.uncover(entry, &now, look),
			// `uiautomator` can't read a screen that never stops moving, such as
			// a video. The element is then where it was.
			Err(Error::Tool { .. }) if table.source == SnapshotSource::Adb => {
				let (x, y) = before.bounds.center();
				Ok((before, x, y))
			}

			Err(error) => Err(error),
		};

		let source = table.source;
		self.refs = Some(table);
		let (entry, x, y) = found?;

		Ok(Found {
			source,
			id,
			entry,
			x,
			y,
		})
	}

	/// Gets an element out from under the keyboard, and says where to touch it.
	fn uncover(
		&mut self,
		mut entry: RefEntry,
		first: &SnapshotResult,
		mut look: impl FnMut(&mut Self) -> Result<(RefEntry, SnapshotResult), Error>,
	) -> Result<(RefEntry, i64, i64), Error> {
		let mut keyboard = first.keyboard;

		for _ in 0..MAX_UNCOVER_SCROLLS {
			let Some(keys) = keyboard.filter(|_| entry.covered) else {
				break;
			};
			let above = Bounds {
				y2: entry.bounds.y2.min(keys.y1),
				..entry.bounds
			};

			if above.y2 - above.y1 >= MIN_TOUCH_HEIGHT {
				let (x, y) = above.center();

				return Ok((entry, x, y));
			}

			if !self.is_apple_phone() {
				break;
			}

			let x = first.width / 2;
			let from = keys.y1 - 24;
			let distance = (entry.bounds.center().1 - keys.y1 + 60).min(from - first.height / 6);

			if distance <= 0 {
				break;
			}

			let before = entry.bounds;
			self.driver()?.pan(
				Point { x, y: from },
				Point {
					x,
					y: from - distance,
				},
				600,
			)?;
			self.acted();
			let (next, now) = look(self)?;
			keyboard = now.keyboard;
			entry = next;

			if entry.bounds == before {
				break;
			}
		}

		// Where nothing scrolls far enough, the keyboard has to go.
		if entry.covered && self.close_keyboard(first)? {
			(entry, _) = look(self)?;
		}

		if entry.covered {
			return Err(Error::Configuration(format!(
				"{} is under the keyboard and doesn't scroll into view; close the keyboard first, \
				 with its return key or a tap on an empty place",
				snapshot::describe(&entry)
			)));
		}

		let (x, y) = entry.bounds.center();
		Ok((entry, x, y))
	}

	/// Closes the keyboard: with Android's back button, or the "Done" that some
	/// apps have on top of an iPhone's.
	fn close_keyboard(&mut self, screen: &SnapshotResult) -> Result<bool, Error> {
		let Some(keys) = screen.keyboard else {
			return Ok(false);
		};

		if self.target.kind == TargetKind::Android {
			device::key_with_cache(
				&self.target,
				self.remote.as_ref(),
				"BACK",
				self.tool_timeout(),
				&mut self.android_cache,
			)?;
			self.acted();

			return Ok(true);
		}

		// A page's own "Done" saves or leaves it.
		let done = screen.shown.iter().find(|entry| {
			let y = entry.bounds.center().1;
			entry.actionable
				&& !entry.covered
				&& entry.label.as_deref() == Some("Done")
				&& (keys.y1..keys.y2).contains(&y)
		});

		let Some(done) = done else {
			return Ok(false);
		};
		let (x, y) = done.bounds.center();
		self.driver()?.tap_at(x, y)?;
		self.acted();
		Ok(true)
	}

	/// Waits for the one element on the screen that `locator` names, and
	/// scrolls to it when the page has it further on.
	fn find_named(&mut self, locator: &Locator, wants: Wants) -> Result<Found, Error> {
		let start = Instant::now();
		let wait = Duration::from_secs(self.target.wait_seconds);
		let mut scrolled = false;

		loop {
			let (now, source) = self.read_settled(&SnapshotOptions::default(), false)?;
			let mut matches = wants.pick(closest(&now.shown, locator));

			if matches.is_empty() && self.target.kind == TargetKind::Macos {
				matches = wants.pick(closest(&menu_items(&now), locator));
			}

			if let [entry] = matches.as_slice() {
				let entry = entry.clone();
				let look = |context: &mut Self| -> Result<(RefEntry, SnapshotResult), Error> {
					let (now, _) = context.read_settled(&SnapshotOptions::default(), false)?;
					let entry = wants
						.pick(closest(&now.shown, locator))
						.into_iter()
						.next()
						.ok_or_else(|| missing(locator, &now))?;
					Ok((entry, now))
				};
				let (entry, x, y) = self.uncover(entry, &now, look)?;
				return Ok(Found {
					source,
					id: String::new(),
					entry,
					x,
					y,
				});
			}

			if matches.len() > 1 {
				return Err(ambiguous(locator, &matches));
			}

			if let Some(way) = way_to(&now, locator).filter(|_| !scrolled) {
				scrolled = true;
				// Without luck the wait goes on: it may still move in by itself.
				let _ = self.scroll_to(locator, Some(way));
				continue;
			}

			if start.elapsed() >= BEFORE_MENUS.min(wait)
				&& let Some(error) = self.closed_menu(locator)
			{
				return Err(error);
			}

			if start.elapsed() >= wait {
				return Err(missing(locator, &now));
			}

			std::thread::sleep(POLL);
		}
	}

	/// Says which closed menu of a Mac's app has the item that `locator` names.
	fn closed_menu(&mut self, locator: &Locator) -> Option<Error> {
		let Locator::Text(text) = locator else {
			return None;
		};

		if self.target.kind != TargetKind::Macos {
			return None;
		}

		let tree = self.driver().ok()?.source().ok()?;
		mac::way_to_closed_menu(&tree, &plain(text)).map(Error::Timeout)
	}

	/// The element with an id that the snapshot of a Mac's app shows, if any.
	fn find_shown_id(&mut self, locator: &Locator) -> Option<Found> {
		// What the tree can't tell, the driver still may.
		let (now, source) = self.read_settled(&SnapshotOptions::default(), false).ok()?;
		let mut matches = matching(&now.shown, locator);

		if matches.len() != 1 {
			return None;
		}

		let entry = matches.remove(0);
		let (x, y) = entry.bounds.center();
		Some(Found {
			source,
			id: String::new(),
			entry,
			x,
			y,
		})
	}

	/// Finds what a step acts on, or nothing when the driver has to look it up
	/// itself.
	pub(super) fn find(&mut self, locator: &Locator) -> Result<Option<Found>, Error> {
		self.find_for(locator, Wants::Touch)
	}

	fn find_for(&mut self, locator: &Locator, wants: Wants) -> Result<Option<Found>, Error> {
		match locator {
			Locator::Ref(raw) => self.find_ref(raw).map(Some),
			Locator::Text(_) | Locator::Id(_) | Locator::AccessibilityId(_)
				if self.reads_tree() =>
			{
				self.find_named(locator, wants).map(Some)
			}

			Locator::Text(_) if self.target.kind == TargetKind::Macos => {
				self.find_named(locator, wants).map(Some)
			}

			Locator::Id(_) | Locator::AccessibilityId(_)
				if self.target.kind == TargetKind::Macos =>
			{
				Ok(self.find_shown_id(locator))
			}
			_ => Ok(None),
		}
	}

	/// Whether the screen shows what `locator` names, waiting until it does or,
	/// for `present == false`, until it is gone.
	pub(super) fn expect(&mut self, locator: &Locator, present: bool) -> Result<(), Error> {
		let deadline = Instant::now() + Duration::from_secs(self.target.wait_seconds);

		loop {
			let (now, _) = self.read_screen(&SnapshotOptions::default(), false)?;
			let matches = matching(&now.shown, locator);

			match (present, matches.len()) {
				(true, 1) | (false, 0) => return Ok(()),

				(true, 0) if Instant::now() >= deadline => return Err(missing(locator, &now)),
				(true, 0) => {}
				(true, _) => return Err(ambiguous(locator, &matches)),

				(false, _) if Instant::now() >= deadline => {
					return Err(Error::Timeout(format!(
						"{} is still on the screen",
						name(locator)
					)));
				}

				(false, _) => {}
			}

			std::thread::sleep(POLL);
		}
	}

	/// Waits until the element that `locator` names shows exactly `text`.
	pub(super) fn expect_shown(&mut self, locator: &Locator, text: &str) -> Result<(), Error> {
		let deadline = Instant::now() + Duration::from_secs(self.target.wait_seconds);

		loop {
			let (now, _) = self.read_screen(&SnapshotOptions::default(), false)?;
			let matches = matching(&now.shown, locator);

			if matches.len() > 1 {
				return Err(ambiguous(locator, &matches));
			}

			let shown = matches
				.first()
				.map(|entry| entry.value.as_ref().or(entry.label.as_ref()).cloned());

			// A text of several lines may be given on one.
			let one_line = |shown: &str| shown == text || shown.replace('\n', " ") == text;

			if shown.as_ref().is_some_and(|shown| {
				shown.as_deref().is_some_and(one_line) || matches[0].label.as_deref() == Some(text)
			}) {
				return Ok(());
			}

			if Instant::now() >= deadline {
				return Err(match shown {
					None => missing(locator, &now),
					Some(shown) => Error::Timeout(format!(
						"{} shows {:?}, not {text:?}",
						name(locator),
						shown.unwrap_or_default()
					)),
				});
			}

			std::thread::sleep(POLL);
		}
	}

	pub(super) fn touch(&mut self, found: &Found) -> Result<(), Error> {
		self.touch_at(found, found.x)
	}

	/// Touches an element at `x` instead of its middle.
	pub(super) fn touch_at(&mut self, found: &Found, x: i64) -> Result<(), Error> {
		self.clicked = true;

		match found.source {
			SnapshotSource::Adb => device::tap_point_with_cache(
				&self.target,
				self.remote.as_ref(),
				x,
				found.y,
				self.tool_timeout(),
				&mut self.android_cache,
			),
			SnapshotSource::Driver
				if self.target.kind == TargetKind::Macos
					&& found.entry.role.as_deref() == Some("menuitem") =>
			{
				let place = Point { x, y: found.y };
				mouse::click_in_menu(self.driver()?, &found.entry, place)
			}
			SnapshotSource::Driver => self.driver()?.tap_at(x, found.y),
		}
	}

	pub(super) fn tap(&mut self, locator: &Locator) -> Result<StepValue, Error> {
		let Some(found) = self.find(locator)? else {
			return self.driver()?.tap(locator).map(|()| StepValue::default());
		};
		self.touch(&found)?;
		Ok(found.report("tapped"))
	}

	/// Taps an element twice in a row, or double-clicks it with a mouse.
	pub(super) fn double_tap(&mut self, locator: &Locator) -> Result<StepValue, Error> {
		let is_mac = self.target.kind == TargetKind::Macos;
		let verb = if is_mac {
			"double-clicked"
		} else {
			"double-tapped"
		};

		if let Some(found) = self.find(locator)? {
			self.clicked = true;
			self.double_tap_at(found.x, found.y)?;

			return Ok(found.report(verb));
		}

		let pointer = match self.target.kind {
			TargetKind::Web => "mouse",
			kind => gestures::session_pointer_type(kind),
		};

		let driver = self.driver()?;
		let element = driver.element(locator)?;

		if is_mac {
			driver.execute(
				"macos: doubleClick",
				&serde_json::json!({ "elementId": element }),
			)?;
		} else {
			driver.perform_actions(&gestures::double_tap_element_actions(pointer, &element))?;
		}

		Ok(StepValue::text(format!("{verb} {}", name(locator))))
	}

	/// Taps a point twice in a row.
	pub(super) fn double_tap_at(&mut self, x: i64, y: i64) -> Result<(), Error> {
		if self.target.kind == TargetKind::Android && self.driver.is_none() {
			return device::double_tap_point_with_cache(
				&self.target,
				self.remote.as_ref(),
				Point { x, y },
				self.tool_timeout(),
				&mut self.android_cache,
			);
		}

		self.driver()?.double_tap_at(x, y)
	}

	pub(super) fn hold(
		&mut self,
		locator: &Locator,
		duration_ms: Option<u64>,
	) -> Result<StepValue, Error> {
		// What opens the menu of an element on a phone is the right button here.
		if self.target.kind == TargetKind::Macos && duration_ms.is_none() {
			return self.right_click(locator);
		}

		let duration = duration_ms.unwrap_or(gestures::HOLD_MS);
		let Some(found) = self.find(locator)? else {
			return self
				.driver()?
				.hold(locator, duration)
				.map(|()| StepValue::default());
		};

		match found.source {
			SnapshotSource::Adb => device::inject_long_press_with_cache(
				&self.target,
				self.remote.as_ref(),
				found.x,
				found.y,
				duration,
				self.tool_timeout() + Duration::from_millis(duration),
				&mut self.android_cache,
			)?,
			SnapshotSource::Driver => self.driver()?.long_press_at(found.x, found.y, duration)?,
		}

		Ok(found.report("held"))
	}

	fn right_click(&mut self, locator: &Locator) -> Result<StepValue, Error> {
		if let Some(found) = self.find(locator)? {
			self.clicked = true;
			mouse::right_click(self.driver()?, found.x, found.y)?;

			return Ok(found.report("right-clicked"));
		}

		let driver = self.driver()?;
		let element = driver.element(locator)?;
		driver.execute(
			"macos: rightClick",
			&serde_json::json!({ "elementId": element }),
		)?;
		Ok(StepValue::text(format!("right-clicked {}", name(locator))))
	}

	pub(super) fn enter_text(&mut self, locator: &Locator, text: &str) -> Result<StepValue, Error> {
		let Some(found) = self.find_for(locator, Wants::Value)? else {
			if self.target.kind == TargetKind::Macos && !text.is_ascii() {
				self.driver()?.tap(locator)?;
				self.press_key("cmd+a")?;
				self.type_text(text)?;
			} else {
				self.driver()?.enter_text(locator, text)?;
			}

			return Ok(StepValue::default());
		};

		if let Some(set) = self.adjust(&found, text)? {
			return Ok(set);
		}

		if self.target.kind == TargetKind::Macos && is_only_clicked(found.entry()) {
			return Err(Error::Configuration(format!(
				"{} is nothing to type into; `tap` clicks it, and `type_text` types where the \
				 focus is",
				snapshot::describe(found.entry())
			)));
		}

		if self.target.kind == TargetKind::Macos
			&& let Some(named) = self.name_file(&found, text)?
		{
			return Ok(StepValue::text(named));
		}

		let already_empty = self.empty_inputs.contains(&found.bounds());
		self.touch(&found)?;

		if self.target.kind == TargetKind::Macos {
			let shown = self.type_over(&found, text)?;
			let typed = found.words("typed into");

			return Ok(StepValue::text(match shown {
				Some(shown) => format!("{typed}, which made {shown:?} of it"),
				None => typed,
			}));
		}

		match found.source {
			SnapshotSource::Adb => device::replace_text_with_cache(
				&self.target,
				self.remote.as_ref(),
				text,
				already_empty,
				self.tool_timeout(),
				&mut self.android_cache,
			)?,
			SnapshotSource::Driver => self.driver()?.replace_focused_text(text)?,
		}

		Ok(found.report("typed into"))
	}

	/// Replaces the text of a Mac's input that was just clicked. The driver can't
	/// tell which input has the focus.
	///
	/// Letters can get lost: a web page that is busy selects the old text late,
	/// and the first letters of the new one go with it. Programs that listen to
	/// the keyboard, such as launchers, swallow some in the middle. An input that
	/// leaves out the same letters twice does so itself, as one for numbers does,
	/// and then this returns what it shows.
	pub(super) fn type_over(&mut self, found: &Found, text: &str) -> Result<Option<String>, Error> {
		let mut last = None;

		for patience in [Duration::ZERO, BUSY, BUSY] {
			self.press_key("cmd+a")?;
			std::thread::sleep(patience);

			if text.is_empty() {
				return self.press_key("backspace").map(|()| None);
			}

			self.type_text(text)?;

			// A line break may have sent the text, so it isn't typed twice.
			if text.contains('\n') {
				return Ok(None);
			}

			let shown = self.held_by(found)?;

			if !has_lost_letters(shown.as_deref(), text) {
				return Ok(None);
			}

			if shown == last {
				return Ok(shown);
			}

			last = shown;
		}

		Err(Error::Timeout(format!(
			"{} loses letters of the text, and shows {:?} now; type it again in shorter parts with \
			 `type_text`",
			snapshot::describe(found.entry()),
			last.unwrap_or_default()
		)))
	}

	/// What an input shows now.
	fn held_by(&mut self, found: &Found) -> Result<Option<String>, Error> {
		// The next look is still to be compared with the screen before the text.
		let before = self.seen;
		let (screen, _) = self.read_tree(&SnapshotOptions::default(), false)?;
		self.seen = before;
		Ok(found.again(&screen).and_then(|entry| entry.value.clone()))
	}
}

/// A snapshot after a click on an element of a Mac's app that did nothing.
/// Apple's Chess, for one, lists its squares upside down.
fn after_an_idle_click(shown: &str) -> String {
	format!(
		"{shown}\n… nothing that the app lists changed after the click. Look at a `screenshot`: \
		 the app may show more than it lists, or list an element in the wrong place. `tap_point` \
		 (`tap --at X,Y`) clicks where the picture shows it"
	)
}

/// Whether an input shows the text that was typed without some of its letters.
/// One that is full, or shows only the start of a long text, has lost none.
fn has_lost_letters(shown: Option<&str>, typed: &str) -> bool {
	let shown = plain(shown.unwrap_or_default());
	let typed = plain(typed);
	let mut rest = typed.chars();

	!shown.is_empty()
		&& !typed.starts_with(&shown)
		&& shown
			.chars()
			.all(|letter| rest.any(|typed| typed == letter))
}

/// [`matching`], or else what goes by nearly that name: in other capitals, with
/// typographic quotes, or as the first part of a longer one. iOS reads a row
/// as "Larger Text, Off". At last, what has it as the id that a snapshot shows.
pub(super) fn closest(entries: &[RefEntry], locator: &Locator) -> Vec<RefEntry> {
	let exact = matching(entries, locator);
	let Locator::Text(text) = locator else {
		return exact;
	};

	if !exact.is_empty() {
		return exact;
	}

	let wanted = plain(text);
	let near = |accepts: &dyn Fn(&str) -> bool| {
		matching_by(entries, |entry| {
			let name = entry.label.as_ref();
			let name = name.or_else(|| entry.value.as_ref().filter(|_| is_picker(entry)));
			name.is_some_and(|name| accepts(&plain(name)))
		})
	};
	let same = near(&|label| label == wanted);

	if !same.is_empty() || wanted.is_empty() {
		return same;
	}

	let longer = near(&|label| {
		label
			.strip_prefix(&wanted)
			.is_some_and(|rest| rest.starts_with(','))
	});

	if longer.is_empty() {
		matching(entries, &Locator::Id(text.trim().to_owned()))
	} else {
		longer
	}
}

/// Which way to scroll for what `locator` names, when the page has that beside
/// the screen.
pub(super) fn way_to(screen: &SnapshotResult, locator: &Locator) -> Option<Direction> {
	let beside: Vec<RefEntry> = screen
		.beside
		.iter()
		.map(|(_, entry)| entry.clone())
		.collect();
	let first = closest(&beside, locator).into_iter().next()?;
	screen
		.beside
		.iter()
		.find(|(_, entry)| *entry == first)
		.map(|(way, _)| *way)
}

/// The items of a Mac's open menu, with those that a long one shows only after
/// it scrolls. The click on one scrolls to it.
pub(super) fn menu_items(screen: &SnapshotResult) -> Vec<RefEntry> {
	let beside = screen.beside.iter().map(|(_, entry)| entry);

	screen
		.shown
		.iter()
		.chain(beside)
		.filter(|entry| entry.role.as_deref() == Some("menuitem"))
		.cloned()
		.collect()
}

/// A name the way people type it.
pub(super) fn plain(name: &str) -> String {
	name.trim()
		.chars()
		.map(|letter| match letter {
			'\u{2018}' | '\u{2019}' => '\'',
			'\u{201c}' | '\u{201d}' => '"',
			'\u{a0}' | '\u{202f}' | '\n' => ' ',
			'\u{2010}' | '\u{2011}' => '-',
			other => other,
		})
		.collect::<String>()
		.trim_end_matches(['\u{2026}', '.', ':', ' '])
		.to_lowercase()
}

/// A picker wheel has no name but what it shows.
fn is_picker(entry: &RefEntry) -> bool {
	entry.role.as_deref() == Some("picker") && entry.label.is_none()
}

/// What the screen shows under the name `locator` gives. A box that has its name
/// from the heading in it counts once.
fn matching(entries: &[RefEntry], locator: &Locator) -> Vec<RefEntry> {
	matching_by(entries, |entry| match locator {
		Locator::Text(text) => {
			entry.label.as_deref() == Some(text.trim())
				|| (entry.value.as_deref() == Some(text.trim())
					&& (!entry.actionable || is_picker(entry)))
		}
		Locator::Id(id) => {
			let short = id.split_once(":id/").map_or(id.as_str(), |(_, rest)| rest);
			entry.id.as_deref() == Some(short)
		}
		Locator::AccessibilityId(id) => {
			entry.id.as_deref() == Some(id.as_str()) || entry.label.as_deref() == Some(id.as_str())
		}
		_ => false,
	})
}

fn matching_by(entries: &[RefEntry], is_named: impl Fn(&RefEntry) -> bool) -> Vec<RefEntry> {
	let found: Vec<&RefEntry> = entries.iter().filter(|entry| is_named(entry)).collect();
	let touchable: Vec<&RefEntry> = found
		.iter()
		.copied()
		.filter(|entry| entry.actionable)
		.collect();
	// "Save" the button wins over "Save" the heading.
	let found = if touchable.is_empty() {
		innermost(&found)
	} else {
		touchable
	};

	found.into_iter().cloned().collect()
}

/// Leaves out what lies around another one of these, such as a page around the
/// heading that is also its title.
fn innermost<'a>(found: &[&'a RefEntry]) -> Vec<&'a RefEntry> {
	found
		.iter()
		.enumerate()
		.filter(|(at, outer)| {
			!found.iter().enumerate().any(|(other, inner)| {
				let same = inner.bounds == outer.bounds;
				other != *at && outer.bounds.encloses(inner.bounds) && (!same || other > *at)
			})
		})
		.map(|(_, entry)| *entry)
		.collect()
}

pub(super) fn name(locator: &Locator) -> String {
	match locator {
		Locator::Id(id) => format!("id {id:?}"),
		Locator::AccessibilityId(id) => format!("accessibility id {id:?}"),
		Locator::Text(text) => format!("{text:?}"),
		Locator::Css(value) | Locator::Xpath(value) | Locator::Ref(value) => value.clone(),
	}
}

/// Whether this is a control of a Mac's app that is only clicked. Typing into it
/// would do something else than what was asked for.
fn is_only_clicked(entry: &RefEntry) -> bool {
	matches!(
		entry.role.as_deref(),
		Some(
			"button"
				| "checkbox" | "disclosure"
				| "icon" | "link"
				| "menubaritem"
				| "menubutton"
				| "menuitem" | "radio"
				| "switch" | "tab"
		)
	)
}

fn is_scrollable(entry: &RefEntry) -> bool {
	matches!(entry.role.as_deref(), Some("scroll" | "list" | "webview"))
}

/// The input that has these words somewhere in its text.
fn input_with<'a>(screen: &'a SnapshotResult, locator: &Locator) -> Option<&'a RefEntry> {
	let Locator::Text(words) = locator else {
		return None;
	};

	screen.shown.iter().find(|entry| {
		entry.role.as_deref() == Some("textfield")
			&& entry
				.value
				.as_ref()
				.is_some_and(|text| text.contains(words.trim()))
	})
}

/// Says what the screen shows instead, and how to get to what was asked for if
/// something there tells: it may be a part of a text, or farther down.
fn missing(locator: &Locator, screen: &SnapshotResult) -> Error {
	let mut names: Vec<&str> = Vec::new();

	for label in screen
		.shown
		.iter()
		.filter(|entry| entry.actionable)
		.filter_map(|entry| entry.label.as_deref())
	{
		if !names.contains(&label) {
			names.push(label);
		}
	}

	let mut message = format!("nothing on the screen is named {}", name(locator));

	if !names.is_empty() {
		let listed = names
			.iter()
			.take(MAX_LISTED_NAMES)
			.map(|label| format!("{label:?}"))
			.collect::<Vec<_>>()
			.join(", ");
		let _ = write!(message, "; it shows {listed}");

		if names.len() > MAX_LISTED_NAMES {
			let _ = write!(message, " and {} more", names.len() - MAX_LISTED_NAMES);
		}
	}

	if let Some(input) = input_with(screen, locator) {
		let _ = write!(
			message,
			". It is a part of the text in {}. On a Mac, `cmd+f`, the text, `enter`, and `escape` \
			 select it there",
			snapshot::describe(input)
		);
	} else if way_to(screen, locator).is_some() {
		message.push_str(". The page has it beside the screen, but scrolling didn't bring it in");
	} else if screen.shown.iter().any(is_scrollable) {
		message.push_str(". `scroll_to` looks for it on the rest of the page");
	}

	message.push_str(". Take a snapshot to see all of the screen");
	Error::Timeout(message)
}

fn ambiguous(locator: &Locator, matches: &[RefEntry]) -> Error {
	let places = matches
		.iter()
		.take(MAX_LISTED_NAMES)
		.map(|entry| {
			let (x, y) = entry.bounds.center();
			format!("{} at {x},{y}", entry.role.as_deref().unwrap_or("element"))
		})
		.collect::<Vec<_>>()
		.join(", ");
	Error::Ambiguous {
		selector: format!("{} ({places})", name(locator)),
		count: matches.len(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn screen(labels: &[&str]) -> SnapshotResult {
		let rows = labels
			.iter()
			.enumerate()
			.map(|(index, label)| {
				let top = 100 + index * 60;
				format!(
					r#"<XCUIElementTypeButton type="XCUIElementTypeButton" label="{label}" enabled="true" x="0" y="{top}" width="400" height="50"/>"#
				)
			})
			.collect::<Vec<_>>()
			.concat();
		snapshot::render_snapshot(
			&format!(
				r#"<AppiumAUT><XCUIElementTypeApplication type="XCUIElementTypeApplication" x="0" y="0" width="400" height="800">{rows}</XCUIElementTypeApplication></AppiumAUT>"#
			),
			&SnapshotOptions::default(),
		)
		.unwrap()
	}

	fn found(labels: &[&str], text: &str) -> Vec<String> {
		closest(&screen(labels).shown, &Locator::Text(text.to_owned()))
			.into_iter()
			.filter_map(|entry| entry.label)
			.collect()
	}

	#[test]
	fn a_name_is_found_the_way_people_type_it() {
		let alert = ["Don’t Allow", "Allow Once", "Larger Text, Off"];
		assert_eq!(found(&alert, "Don't allow"), ["Don’t Allow"]);
		assert_eq!(found(&alert, "Larger Text"), ["Larger Text, Off"]);
		// Another control's name only begins the same way.
		assert!(found(&alert, "Allow").is_empty());
		assert!(found(&alert, "Larger").is_empty());
	}

	/// A calculator's key is called "3" and has the id `Three`.
	#[test]
	fn an_id_that_a_snapshot_shows_is_a_name_too() {
		let screen = snapshot::render_snapshot(
			r#"<XCUIElementTypeApplication type="XCUIElementTypeApplication" name="Demo" label="Demo" enabled="true" x="0" y="0" width="400" height="800"><XCUIElementTypeButton type="XCUIElementTypeButton" name="Three" label="3" enabled="true" x="0" y="0" width="80" height="50"/><XCUIElementTypeButton type="XCUIElementTypeButton" name="other" label="Four" enabled="true" x="0" y="60" width="80" height="50"/><XCUIElementTypeButton type="XCUIElementTypeButton" name="Four" label="4" enabled="true" x="0" y="120" width="80" height="50"/></XCUIElementTypeApplication>"#,
			&SnapshotOptions::default(),
		)
		.unwrap();
		let found = |text: &str| {
			closest(&screen.shown, &Locator::Text(text.to_owned()))
				.into_iter()
				.filter_map(|entry| entry.label)
				.collect::<Vec<_>>()
		};

		assert_eq!(found("Three"), ["3"]);
		// What is called that comes first.
		assert_eq!(found("Four"), ["Four"]);
		assert!(found("three").is_empty());
	}

	/// No driver tells where a word in a text is.
	#[test]
	fn a_word_in_a_text_names_the_input_and_the_way_to_select_it() {
		let screen = snapshot::render_snapshot(
			r#"<XCUIElementTypeApplication type="XCUIElementTypeApplication" name="Demo" label="Demo" enabled="true" x="0" y="0" width="400" height="800"><XCUIElementTypeTextView type="XCUIElementTypeTextView" label="Note" value="Call the venue" enabled="true" x="0" y="0" width="400" height="50"/></XCUIElementTypeApplication>"#,
			&SnapshotOptions::default(),
		)
		.unwrap();
		let said = |text: &str| missing(&Locator::Text(text.to_owned()), &screen).to_string();

		let venue = said("venue");
		assert!(
			venue.contains(r#"a part of the text in textfield "Note". On a Mac, `cmd+f`"#),
			"{venue}"
		);
		assert!(!said("food").contains("a part of"));
	}

	#[test]
	fn what_lies_beside_the_screen_names_the_way_to_it() {
		let button = |label: &str, x: i64, y: i64| {
			format!(
				r#"<XCUIElementTypeButton type="XCUIElementTypeButton" label="{label}" enabled="true" x="{x}" y="{y}" width="300" height="50"/>"#
			)
		};
		let home = snapshot::render_snapshot(
			&format!(
				r#"<AppiumAUT><XCUIElementTypeApplication type="XCUIElementTypeApplication" x="0" y="0" width="400" height="800">{}{}{}{}</XCUIElementTypeApplication></AppiumAUT>"#,
				button("Search in settings", 0, 100),
				button("Settings", -400, 200),
				button("Fitness", 400, 200),
				button("Save", 0, 1200),
			),
			&SnapshotOptions::default(),
		)
		.unwrap();
		let way = |text: &str| way_to(&home, &Locator::Text(text.to_owned()));
		assert_eq!(way("Settings"), Some(Direction::Left));
		assert_eq!(way("fitness"), Some(Direction::Right));
		assert_eq!(way("Save"), Some(Direction::Down));
		assert_eq!(way("Search in settings"), None);
	}

	#[test]
	fn a_control_wins_over_the_words_beside_it() {
		let volume = |role: &str| RefEntry {
			role: Some(role.to_owned()),
			..screen(&["Media volume"]).shown.remove(0)
		};
		let picked = |wants: Wants, roles: &[&str]| -> Vec<String> {
			wants
				.pick(roles.iter().map(|role| volume(role)).collect())
				.into_iter()
				.filter_map(|entry| entry.role)
				.collect()
		};

		assert_eq!(picked(Wants::Touch, &["text", "slider"]), ["slider"]);
		assert_eq!(
			picked(Wants::Touch, &["button", "slider"]),
			["button", "slider"]
		);
		assert_eq!(picked(Wants::Value, &["button", "slider"]), ["slider"]);
		assert_eq!(picked(Wants::Value, &["text"]), ["text"]);
	}

	#[test]
	fn a_heading_wins_over_the_box_that_is_named_after_it() {
		let words = |role: &str, y1: i64, y2: i64| {
			let entry = screen(&["Done"]).shown.remove(0);
			RefEntry {
				role: Some(role.to_owned()),
				actionable: false,
				bounds: Bounds {
					y1,
					y2,
					..entry.bounds
				},
				..entry
			}
		};
		let done = Locator::Text("Done".to_owned());
		let places = |entries: &[RefEntry]| -> Vec<(i64, i64)> {
			matching(entries, &done)
				.iter()
				.map(|entry| (entry.bounds.y1, entry.bounds.y2))
				.collect()
		};
		let page = words("webview", 0, 900);
		let column = words("view", 100, 400);
		let heading = words("heading", 110, 150);

		assert_eq!(
			places(&[page, column.clone(), heading.clone(), heading.clone()]),
			[(110, 150)]
		);
		// Another one beside it is still a question.
		assert_eq!(
			places(&[column, heading, words("text", 500, 540)]),
			[(110, 150), (500, 540)]
		);
	}

	#[test]
	fn the_exact_name_wins_and_two_of_them_are_listed() {
		assert_eq!(found(&["save", "Save", "Save, draft"], "Save"), ["Save"]);
		let twice = screen(&["Invite", "Invite"]);
		let invite = Locator::Text("Invite".to_owned());
		let message = ambiguous(&invite, &closest(&twice.shown, &invite)).to_string();
		assert!(
			message.starts_with(r#""Invite" (button at 200,125, button at 200,185) matched 2"#),
			"{message}"
		);
	}
}
