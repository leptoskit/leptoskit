//! State that survives a rebuild of the screen.
//!
//! leptoskit builds a screen again whenever a signal it read changes: the
//! native runtime calls the view function again, and the browser re-runs the
//! closure that renders it. A `RwSignal::new(..)` inside the screen runs again
//! with it, so a chosen filter or a typed field would reset the moment the
//! screen redraws. [`remember`] hands back the same signal on every build
//! instead:
//!
//! ```
//! use leptoskit_native::Element;
//! use leptoskit_native::reactive::Get;
//! use leptoskit_native::reactive::RwSignal;
//! use leptoskit_native::reactive::Set;
//! use leptoskit_native::remember::ScreenState;
//! use leptoskit_native::remember::remember;
//!
//! fn filter() -> RwSignal<&'static str> {
//! 	// The first build runs the closure; every later build gets this signal
//! 	// back, holding whatever the screen wrote to it.
//! 	remember(|| "all")
//! }
//!
//! # leptoskit_native::reactive::Owner::new().with(|| {
//! // The renderer does this part: one state per mounted screen, one build per
//! // redraw.
//! let state = ScreenState::new();
//! state.provide();
//! state.build(filter).set("open");
//! assert_eq!(state.build(filter).get(), "open");
//! # });
//! ```
//!
//! A call is told apart by where it is in the source and by how many times
//! that line already ran in this build, so a component used twice keeps two
//! values, in the order it was used. Inside [`For`](crate::reactive::For) it
//! is told apart by the row's key as well, so a value follows its row rather
//! than its position. Rows built some other way, with a loop, name their own
//! value with [`remember_keyed`] and the row's key.
//!
//! Pages that take turns in the same place are told apart by [`within`], or a
//! helper that two of them call would hand one page's value to the next. The
//! routes that `leptoskit_router` generates do that.
//!
//! A value lives as long as the screen keeps asking for it. Once a whole build
//! finishes without reaching it — the route changed, or a branch that held it
//! stopped rendering — the value is released and its signal disposed. State
//! that outlives a screen belongs in a signal created before the app mounts,
//! as before.
//!
//! Whatever the closure makes lives and ends with the value: a
//! [`Memo`](crate::reactive::Memo), a signal or an effect created there stays
//! usable for as long as the value is remembered, and is disposed with it.
//!
//! An app that hydrates can only make such state inside its first build. It
//! makes it under a root [`Owner`] of its own ([`Owner::new_root`]), and a
//! signal remembered there is never disposed by a later build: the app may
//! still hold it, as it holds a [`FocusRequest`](crate::FocusRequest) kept
//! with the rest of its state.
//!
//! A part of the screen that updates on its own, such as
//! [`Show`](crate::reactive::Show) or [`For`](crate::reactive::For), keeps
//! what was remembered inside it in the same way: it holds a value from one of
//! its updates to the next, and releases one that an update did not reach. The
//! rest of the screen has no part in that, so a value survives both the
//! part's own updates and a rebuild of the screen around it.
//!
//! The renderers supply the [`ScreenState`]: the native runtime's
//! `guest::mount` and the web's `web::screen` wrap every build in one. Outside
//! them, as in a test that renders once, there is nothing to remember into,
//! and [`remember`] returns a new signal each time.

use std::any::Any;
use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::panic::Location;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::hash::FastHash;
use crate::reactive::hash_key;

/// The remembered values of one mounted screen, and the builds that keep them.
///
/// Cloning is cheap; clones share the values.
#[derive(Clone)]
pub struct ScreenState {
	scope: Arc<Scope>,
}

impl std::fmt::Debug for ScreenState {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("ScreenState")
			.field("values", &self.len())
			.finish_non_exhaustive()
	}
}

/// What the screen, or one part of it that updates on its own, remembers.
struct Scope {
	screen: Arc<Screen>,
	/// Whether this is a part of the screen that updates on its own.
	part: bool,
	inner: Mutex<Inner>,
}

/// What every scope of a screen shares.
struct Screen {
	/// Owns every remembered signal and what its `init` made, so a build's own
	/// owner being cleaned up never disposes one.
	owner: Owner,
	/// The values named by a key, which belong to the whole screen: each scope
	/// that asks for one holds the same.
	keyed: Mutex<HashMap<Slot, Weak<Remembered>, FastHash>>,
}

#[derive(Default)]
struct Inner {
	values: HashMap<Slot, Value, FastHash>,
	/// How many builds have started.
	build: u64,
	/// How many builds are running, counting nested ones.
	depth: u32,
	/// How many times each call site has run in the current build.
	seen: HashMap<Site, u32, FastHash>,
}

/// A line of the source that asks for a value, in a row of a list or not.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Site {
	at: &'static Location<'static>,
	ty: TypeId,
	/// The key of the row that asks, or 0 outside a list.
	row: u64,
}

/// Where a value was asked for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Slot {
	site: Site,
	key: SlotKey,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SlotKey {
	/// The call site's nth call in a build.
	Nth(u32),
	/// A key the screen chose.
	Keyed(u64),
}

struct Value {
	kept: Kept,
	/// The last build that asked for it.
	build: u64,
}

enum Kept {
	Signal(Arc<Remembered>),
	/// What a part of the screen that updates on its own remembers.
	Region(ScreenState),
}

/// A remembered signal, disposed once no scope holds it.
struct Remembered {
	signal: Box<dyn Any + Send + Sync>,
	/// Owns the signal and everything `init` made with it. `None` for a signal
	/// the app may hold itself, which lives as long as the screen does.
	owner: Option<Owner>,
}

impl Drop for Remembered {
	fn drop(&mut self) {
		if let Some(owner) = self.owner.take() {
			owner.dispose();
		}
	}
}

impl ScreenState {
	/// An empty state whose signals belong to an owner below the current one.
	#[must_use]
	pub fn new() -> Self {
		let screen = Screen {
			owner: Owner::new(),
			keyed: Mutex::default(),
		};

		Self {
			scope: Arc::new(Scope {
				screen: Arc::new(screen),
				part: false,
				inner: Mutex::default(),
			}),
		}
	}

	/// An empty state for a part of this screen that updates on its own.
	fn part(&self) -> Self {
		Self {
			scope: Arc::new(Scope {
				screen: Arc::clone(&self.scope.screen),
				part: true,
				inner: Mutex::default(),
			}),
		}
	}

	/// Whether the caller runs under a root owner the app made for itself,
	/// where this screen's state is not in context.
	///
	/// The app keeps such a root from one build to the next, along with what
	/// it made under it in the first. Those calls look the same as the ones
	/// that build the screen under that root, so neither may be disposed. What
	/// a part of the screen makes never outlives the part.
	fn in_the_apps_own_root(&self) -> bool {
		!self.scope.part
			&& Owner::current().is_some()
			&& !use_context::<Self>()
				.is_some_and(|state| Arc::ptr_eq(&state.scope.screen, &self.scope.screen))
	}

	/// Makes this state the one [`remember`] uses below the current owner.
	pub fn provide(&self) {
		provide_context(self.clone());
	}

	/// Runs one build of the screen, and afterwards releases every value that
	/// neither this build nor anything since the last one asked for.
	///
	/// A build inside a build is part of the outer one.
	pub fn build<T>(&self, build: impl FnOnce() -> T) -> T {
		self.begin();
		let _frame = Frame::scope(self.clone());
		build()
	}

	/// How many values are remembered.
	#[must_use]
	pub fn len(&self) -> usize {
		self.lock()
			.values
			.values()
			.map(|value| match &value.kept {
				Kept::Signal(_) => 1,
				Kept::Region(region) => region.len(),
			})
			.sum()
	}

	/// Whether nothing is remembered.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}

	fn lock(&self) -> MutexGuard<'_, Inner> {
		self.scope
			.inner
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
	}

	fn begin(&self) {
		let mut inner = self.lock();

		if inner.depth == 0 {
			inner.build += 1;
			inner.seen.clear();
		}

		inner.depth += 1;
	}

	/// Ends a build, releasing what it left behind.
	fn end(&self) {
		let released = {
			let mut inner = self.lock();
			inner.depth -= 1;

			if inner.depth > 0 {
				return;
			}

			let build = inner.build;

			if inner.values.values().all(|value| value.build == build) {
				return;
			}

			inner
				.values
				.extract_if(|_, value| value.build != build)
				.collect()
		};
		self.release(released);
	}

	/// Disposes the values this scope no longer keeps. Not under the lock:
	/// disposing runs cleanups, which may reach this state again.
	fn release(&self, released: Vec<(Slot, Value)>) {
		let keyed = released
			.iter()
			.any(|(slot, _)| matches!(slot.key, SlotKey::Keyed(_)));

		for (_, value) in released {
			match value.kept {
				Kept::Signal(signal) => drop(signal),
				Kept::Region(region) => {
					let held = region.lock().values.drain().collect();
					region.release(held);
				}
			}
		}

		if keyed {
			self.keyed().retain(|_, signal| signal.strong_count() > 0);
		}
	}

	fn keyed(&self) -> MutexGuard<'_, HashMap<Slot, Weak<Remembered>, FastHash>> {
		self.scope
			.screen
			.keyed
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
	}

	/// The slot of the next call from `site` in this build.
	fn next(&self, site: Site) -> Slot {
		let mut inner = self.lock();
		let seen = inner.seen.entry(site).or_insert(0);
		let nth = *seen;
		*seen += 1;

		Slot {
			site,
			key: SlotKey::Nth(nth),
		}
	}

	/// The value this scope holds in `slot`, marked as asked for in this build.
	fn held<T>(&self, slot: Slot, read: impl FnOnce(&Kept) -> Option<T>) -> Option<T> {
		let mut inner = self.lock();
		let build = inner.build;
		let value = inner.values.get_mut(&slot)?;
		value.build = build;

		read(&value.kept)
	}

	fn hold(&self, slot: Slot, kept: Kept) {
		let mut inner = self.lock();
		let build = inner.build;
		inner.values.insert(slot, Value { kept, build });
	}

	fn signal<T>(&self, slot: Slot, init: impl FnOnce() -> T) -> RwSignal<T>
	where
		T: Send + Sync + 'static,
	{
		let held = self.held(slot, |kept| match kept {
			Kept::Signal(signal) => signal.signal.downcast_ref::<RwSignal<T>>().copied(),
			Kept::Region(_) => None,
		});

		if let Some(signal) = held {
			return signal;
		}

		let named = matches!(slot.key, SlotKey::Keyed(_));

		// Another part of the screen may hold this key's value already.
		if named
			&& let Some(shared) = self.keyed().get(&slot).and_then(Weak::upgrade)
			&& let Some(signal) = shared.signal.downcast_ref::<RwSignal<T>>().copied()
		{
			self.hold(slot, Kept::Signal(shared));
			return signal;
		}

		let screen = &self.scope.screen.owner;
		// Not under a lock: `init` may remember values of its own.
		let (signal, owner) = if self.in_the_apps_own_root() {
			let initial = init();
			(screen.with(|| RwSignal::new(initial)), None)
		} else {
			let owner = screen.child();

			// The owner of this build ends before the value does, but what it
			// provides is what `init` expects to find.
			if let Some(build) = Owner::current() {
				owner.inherit_contexts(&build);
			}

			(owner.with(|| RwSignal::new(init())), Some(owner))
		};
		let remembered = Arc::new(Remembered {
			signal: Box::new(signal),
			owner,
		});

		if named {
			self.keyed().insert(slot, Arc::downgrade(&remembered));
		}

		self.hold(slot, Kept::Signal(remembered));
		signal
	}
}

impl Default for ScreenState {
	fn default() -> Self {
		Self::new()
	}
}

crate::local::local! {
	/// What is being built: the screen, then each part of it that updates on
	/// its own, innermost last.
	static BUILDING: RefCell<Vec<Building>> = RefCell::new(Vec::new());
}

struct Building {
	/// What remembers for it.
	state: ScreenState,
	/// Set for a part of the screen that has remembered nothing yet: its
	/// place in `state`, which is then the scope around it. Most parts never
	/// remember anything, and get no scope of their own.
	place: Option<Slot>,
	/// The key of the list row being built, or 0 outside one.
	row: u64,
}

/// Keeps what is being built on the stack until it returns or unwinds.
struct Frame;

impl Frame {
	/// A scope that has begun a build, which ends with the frame.
	fn scope(state: ScreenState) -> Self {
		Self::enter(state, None)
	}

	fn enter(state: ScreenState, place: Option<Slot>) -> Self {
		BUILDING.with_borrow_mut(|building| {
			building.push(Building {
				state,
				place,
				row: 0,
			});
		});
		Self
	}
}

impl Drop for Frame {
	fn drop(&mut self) {
		let built = BUILDING.with_borrow_mut(Vec::pop);

		if let Some(Building {
			state, place: None, ..
		}) = built
		{
			state.end();
		}
	}
}

/// The scope that remembers for the caller, and the key of the row it is in.
fn current() -> Option<(ScreenState, u64)> {
	let Some((state, place, row)) = BUILDING.with_borrow(|building| {
		building
			.last()
			.map(|building| (building.state.clone(), building.place, building.row))
	}) else {
		return use_context::<ScreenState>().map(|state| (state, 0));
	};
	let Some(place) = place else {
		return Some((state, row));
	};

	// The part remembers something for the first time.
	let own = state.part();
	own.begin();
	state.hold(place, Kept::Region(own.clone()));
	BUILDING.with_borrow_mut(|building| {
		if let Some(building) = building.last_mut() {
			building.state = own.clone();
			building.place = None;
		}
	});

	Some((own, row))
}

/// The place of one [`For`](crate::reactive::For),
/// [`Show`](crate::reactive::Show) or other part of a screen that updates on
/// its own, which keeps what is remembered inside it.
pub(crate) struct RegionPlace(Option<(ScreenState, Slot)>);

impl RegionPlace {
	/// The caller's place in the screen being built. Without a screen, the
	/// part remembers nothing.
	#[track_caller]
	pub(crate) fn here() -> Self {
		let at = Location::caller();

		Self(current().map(|(state, row)| {
			let slot = state.next(Site {
				at,
				ty: TypeId::of::<Self>(),
				row,
			});
			// The build asks for what the part remembers, whether the part
			// updates within this build or after it.
			state.held(slot, |_| Some(()));

			(state, slot)
		}))
	}

	/// Builds what the part shows now, with what it remembered.
	pub(crate) fn build<T>(&self, build: impl FnOnce() -> T) -> T {
		let Some((around, slot)) = &self.0 else {
			return build();
		};
		let held = around.held(*slot, |kept| match kept {
			Kept::Region(state) => Some(state.clone()),
			Kept::Signal(_) => None,
		});
		let _frame = if let Some(state) = held {
			state.begin();
			Frame::scope(state)
		} else {
			Frame::enter(around.clone(), Some(*slot))
		};

		build()
	}
}

/// Builds the row of a list that `key` names, so a value it remembers follows
/// the row.
pub(crate) fn in_row<T>(key: u64, build: impl FnOnce() -> T) -> T {
	struct Row(u64);

	impl Drop for Row {
		fn drop(&mut self) {
			replace(self.0);
		}
	}

	fn replace(row: u64) -> u64 {
		BUILDING.with_borrow_mut(|building| {
			building
				.last_mut()
				.map_or(0, |building| std::mem::replace(&mut building.row, row))
		})
	}

	let _row = Row(replace(key));
	build()
}

/// Builds one of the pages that take turns in the same place, so what it
/// remembers is its own.
///
/// `page` tells them apart. A component used on two pages runs the same line
/// on both, which would otherwise carry the first page's value over to the
/// second. Generated routes do this for every page, and what a layout
/// remembers around the page stays. A value named with [`remember_keyed`]
/// belongs to the whole screen, and is shared as before.
///
/// ```
/// use leptoskit_native::reactive::Get;
/// use leptoskit_native::reactive::RwSignal;
/// use leptoskit_native::reactive::Set;
/// use leptoskit_native::remember::ScreenState;
/// use leptoskit_native::remember::remember;
/// use leptoskit_native::remember::within;
///
/// fn search_box() -> RwSignal<String> {
/// 	remember(String::new)
/// }
///
/// # leptoskit_native::reactive::Owner::new().with(|| {
/// let state = ScreenState::new();
/// state.provide();
/// state
/// 	.build(|| within("notes", search_box))
/// 	.set("milk".to_owned());
/// assert_eq!(state.build(|| within("people", search_box)).get(), "");
/// # });
/// ```
pub fn within<K, T>(page: &K, build: impl FnOnce() -> T) -> T
where
	K: Hash + ?Sized,
{
	let row = BUILDING.with_borrow(|building| building.last().map_or(0, |building| building.row));

	in_row(hash_key(&(row, hash_key(page))), build)
}

/// The signal this call site holds on the current screen, created from `init`
/// on the first build that reaches it.
///
/// Calls are told apart by their place in the source and by order: the
/// second time a line runs in one build it gets a value of its own. In a row
/// of [`For`](crate::reactive::For) the row's key tells them apart too. Use
/// [`remember_keyed`] for other rows that can reorder. Without a
/// [`ScreenState`] in context, this is `RwSignal::new(init())`.
///
/// Signals, memos and effects that `init` creates belong to the value, and are
/// disposed when the screen stops asking for it.
#[track_caller]
pub fn remember<T>(init: impl FnOnce() -> T) -> RwSignal<T>
where
	T: Send + Sync + 'static,
{
	let at = Location::caller();

	match current() {
		Some((state, row)) => {
			let slot = state.next(Site {
				at,
				ty: TypeId::of::<T>(),
				row,
			});
			state.signal(slot, init)
		}
		None => RwSignal::new(init()),
	}
}

/// The signal this call site holds for `key` on the current screen, created
/// from `init` on the first build that reaches it.
///
/// The key, not the order of calls, names the value, so a row's state follows
/// the row when rows move. Two calls with the same key at the same place share
/// one value, wherever in the screen they run. Without a [`ScreenState`] in
/// context, this is `RwSignal::new(init())`. What `init` creates belongs to the
/// value, as it does with [`remember`].
#[track_caller]
pub fn remember_keyed<K, T>(key: &K, init: impl FnOnce() -> T) -> RwSignal<T>
where
	K: Hash + ?Sized,
	T: Send + Sync + 'static,
{
	let at = Location::caller();

	match current() {
		Some((state, _)) => {
			let slot = Slot {
				site: Site {
					at,
					ty: TypeId::of::<T>(),
					row: 0,
				},
				key: SlotKey::Keyed(hash_key(key)),
			};
			state.signal(slot, init)
		}
		None => RwSignal::new(init()),
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_reactive::Effect;
	use leptoskit_reactive::Memo;

	use super::*;
	use crate::reactive::Get;
	use crate::reactive::GetUntracked;
	use crate::reactive::Set;

	/// Notes the signals its parts were given, by the name of the part.
	type Given = Arc<Mutex<HashMap<&'static str, RwSignal<i32>>>>;

	fn screen() -> (Owner, ScreenState) {
		let owner = Owner::new();
		let state = owner.with(|| {
			let state = ScreenState::new();
			state.provide();
			state
		});
		(owner, state)
	}

	#[test]
	fn a_signal_created_in_the_screen_resets_on_every_build() {
		// What the screen did before `remember`: the bug this module fixes.
		let (owner, state) = screen();
		let build = || state.build(|| RwSignal::new(0));
		owner.with(|| {
			build().set(3);
			assert_eq!(build().get(), 0);
		});
	}

	#[test]
	fn a_remembered_signal_survives_a_rebuild() {
		let (owner, state) = screen();
		let build = || state.build(|| remember(|| 0));
		owner.with(|| {
			build().set(3);
			assert_eq!(build().get(), 3);
			assert_eq!(state.len(), 1);
		});
	}

	#[test]
	fn each_call_of_one_line_keeps_its_own_value_in_order() {
		let (owner, state) = screen();
		let counter = || remember(|| 0);
		let build = || state.build(|| (counter(), counter()));
		owner.with(|| {
			let (first, second) = build();
			first.set(1);
			second.set(2);
			let (first, second) = build();
			assert_eq!((first.get(), second.get()), (1, 2));
			assert_eq!(state.len(), 2);
		});
	}

	#[test]
	fn the_same_line_holds_one_value_per_type() {
		fn field<T: Default + Send + Sync + 'static>() -> RwSignal<T> {
			remember(T::default)
		}

		let (owner, state) = screen();
		owner.with(|| {
			let (number, text) = state.build(|| (field::<u8>(), field::<String>()));
			number.set(4);
			text.set("four".to_owned());
			let (number, text) = state.build(|| (field::<u8>(), field::<String>()));
			assert_eq!((number.get(), text.get()), (4, "four".to_owned()));
		});
	}

	#[test]
	fn a_component_on_two_pages_keeps_a_value_for_each() {
		let (owner, state) = screen();
		let counter = || remember(|| 0);
		// The layout around the page asks for a value of its own.
		let build = |page: &str| state.build(|| (remember(|| 0), within(page, counter)));
		owner.with(|| {
			let (layout, notes) = build("notes");
			layout.set(1);
			notes.set(2);
			let (layout, notes) = build("notes");
			assert_eq!((layout.get(), notes.get()), (1, 2));

			let (layout, people) = build("people");
			assert_eq!((layout.get(), people.get()), (1, 0));
			assert_eq!(state.len(), 2, "the last page's value is released");

			let (_, notes) = build("notes");
			assert_eq!(notes.get(), 0, "coming back starts over");
		});
	}

	#[test]
	fn a_keyed_value_follows_its_row() {
		let (owner, state) = screen();
		let rows = |order: &[&str]| {
			state.build(|| {
				order
					.iter()
					.map(|row| remember_keyed(row, || (*row).to_owned()))
					.collect::<Vec<_>>()
			})
		};
		owner.with(|| {
			let first = rows(&["a", "b"]);
			first[0].set("edited a".to_owned());
			let moved = rows(&["b", "a"]);
			assert_eq!(moved[1].get(), "edited a");
			assert_eq!(moved[0].get(), "b");
		});
	}

	#[test]
	fn a_value_the_screen_stops_asking_for_is_released() {
		let (owner, state) = screen();
		let draft = || remember(|| "draft".to_owned());
		owner.with(|| {
			let typed = state.build(draft);
			typed.set("typed".to_owned());
			// Another route: nothing asks for the draft.
			state.build(|| ());
			assert!(state.is_empty());
			assert!(
				typed.try_get_untracked().is_none(),
				"its signal is disposed"
			);
			// Coming back starts over.
			assert_eq!(state.build(draft).get(), "draft");
		});
	}

	#[test]
	fn values_asked_for_between_builds_last_until_the_next_build() {
		let (owner, state) = screen();
		let row = || remember_keyed(&7, || 1);
		owner.with(|| {
			state.build(|| ());
			// A list region re-running after a write, outside any build.
			row().set(2);
			assert_eq!(row().get(), 2);
			state.build(|| assert_eq!(row().get(), 2));
			state.build(|| ());
			assert!(state.is_empty());
		});
	}

	#[test]
	fn a_nested_build_belongs_to_the_outer_one() {
		let (owner, state) = screen();
		let build = || {
			state.build(|| {
				let outer = remember(|| 1);
				let inner = state.build(|| remember(|| 2));
				(outer, inner)
			})
		};
		owner.with(|| {
			let (outer, inner) = build();
			outer.set(10);
			inner.set(20);
			let (outer, inner) = build();
			assert_eq!((outer.get(), inner.get()), (10, 20));
			assert_eq!(state.len(), 2);
		});
	}

	/// What a renderer does with `Show` and `For`: the screen's build makes the
	/// part, and the part is built later, as often as its signals change.
	fn part(given: &Given, name: &'static str) -> impl Fn() + use<> {
		let place = RegionPlace::here();
		let given = Arc::clone(given);

		move || {
			place.build(|| {
				given.lock().unwrap().insert(name, remember(|| 0));
			});
		}
	}

	#[test]
	fn a_part_that_updates_on_its_own_keeps_its_values() {
		let (owner, state) = screen();
		let given = Given::default();
		let value = |name| given.lock().unwrap()[name];
		owner.with(|| {
			let screen = || state.build(|| (part(&given, "first"), part(&given, "second")));
			let (first, second) = screen();
			first();
			second();
			value("first").set(1);
			value("second").set(2);

			// One part updates on its own, twice.
			first();
			first();
			assert_eq!((value("first").get(), value("second").get()), (1, 2));
			assert_eq!(state.len(), 2);

			// The screen around them is built again, and its parts after it.
			let (first, second) = screen();
			assert_eq!(state.len(), 2, "the parts are still to come");
			second();
			first();
			assert_eq!((value("first").get(), value("second").get()), (1, 2));

			// A screen without them releases what they held.
			state.build(|| ());
			assert!(state.is_empty());
			assert!(value("first").try_get_untracked().is_none());
		});
	}

	#[test]
	fn a_part_releases_what_its_update_does_not_reach() {
		let (owner, state) = screen();
		owner.with(|| {
			let place = state.build(RegionPlace::here);
			let shown = |open: bool| place.build(|| open.then(|| remember(|| 0)));
			let value = shown(true).unwrap();
			value.set(3);
			assert_eq!(shown(true).unwrap().get(), 3);
			assert!(shown(false).is_none());
			assert!(value.try_get_untracked().is_none(), "it is disposed");
			assert_eq!(shown(true).unwrap().get(), 0, "and starts over");
		});
	}

	#[test]
	fn a_part_inside_a_part_keeps_its_values_too() {
		let (owner, state) = screen();
		let given = Given::default();
		let value = || given.lock().unwrap()["inner"];
		owner.with(|| {
			let screen = || state.build(RegionPlace::here);
			let outer = screen();
			outer.build(|| part(&given, "inner"))();
			value().set(5);
			// The outer part updates and makes the inner one again.
			let inner = outer.build(|| part(&given, "inner"));
			inner();
			inner();
			assert_eq!(value().get(), 5);

			let outer = screen();
			outer.build(|| part(&given, "inner"))();
			assert_eq!(value().get(), 5);

			// The outer part stays and the inner one goes.
			let held = value();
			outer.build(|| ());
			assert!(held.try_get_untracked().is_none());
			assert!(state.is_empty());
		});
	}

	#[test]
	fn a_row_of_a_list_keeps_its_value_when_it_moves() {
		let (owner, state) = screen();
		owner.with(|| {
			let list = state.build(RegionPlace::here);
			let rows = |keys: &[u64]| {
				list.build(|| {
					keys.iter()
						.map(|key| in_row(*key, || (remember(|| 0), remember(|| *key))))
						.collect::<Vec<_>>()
				})
			};
			let first = rows(&[1, 2]);
			first[0].0.set(10);
			first[1].0.set(20);
			let moved = rows(&[3, 2, 1]);
			let counts: Vec<_> = moved.iter().map(|row| (row.1.get(), row.0.get())).collect();
			assert_eq!(counts, [(3, 0), (2, 20), (1, 10)]);
			assert_eq!(state.len(), 6);

			rows(&[1]);
			assert_eq!(state.len(), 2, "a row that left takes its values along");
			// What follows the row in the same part is not in it.
			let after = list.build(|| {
				in_row(1, || ());
				remember(|| 7)
			});
			assert_eq!(after.get(), 7);
		});
	}

	#[test]
	fn a_keyed_value_is_one_across_the_parts_of_a_screen() {
		let (owner, state) = screen();
		let draft = |id: &u32| remember_keyed(id, || 0);
		owner.with(|| {
			let screen =
				|detail: bool| state.build(|| (RegionPlace::here(), detail.then(|| draft(&7))));
			let (list, detail) = screen(true);
			let row = list.build(|| draft(&7));
			row.set(1);
			assert_eq!(detail.unwrap().get(), 1);
			assert_ne!(list.build(|| draft(&8)).get(), 1);

			// The list let go of it, and the screen still shows it.
			assert_eq!(detail.unwrap().get(), 1);
			list.build(|| draft(&7));
			let (list, _) = screen(false);
			assert_eq!(row.get(), 1, "now only the list does");
			list.build(|| ());
			assert!(row.try_get_untracked().is_none());
			assert_eq!(list.build(|| draft(&7)).get(), 0);
		});
	}

	#[test]
	fn a_part_that_panics_leaves_the_screen_whole() {
		let (owner, state) = screen();
		owner.with(|| {
			let place = state.build(RegionPlace::here);
			let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
				place.build(|| {
					in_row(1, || {
						let _ = remember(|| 1);
						panic!("the row failed");
					})
				})
			}));
			assert!(panicked.is_err());
			let value = state.build(|| remember(|| 2));
			assert_eq!(value.get(), 2);
			assert_eq!(state.len(), 1);
		});
	}

	#[test]
	fn a_part_without_a_screen_remembers_nothing() {
		Owner::new().with(|| {
			let place = RegionPlace::here();
			let value = || place.build(|| in_row(1, || remember(|| 0)));
			value().set(5);
			assert_eq!(value().get(), 0);
		});
	}

	#[test]
	fn init_may_remember_values_of_its_own() {
		let (owner, state) = screen();
		owner.with(|| {
			let outer = state.build(|| remember(|| remember(|| 5).get() + 1));
			assert_eq!(outer.get(), 6);
			assert_eq!(state.len(), 2);
		});
	}

	#[test]
	fn the_build_owner_being_cleaned_up_keeps_remembered_values() {
		let (owner, state) = screen();
		// Each build runs under an owner of its own, as a web render does.
		let build = || Owner::new().with(|| state.build(|| remember(|| 1)));
		owner.with(|| {
			build().set(2);
			assert_eq!(build().get(), 2);
		});
	}

	/// What an `init` made besides its value.
	#[derive(Clone, Copy)]
	struct Made {
		source: RwSignal<i32>,
		double: Memo<i32>,
	}

	/// Remembers a signal, a memo of it, and an effect that adds what it reads
	/// to `ran`.
	fn remember_made(ran: &Arc<Mutex<Vec<i32>>>) -> RwSignal<Made> {
		let ran = Arc::clone(ran);

		remember(move || {
			let source = RwSignal::new(1);
			let double = Memo::new(move |_| source.get() * 2);
			Effect::new(move |_| ran.lock().unwrap().push(source.get()));

			Made { source, double }
		})
	}

	#[test]
	fn what_init_makes_outlives_the_build_that_made_it() {
		let (owner, state) = screen();
		let ran = Arc::new(Mutex::new(Vec::new()));
		owner.with(|| {
			// A web render disposes what the build before it made.
			let render = Owner::new();
			let build = || {
				render.cleanup();
				render.with(|| state.build(|| remember_made(&ran)))
			};
			build();
			let made = build().get();
			assert_eq!(made.double.try_get(), Some(2));

			made.source.set(4);
			assert_eq!(made.double.try_get(), Some(8));
			assert_eq!(*ran.lock().unwrap(), [1, 4]);
		});
	}

	#[test]
	fn what_init_makes_is_disposed_with_the_value() {
		let (owner, state) = screen();
		let ran = Arc::new(Mutex::new(Vec::new()));
		// Outlives the screen, as an app's own state does.
		let app = owner.with(|| RwSignal::new(1));
		owner.with(|| {
			// One owner for every build, as in a native app.
			let made = state.build(|| {
				let made = remember_made(&ran);
				let ran = Arc::clone(&ran);
				remember(move || {
					Effect::new(move |_| ran.lock().unwrap().push(app.get() * 100));
				});
				made.get()
			});
			state.build(|| ());
			assert!(made.source.try_get().is_none(), "the signal is disposed");
			assert!(made.double.try_get().is_none(), "the memo is disposed");

			app.set(2);
			assert_eq!(*ran.lock().unwrap(), [1, 100], "the effect has stopped");
		});
	}

	#[test]
	fn what_init_makes_is_disposed_with_the_screen() {
		let (owner, state) = screen();
		let ran = Arc::new(Mutex::new(Vec::new()));
		let made = owner.with(|| state.build(|| remember_made(&ran)).get());
		owner.cleanup();
		assert!(made.source.try_get().is_none());
		assert!(made.double.try_get().is_none());
	}

	#[test]
	fn a_keyed_init_keeps_what_it_makes_until_the_last_part_lets_go() {
		let (owner, state) = screen();
		let double = |key: &str| {
			remember_keyed(key, || {
				let source = RwSignal::new(3);
				Memo::new(move |_| source.get() * 2)
			})
		};
		owner.with(|| {
			let list = state.build(RegionPlace::here);
			// The part that made it runs under an owner of its own.
			let render = Owner::new();
			let memo = render.with(|| list.build(|| double("a"))).get();
			render.cleanup();
			assert_eq!(memo.try_get(), Some(6));

			list.build(|| ());
			assert!(memo.try_get().is_none());
		});
	}

	#[test]
	fn init_sees_what_the_build_provides() {
		let (owner, state) = screen();
		owner.with(|| {
			let part = || {
				provide_context(7_u8);
				remember(|| (use_context::<&'static str>(), use_context::<u8>()))
			};
			let build = || {
				provide_context("from the build");
				Owner::new().with(part)
			};
			let value = Owner::new().with(|| state.build(build));
			assert_eq!(value.get(), (Some("from the build"), Some(7)));
		});
	}

	/// What an app does that hydrates: its first build makes a root owner of
	/// its own with the app's state under it, and every build runs under it.
	#[test]
	fn what_an_app_makes_in_its_own_root_outlives_the_build() {
		let (owner, state) = screen();
		let root = std::sync::OnceLock::new();
		let build = |open: bool| {
			state.build(|| {
				let (root, made) = root.get_or_init(|| {
					let root = Owner::new_root(None);
					let made = root.with(|| remember(|| 0));
					(root, made)
				});
				(*made, root.with(|| open.then(|| remember(|| 0))))
			})
		};
		owner.with(|| {
			let (made, shown) = build(true);
			made.set(1);
			shown.unwrap().set(2);
			let (made, shown) = build(true);
			assert_eq!((made.get(), shown.unwrap().get()), (1, 2));

			build(false);
			assert!(state.is_empty());
			let (made, shown) = build(true);
			assert_eq!(made.get(), 1, "the app still holds it");
			assert_eq!(shown.unwrap().get(), 0, "the screen starts over");
		});
	}

	#[test]
	fn a_part_in_an_apps_own_root_still_releases_its_values() {
		let (owner, state) = screen();
		let root = Owner::new_root(None);
		owner.with(|| {
			let place = state.build(|| root.with(RegionPlace::here));
			let shown = |open: bool| root.with(|| place.build(|| open.then(|| remember(|| 0))));
			let value = shown(true).unwrap();
			value.set(3);
			assert_eq!(shown(true).unwrap().get(), 3);
			shown(false);
			assert!(value.try_get_untracked().is_none());
		});
	}

	#[test]
	fn a_build_that_panics_still_ends() {
		let (owner, state) = screen();
		owner.with(|| {
			let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
				state.build(|| {
					let _ = remember(|| 1);
					panic!("the screen failed");
				})
			}));
			assert!(panicked.is_err());
			state.build(|| ());
			assert!(state.is_empty(), "the next build is a whole build again");
		});
	}

	#[test]
	fn without_a_screen_state_each_call_is_fresh() {
		let positional = || remember(|| 0);
		let keyed = || remember_keyed("filter", || 0);
		Owner::new().with(|| {
			positional().set(5);
			assert_eq!(positional().get(), 0);
			keyed().set(5);
			assert_eq!(keyed().get(), 0);
		});
	}

	#[test]
	fn the_state_prints_how_much_it_holds() {
		let (owner, state) = screen();
		owner.with(|| {
			state.build(|| remember(|| 0));
			assert_eq!(format!("{state:?}"), "ScreenState { values: 1, .. }");
			assert!(ScreenState::default().is_empty());
		});
	}
}
