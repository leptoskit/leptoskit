//! The interface's state, and the actions its controls run.
//!
//! The screens read the [`Model`] through [`read`], so they render again when
//! it changes. Actions update the model and send commands to the hub through
//! [`crate::hub`].

use leptoskit::reactive::ArcRwSignal;
use leptoskit::reactive::Update;
use leptoskit::reactive::With;
use leptoskit::reactive::WithUntracked;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::Value;

use crate::hub;
use crate::model::Connection;
use crate::model::Desktop;
use crate::model::Drafts;
use crate::model::Live;
use crate::model::Model;
use crate::model::Panel;
use crate::model::Sort;

thread_local! {
	static MODEL: ArcRwSignal<Model> = ArcRwSignal::new(Model::default());
}

/// Reads the model, so the screen renders again when it changes.
pub fn read<T>(read: impl FnOnce(&Model) -> T) -> T {
	MODEL.with(|model| model.with(read))
}

/// Reads the model without subscribing to it.
pub fn peek<T>(read: impl FnOnce(&Model) -> T) -> T {
	MODEL.with(|model| model.with_untracked(read))
}

/// Changes the model.
pub fn update<T>(change: impl FnOnce(&mut Model) -> T) -> T {
	MODEL.with(|model| {
		let mut result = None;
		model.update(|model| result = Some(change(model)));
		result.expect("the update ran")
	})
}

/// Applies `change` to a candidate copy and commits it only when the model
/// actually changed, avoiding redundant reactive notifications and double work.
pub fn update_if_changed(change: impl FnOnce(&mut Model)) {
	let next = peek(|model| {
		let mut candidate = model.clone();
		change(&mut candidate);
		(candidate != *model).then_some(candidate)
	});

	if let Some(next) = next {
		update(|model| *model = next);
	}
}

/// Puts a problem on screen.
pub fn problem(message: impl Into<String>) {
	let message = message.into();
	update(|model| model.notice = Some(message));
}

/// While the hub doesn't answer, an action that would reach the app says
/// it wasn't sent, and does nothing, so nothing claims to have happened.
/// What was typed stays, to send once the hub is back.
///
/// It says so in the hub band, beside Reconnect now, naming the action,
/// rather than beside wherever the action was pressed.
fn unreachable(what: &str) -> bool {
	let lost = peek(|model| model.connection == Connection::Lost && model.desktop.is_none());

	if lost {
		let words = format!("{what} wasn't sent. Try again once the hub is back.");
		update(|model| model.refused = Some(words.clone()));
		announce(words);
	}

	lost
}

/// Reopens the hub's change stream now, rather than at the next retry.
pub fn reconnect_now() {
	say("Reconnecting…");
	hub::retry();
}

/// Sends a command to the shown session.
fn send(command: Command) {
	if let Some(session) = peek(|model| model.current.clone()) {
		hub::send(&session, command);
	}
}

/// Shows a session.
pub fn show(session: &SessionId) {
	let unpick = update(|model| {
		model.show(session);
		std::mem::take(&mut model.unpick)
	});

	for armed in unpick {
		hub::send(&armed, Command::Pick { on: false });
	}

	if peek(|model| model.desktop.is_some()) {
		hub::refresh_now();
	}
}

/// Switches the store into standalone desktop mode targeting `address`.
pub fn init_desktop(address: &str) {
	update(|model| {
		model.desktop = Some(Desktop::new(address));
		model.connection = Connection::Connecting;
	});
}

/// Updates the hub address field on the desktop connect screen.
pub fn edit_hub_address(text: &str) {
	update(|model| {
		if let Some(desktop) = &mut model.desktop {
			text.clone_into(&mut desktop.draft);
		}
	});
}

/// Connects the desktop debugger to the hub address currently in the field.
pub fn connect_hub() {
	let draft = peek(|model| model.desktop.as_ref().map(|desktop| desktop.draft.clone()));
	let Some(draft) = draft else {
		return;
	};

	match hub::native::parse_hub_address(&draft) {
		Ok(address) => {
			update(|model| {
				model.connection = Connection::Connecting;
				model.hub = None;
				model.sessions.clear();
				model.current = None;
				model.wanted = None;
				model.selected = None;
				model.collapsed.clear();
				model.picking = false;
				model.drafts = Drafts::default();
				model.notice = None;
				model.desktop = Some(Desktop::new(address.clone()));
			});
			hub::reconnect(&address);
		}
		Err(reason) => {
			update(|model| {
				if let Some(desktop) = &mut model.desktop {
					desktop.error = Some(reason.to_owned());
				}
			});
		}
	}
}

/// Retries connecting to the current hub address immediately.
pub fn retry_hub() {
	let active = update(|model| {
		let Some(desktop) = &mut model.desktop else {
			return false;
		};
		desktop.error = None;
		model.connection = Connection::Connecting;
		true
	});

	if active {
		hub::retry();
	}
}

/// Opens the connect screen so the user can inspect or change the hub address.
pub fn open_connect() {
	update(|model| {
		if let Some(desktop) = &mut model.desktop {
			desktop.draft.clone_from(&desktop.address);
			desktop.editing = true;
		}
	});
}

/// Closes the connect screen and returns to the inspector when connected.
pub fn close_connect() {
	update(|model| {
		if model.hub.is_some()
			&& let Some(desktop) = &mut model.desktop
		{
			desktop.draft.clone_from(&desktop.address);
			desktop.editing = false;
		}
	});
}

/// Selects a node, and selects and highlights it in the app.
pub fn select(node: NodeRef, key: MatchKey) {
	update(|model| model.select(node.clone(), key.clone()));
	send(Command::Select {
		node,
		key: key.clone(),
	});
	send(Command::Highlight { key });
}

/// Shows or hides a node's children.
pub fn toggle(node: &NodeRef) {
	update(|model| model.toggle(node));
}

/// Filters the tree.
pub fn search(text: &str) {
	update(|model| model.search = text.to_owned());
}

/// Selects the next search match after the selected row, or the one before
/// it, wrapping round. Returns whether there was one to select.
pub fn search_step(forward: bool) -> bool {
	let next = peek(|model| {
		let matches: Vec<_> = model
			.rows()
			.into_iter()
			.filter(|row| row.matched)
			.map(|row| (row.node.id.clone(), row.node.key.clone()))
			.collect();
		let at = model
			.selected
			.as_ref()
			.and_then(|selection| matches.iter().position(|(id, _)| *id == selection.node));
		let count = matches.len();
		(count > 0).then(|| {
			let index = match (at, forward) {
				(Some(at), true) => (at + 1) % count,
				(Some(at), false) => (at + count - 1) % count,
				(None, true) => 0,
				(None, false) => count - 1,
			};

			matches[index].clone()
		})
	});

	match next {
		Some((node, key)) => {
			select(node, key);
			true
		}
		None => false,
	}
}

/// Turns picking off, if it is on. Returns whether it was.
pub fn cancel_pick() -> bool {
	if peek(|model| model.picking) {
		pick();
		true
	} else {
		false
	}
}

/// Folds or unfolds a JSON object or array, by its path.
pub fn toggle_json(path: &str) {
	update(|model| {
		if !model.json_toggled.remove(path) {
			model.json_toggled.insert(path.to_owned());
		}
	});
}

/// Shows a value's JSON whole.
pub fn show_all_json(name: &str) {
	update(|model| {
		model.json_all.insert(name.to_owned());
	});
}

/// Says what an action did, in the pane it was taken in.
pub fn say(words: impl Into<String>) {
	let words = words.into();
	update(|model| {
		model.said = Some(fresh(model.said.as_deref(), words));
		model.quiet = false;
		// One voice per action: the list's count keeps quiet.
		model.count_due = false;
	});
}

/// `words`, changed by a trailing no-break space when they are what was
/// last said, so the live region speaks a repeated action again.
fn fresh(last: Option<&str>, words: String) -> String {
	match last {
		Some(last) if last.trim_end_matches('\u{a0}') == words && !last.ends_with('\u{a0}') => {
			format!("{words}\u{a0}")
		}

		_ => words,
	}
}

/// Says what an action did to assistive technology only, for a change
/// that shows for itself.
pub fn announce(words: impl Into<String>) {
	let words = words.into();
	update(|model| {
		model.said = Some(fresh(model.said.as_deref(), words));
		model.quiet = true;
		model.count_due = false;
	});
}

/// Copies `text`, and says so with `words` once it is copied.
pub fn copy(text: &str, words: &str) {
	hub::copy(text, words.to_owned());
}

/// Puts the selected element's current classes back in the editor.
pub fn reset_classes() {
	update(|model| model.drafts.classes = None);
}

/// Shows only the items in `status` on one of the app's views, or all of
/// them again.
pub fn filter(panel: Panel, status: Option<&str>) {
	update(|model| {
		model.reveal += 1;
		match status {
			Some(status) => {
				model.filters.insert(panel, status.to_owned());
			}
			None => {
				model.filters.remove(&panel);
			}
		}

		model.said = None;
	});
}

/// Narrows one of the app's views to the rows that show `text`.
pub fn search_list(panel: Panel, text: &str) {
	update(|model| {
		model.reveal += 1;
		if text.trim().is_empty() {
			model.list_search.remove(&panel);
		} else {
			model.list_search.insert(panel, text.to_owned());
		}

		model.said = None;
		model.count_due = true;
	});
}

/// Sorts one of the app's views by a column: numbers largest first and
/// words from A, then the other way, then back in the order things
/// happened.
pub fn sort(panel: Panel, column: usize, name: &str, numeric: bool) {
	let said = update(|model| {
		model.reveal += 1;
		let next = match model.sorts.get(&panel) {
			Some(sort) if sort.column == column && sort.descending != numeric => None,
			Some(sort) if sort.column == column => Some(Sort {
				column,
				descending: !sort.descending,
			}),

			_ => Some(Sort {
				column,
				descending: numeric,
			}),
		};
		let said = match next {
			Some(sort) => format!(
				"Sorted by {name}, {}.",
				crate::view::sort_words(name, numeric, sort.descending)
			),
			None => "Back in the order they happened.".to_owned(),
		};
		match next {
			Some(sort) => model.sorts.insert(panel, sort),
			None => model.sorts.remove(&panel),
		};

		said
	});
	announce(said);
}

/// Picks an item on one of the app's views to show its details.
pub fn pick_item(panel: Panel, key: &str) {
	update(|model| {
		model.reveal += 1;
		model.picked.insert(panel, key.to_owned());
		model.said = None;
	});
}

/// Shows an item on another of the app's views: that view, with the item
/// picked and in sight, so a filter there that would hide it is cleared.
///
/// `at` is when the item happened, in milliseconds since the session
/// opened: a list cleared since shows what it hid again.
pub fn go_to(panel: Panel, key: &str, at: u64, words: impl Into<String>) {
	let mut words = words.into();
	let unhid = update(|model| {
		model.reveal += 1;
		if model.panel != panel {
			model.list_width = None;
			model.toolbar_height = None;
		}

		model.panel = panel;
		model.picked.insert(panel, key.to_owned());
		let narrowed =
			model.filters.remove(&panel).is_some() | model.list_search.remove(&panel).is_some();
		let cleared = model
			.current
			.clone()
			.and_then(|id| {
				let floor = model.cleared.get(&(id.clone(), panel)).copied()?;
				(at < floor).then(|| model.cleared.remove(&(id, panel)))
			})
			.is_some();
		(narrowed, cleared)
	});

	match unhid {
		(_, true) => words.push_str(" The cleared ones show again."),
		(true, false) => words.push_str(" Its filter is cleared."),
		_ => {}
	}

	announce(words);
}

/// Follows a link: does what `go` does, and remembers where the person was,
/// so Back returns there.
pub fn follow(go: impl FnOnce()) {
	let place = peek(Model::place);
	go();

	if let Some(place) = place {
		update(|model| model.remember(place));
	}
}

/// Returns to where the person was before the last link they followed.
/// Returns whether there was somewhere to go.
pub fn back() -> bool {
	let Some(place) = update(|model| model.back.pop()) else {
		return false;
	};
	show(&place.session);
	update(|model| {
		model.reveal += 1;
		if model.panel != place.panel && !(model.panel.is_element() && place.panel.is_element()) {
			model.list_width = None;
			model.toolbar_height = None;
		}

		model.panel = place.panel;
		model.said = None;
		if let Some(picked) = place.picked.clone() {
			model.picked.insert(place.panel, picked);
		}
	});

	if let Some(selection) = place.selected {
		select(selection.node, selection.key);
	}

	announce(format!("Back to {}.", place.name));
	true
}

/// Clears the calls or commits list of everything before `until`, in
/// milliseconds since the session opened, so only what comes after shows.
/// Nothing is dropped: `restore` shows it all again.
pub fn clear(panel: Panel, until: u64, words: impl Into<String>) {
	update(|model| {
		if let Some(id) = model.current.clone() {
			model.cleared.insert((id, panel), until);
		}

		model.reveal += 1;
		model.picked.remove(&panel);
		model.filters.remove(&panel);
		model.list_search.remove(&panel);
	});
	announce(words);
}

/// Shows everything a `clear` hid on the calls or commits list again.
pub fn restore(panel: Panel, words: impl Into<String>) {
	update(|model| {
		if let Some(id) = model.current.clone() {
			model.cleared.remove(&(id, panel));
		}

		model.reveal += 1;
	});
	announce(words);
}

/// Takes the list pane's laid-out width, to the 8px below, and keeps the
/// selected row in view when it changes.
pub fn list_width(width: f32) {
	if !width.is_finite() || width <= 0.0 {
		return;
	}

	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a positive pane width in pixels"
	)]
	let bucket = (width as u32) / 8 * 8;

	if peek(|model| model.list_width == Some(bucket)) {
		return;
	}

	update(|model| {
		model.list_width = Some(bucket);
		model.reveal += 1;
	});
}

/// Notes the details title's laid-out height: past one line, the shown
/// item's stamp moves into the details for as long as it and the pane's
/// width stay.
pub fn title_height(height: f32, panel: Panel, key: &str) {
	if height <= 40.0 {
		return;
	}

	let wanted = peek(|model| Some((panel, key.to_owned(), model.details_width)));

	if peek(|model| model.stamp_below != wanted) {
		update(|model| model.stamp_below = wanted);
	}
}

/// Records the details pane's width, to the 8px below.
pub fn details_width(width: f32) {
	if !width.is_finite() || width <= 0.0 {
		return;
	}

	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a positive pane width in pixels"
	)]
	let bucket = (width as u32) / 8 * 8;

	if peek(|model| model.details_width != Some(bucket)) {
		update(|model| model.details_width = Some(bucket));
	}
}

/// Opens or closes the sheet of keyboard keys.
pub fn show_keys(open: bool) {
	if peek(|model| model.keys_open != open) {
		update(|model| model.keys_open = open);
	}
}

/// Where the question mark's setting is kept between visits.
const QUESTION_KEY: &str = "lk-dt-question-key";

/// Puts back settings chosen on an earlier visit.
pub fn restore_settings() {
	if hub::saved_setting(QUESTION_KEY).as_deref() == Some("off") {
		update(|model| model.question_key_off = true);
	}
}

/// Turns the question mark, a key pressed alone, on or off as the way to
/// the keys sheet from anywhere.
pub fn question_key(on: bool) {
	update(|model| model.question_key_off = !on);

	hub::save_setting(QUESTION_KEY, if on { "on" } else { "off" });
	announce(if on {
		"The question mark opens the list of keys again."
	} else {
		"The question mark no longer opens the list of keys."
	});
}

/// Notes the list toolbar's laid-out height, to the pixel.
pub fn toolbar_height(height: f32) {
	if !height.is_finite() || height <= 0.0 {
		return;
	}

	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a positive strip height in pixels"
	)]
	let height = height.round() as u32;

	if peek(|model| model.toolbar_height == Some(height)) {
		return;
	}

	update(|model| model.toolbar_height = Some(height));
}

/// Turns picking in the app on or off.
pub fn pick() {
	// Stopping needs no hub: only starting does.
	if !peek(|model| model.picking) && unreachable("Pick") {
		return;
	}

	let (on, targets) = update(|model| {
		let targets = model.pick_targets();
		model.picking = !model.picking;
		// Picking shows its hint over the tree, so it starts there.
		if model.picking && !model.panel.is_element() {
			model.panel = Panel::Node;
		}
		model.said = Some(if model.picking {
			"Picking: click an element in the app to select it here. Escape stops.".to_owned()
		} else {
			"Stopped picking.".to_owned()
		});

		// The hint over the tree shows it.
		model.quiet = true;
		(model.picking, targets)
	});

	for session in targets {
		hub::send(&session, Command::Pick { on });
	}
}

/// Applies a change from the stream, then turns picking off in the
/// sessions another session's pick left armed. Returns whether the
/// interface should ask the hub for every session again.
pub fn receive(change: leptoskit_devtools_protocol::Change, now_ms: u64) -> bool {
	// Applied classes are waiting while the selected element's classes
	// aren't yet the ones sent; the snapshot that shows them says so.
	fn waiting(model: &Model) -> bool {
		model.applied.is_some()
			&& model.drafts.classes.as_ref().is_some_and(|draft| {
				model.node().is_some_and(|node| {
					node.classes
						.iter()
						.map(String::as_str)
						.ne(draft.split_whitespace())
				})
			})
	}
	let shown = crate::view::shown_row();
	let (reload, landed) = update(|model| {
		let before = waiting(model);
		model.count_due = false;
		// What the details show stays shown: a row the list chose by itself
		// becomes picked before new rows arrive.
		if let Some((panel, key)) = shown.filter(|(panel, _)| *panel == model.panel) {
			model.picked.entry(panel).or_insert(key);
		}

		let reload = model.apply(change, now_ms);
		let landed = (before && !waiting(model) && model.node().is_some())
			.then(|| model.session().map(Live::label))
			.flatten();
		(reload, landed)
	});

	if let Some(label) = landed {
		announce(format!(
			"Applied in {label}. Your source still has the old classes."
		));
	}

	let unpick = update(|model| std::mem::take(&mut model.unpick));

	for session in unpick {
		hub::send(&session, Command::Pick { on: false });
	}

	reload
}

/// Outlines a hovered tree row's element in the app, and the selection's
/// again when the pointer leaves, as browser DevTools do.
pub fn hover(key: Option<&MatchKey>) {
	let key = key.cloned().or_else(|| {
		peek(|model| {
			model
				.selected
				.as_ref()
				.map(|selection| selection.key.clone())
		})
	});
	send(Command::Highlight {
		key: key.unwrap_or_else(|| MatchKey::new("")),
	});
}

/// Asks the shown session for a fresh snapshot.
pub fn refresh() {
	if unreachable("Refresh") {
		return;
	}

	send(Command::RequestSnapshot);
	say("Asked the app for a fresh tree.");
}

/// Shows a panel beside the tree.
pub fn panel(panel: Panel) {
	update(|model| {
		model.reveal += 1;
		// Another view's list is another pane, measured as it mounts: until
		// then the window decides what fits.
		if model.panel != panel && !(model.panel.is_element() && panel.is_element()) {
			model.list_width = None;
			model.toolbar_height = None;
		}

		model.panel = panel;
		model.said = None;
	});
}

/// Edits the selected node's classes before they are applied.
pub fn edit_classes(text: &str) {
	update(|model| model.drafts.classes = Some(text.to_owned()));
}

/// Replaces the selected node's classes in the app.
pub fn apply_classes() {
	if unreachable("Apply") {
		return;
	}

	let change = peek(|model| {
		let node = model.node()?;
		let draft = model.drafts.classes.clone()?;
		Some((
			node.id.clone(),
			node.key.clone(),
			node.classes.join(" "),
			draft,
		))
	});

	if let Some((node, key, before, draft)) = change {
		update(|model| {
			// Keep the classes from before the first change, so Revert goes
			// back to what the source says.
			let before = match &model.applied {
				Some((applied, earlier)) if *applied == key => earlier.clone(),
				_ => before,
			};

			model.applied = Some((key, before));
		});
		let classes = draft.split_whitespace().map(str::to_owned).collect();
		send(Command::SetClasses { node, classes });

		if let Some(label) = peek(|model| model.session().map(Live::label)) {
			announce(format!("Applying to {label}…"));
		}
	}
}

/// Applies the draft classes to the selected element and to its
/// counterpart in every other session of the app that can change classes,
/// and says where.
pub fn apply_classes_everywhere() {
	if unreachable("Apply everywhere") {
		return;
	}

	let others = peek(|model| {
		let draft = model.drafts.classes.clone()?;
		let classes: Vec<String> = draft.split_whitespace().map(str::to_owned).collect();
		Some(
			model
				.counterparts()
				.into_iter()
				.filter(|counterpart| counterpart.session.has(Capability::Styles))
				.map(|counterpart| {
					(
						counterpart.session.info.id.clone(),
						counterpart.session.label(),
						counterpart.node.id.clone(),
						classes.clone(),
					)
				})
				.collect::<Vec<_>>(),
		)
	});
	let Some(others) = others else {
		return;
	};
	let here = peek(|model| model.session().map(Live::label)).unwrap_or_default();

	apply_classes();
	let mut places = vec![here];

	for (session, label, node, classes) in others {
		hub::send(&session, Command::SetClasses { node, classes });
		places.push(label);
	}

	say(format!("Applied in {}.", list_words(&places)));
}

/// `a`, `a and b`, `a, b and c`.
fn list_words(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[one] => one.clone(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

/// Puts back the classes the selected element had before they were first
/// applied.
pub fn revert_classes() {
	let before = peek(|model| {
		let node = model.node()?;
		model
			.applied
			.as_ref()
			.filter(|(key, _)| *key == node.key)
			.map(|(_, before)| before.clone())
	});

	if let Some(before) = before {
		edit_classes(&before);
		apply_classes();
		update(|model| model.applied = None);
	}
}

/// Edits the route to navigate to.
pub fn edit_route(text: &str) {
	update(|model| model.drafts.route = Some(text.to_owned()));
}

/// Navigates the app to the route being edited.
pub fn navigate() {
	if unreachable("Go to route") {
		return;
	}

	let href = peek(|model| model.drafts.route.clone()).unwrap_or_default();
	let href = href.trim();

	if href.is_empty() {
		problem("Enter a route to navigate to, such as /settings.");

		return;
	}

	send(Command::Navigate {
		href: href.to_owned(),
	});
	say(format!("Asked the app to go to {href}."));
}

/// Refetches a query.
pub fn refetch(key: &str) {
	if unreachable("Refetch") {
		return;
	}

	send(Command::RefetchQuery {
		key: key.to_owned(),
	});
	say(format!("Asked the app to refetch {key}."));
}

/// Marks a query stale.
pub fn invalidate(key: &str) {
	if unreachable("Invalidate") {
		return;
	}

	send(Command::InvalidateQuery {
		key: key.to_owned(),
	});
	say(format!("Asked the app to mark {key} stale."));
}

/// Edits a query's data, as JSON, before it is saved.
pub fn edit_query(key: &str, json: &str) {
	update(|model| {
		model.drafts.queries.insert(key.to_owned(), json.to_owned());
		model.drafts.invalid = None;
	});
}

/// Stops editing a query's data.
pub fn cancel_query(key: &str) {
	update(|model| {
		model.drafts.queries.remove(key);
		model.drafts.invalid = None;
	});
}

/// Replaces a query's data with the JSON being edited: the editor holds
/// the data alone, and the app takes the whole value it sent with its
/// data replaced.
pub fn save_query(key: &str) {
	if unreachable("Save") {
		return;
	}

	let edit = peek(|model| {
		let draft = model.drafts.queries.get(key)?.clone();
		let value = model.session()?.view.queries.get(key)?.clone();
		Some((draft, value))
	});

	if let Some((draft, current)) = edit
		&& let Some(data) = parsed(key, &draft, &current)
	{
		let mut json = current.json.clone();

		match &mut json {
			serde_json::Value::Object(map) => {
				map.insert("data".to_owned(), data.json);
			}
			other => *other = serde_json::json!({ "data": data.json }),
		}

		send(Command::SetQueryData {
			key: key.to_owned(),
			value: Value {
				type_name: current.type_name,
				json,
				truncated: false,
			},
		});
		cancel_query(key);
		say(format!("Sent {key} to the app."));
	}
}

/// Edits named state, as JSON, before it is saved.
pub fn edit_state(name: &str, json: &str) {
	update(|model| {
		model.drafts.state.insert(name.to_owned(), json.to_owned());
		model.drafts.invalid = None;
	});
}

/// Stops editing named state.
pub fn cancel_state(name: &str) {
	update(|model| {
		model.drafts.state.remove(name);
		model.drafts.invalid = None;
	});
}

/// Replaces named state with the JSON being edited.
pub fn save_state(name: &str) {
	if unreachable("Save") {
		return;
	}

	let edit = peek(|model| {
		let draft = model.drafts.state.get(name)?.clone();
		let value = model.session()?.view.state.get(name)?.clone();
		Some((draft, value))
	});

	if let Some((draft, value)) = edit
		&& let Some(value) = parsed(name, &draft, &value)
	{
		send(Command::SetState {
			name: name.to_owned(),
			value,
		});
		cancel_state(name);
		say(format!("Sent {name} to the app."));
	}
}

/// The edited JSON as a value of the same type. JSON that doesn't parse
/// is reported under the editor for `name`, where it can be fixed.
fn parsed(name: &str, draft: &str, current: &Value) -> Option<Value> {
	match serde_json::from_str(draft) {
		Ok(json) => Some(Value {
			type_name: current.type_name.clone(),
			json,
			truncated: false,
		}),
		Err(error) => {
			update(|model| {
				model.drafts.invalid = Some((name.to_owned(), json_mistake(&error)));
			});
			None
		}
	}
}

/// What is wrong with JSON that doesn't parse, in plain words, and where.
fn json_mistake(error: &serde_json::Error) -> String {
	let said = error.to_string();
	let said = said.split(" at line ").next().unwrap_or_default();

	let plain = match said {
		"EOF while parsing a string" => "The string isn't closed: add a closing quote",
		"EOF while parsing an object" => "The object isn't closed: add a closing }",
		"EOF while parsing a list" => "The list isn't closed: add a closing ]",
		"EOF while parsing a value" => "It ends where a value should be",
		"expected value" => "A value is missing or isn't JSON; words need double quotes",
		"trailing comma" => "Remove the comma before the closing bracket",
		"key must be a string" => "A key needs double quotes",
		"expected `,` or `}`" => "A comma or a closing } is missing",
		"expected `,` or `]`" => "A comma or a closing ] is missing",
		"expected `:`" => "A colon is missing after a key",
		"trailing characters" => "Something follows the value: remove it",
		other => other,
	};

	format!(
		"{plain} (line {}, column {}).",
		error.line(),
		error.column()
	)
}

/// Starts or stops recording commit timings; false when the hub isn't answering, so
/// nothing was sent.
pub fn profile(on: bool) -> bool {
	if unreachable("Profiling") {
		return false;
	}
	send(if on {
		Command::StartProfiling
	} else {
		Command::StopProfiling
	});

	true
}

/// Highlights the selected node in every session of the app that has it.
pub fn highlight_everywhere() {
	if unreachable("Highlight everywhere") {
		return;
	}

	let targets = peek(|model| {
		let key = model.selected.as_ref()?.key.clone();
		let mut sessions: Vec<SessionId> = model.current.iter().cloned().collect();
		sessions.extend(
			model
				.counterparts()
				.iter()
				.filter(|counterpart| counterpart.session.has(Capability::Tree))
				.map(|counterpart| counterpart.session.info.id.clone()),
		);
		Some((key, sessions))
	});

	if let Some((key, sessions)) = targets {
		let count = sessions.len();

		for session in sessions {
			hub::send(&session, Command::Highlight { key: key.clone() });
		}

		update(|model| model.highlighted = Some((key, count)));
		announce(format!("Highlighted in {count} sessions."));
	}
}

/// Shows the selected node's counterpart in another session, and says so.
pub fn compare(session: &SessionId) {
	follow(|| switch(session));
}

/// Shows a session the person chose, and says which, so a screen reader
/// hears the change of view.
pub fn switch(session: &SessionId) {
	show(session);
	let shown = peek(|model| model.session().map(Live::label));

	if let Some(shown) = shown {
		announce(format!("Showing {shown}."));
	}
}

/// What a key pressed on a tree row does.
enum TreeMove {
	Select(NodeRef, MatchKey),
	Toggle(NodeRef),
}

/// Moves through the tree from the selected row, as a tree view does:
/// up and down step through the visible rows, Home and End jump to the ends,
/// right opens a row or steps into it, and left closes it or steps out to
/// its parent. Returns whether the key moved anything, so the row can keep
/// it from the page and move focus to the new row.
/// How many rows Page Up and Page Down move in the tree.
const PAGE_ROWS: usize = 10;

pub fn tree_key(key: &str) -> bool {
	let step = peek(|model| {
		let rows = model.rows();
		let at = model
			.selected
			.as_ref()
			.and_then(|selection| rows.iter().position(|row| row.node.id == selection.node));
		let select = |index: usize| {
			rows.get(index)
				.map(|row| TreeMove::Select(row.node.id.clone(), row.node.key.clone()))
		};

		// With nothing selected, focus sits on the first row, so the arrows
		// move from there: Down goes to the second.
		let at = match (key, at) {
			("ArrowDown" | "ArrowRight" | "ArrowLeft", None) if !rows.is_empty() => Some(0),
			_ => at,
		};

		match (key, at) {
			("ArrowUp", None) | ("Home", _) => select(0),
			("End", _) => rows.len().checked_sub(1).and_then(select),
			("PageDown", at) => select(
				at.map_or(0, |at| at + PAGE_ROWS)
					.min(rows.len().saturating_sub(1)),
			),
			("PageUp", at) => select(at.map_or(0, |at| at.saturating_sub(PAGE_ROWS))),
			("ArrowDown", Some(at)) => select(at + 1),
			("ArrowUp", Some(at)) => at.checked_sub(1).and_then(select),
			("ArrowRight", Some(at)) => {
				let row = &rows[at];

				match (row.parent, row.collapsed) {
					(true, true) => Some(TreeMove::Toggle(row.node.id.clone())),
					(true, false) => select(at + 1),
					(false, _) => None,
				}
			}
			("ArrowLeft", Some(at)) => {
				let row = &rows[at];

				if row.parent && !row.collapsed {
					Some(TreeMove::Toggle(row.node.id.clone()))
				} else {
					let parent = row.node.parent.as_ref()?;
					rows.iter()
						.position(|other| &other.node.id == parent)
						.and_then(select)
				}
			}
			// Typing a letter moves to the next row whose component or
			// kind starts with it, as in a file list.
			(typed, at)
				if typed.chars().count() == 1 && typed.chars().all(char::is_alphanumeric) =>
			{
				let typed = typed.to_lowercase();
				let from = at.map_or(0, |at| at + 1);
				(from..rows.len())
					.chain(0..from)
					.find(|&index| {
						let row = &rows[index];
						row.component
							.unwrap_or(&row.node.kind)
							.to_lowercase()
							.starts_with(&typed)
					})
					.and_then(select)
			}
			_ => None,
		}
	});

	match step {
		Some(TreeMove::Select(node, key)) => {
			select(node, key);
			true
		}
		Some(TreeMove::Toggle(node)) => {
			toggle(&node);
			true
		}
		None => false,
	}
}

/// Shows the next appearance: the device's, light, or dark.
pub fn cycle_appearance() {
	use leptoskit::appearance::Appearance;

	let (next, word) = match leptoskit::appearance::get_untracked() {
		Appearance::System => (Appearance::Light, "light"),
		Appearance::Light => (Appearance::Dark, "dark"),
		Appearance::Dark => (Appearance::System, "system"),
	};

	leptoskit::appearance::set(next);
	hub::save_theme(word);
	announce(match next {
		Appearance::System => "Theme: the system's.",
		Appearance::Light => "Theme: light.",
		Appearance::Dark => "Theme: dark.",
	});
}

/// Puts back the theme picked on an earlier visit.
pub fn restore_appearance() {
	use leptoskit::appearance::Appearance;

	let theme = match hub::saved_theme().as_deref() {
		Some("light") => Appearance::Light,
		Some("dark") => Appearance::Dark,
		_ => return,
	};

	leptoskit::appearance::set(theme);
}

/// Opens a source location in the editor.
pub fn open_in_editor(url: &str) {
	hub::open(url);
	say("Asked your editor to open it.");
}

/// Clears the problem on screen.
pub fn dismiss() {
	update(|model| model.notice = None);
}
