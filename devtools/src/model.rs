//! What the interface shows, and how hub changes update it.
//!
//! Everything here is plain data, so the rules are tested on the host: which
//! session is shown, which tree rows are visible, how a page reload switches
//! sessions, and where guest reloads fall on the timelines.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Change;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionInfo;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::SessionView;
use serde::Deserialize;

/// The most tree rows drawn at once; a search narrows a larger tree.
pub const MAX_ROWS: usize = 1500;

/// What `GET /api/hub` says about the hub.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct HubInfo {
	/// The CLI's version, which is also the interface's.
	pub version: String,
	/// The project's root, for opening source files.
	pub root: String,
}

/// Whether the change stream is connected.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Connection {
	/// Loading the sessions and opening the stream.
	#[default]
	Connecting,
	/// Receiving changes.
	Live,
	/// The stream dropped; the browser reconnects on its own.
	Lost,
}

/// Connection settings and status for the standalone desktop debugger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desktop {
	/// The normalized hub base URL currently targeted, such as `http://127.0.0.1:7340`.
	pub address: String,
	/// The hub address field's current text, which may not be submitted yet.
	pub draft: String,
	/// The last connection or validation error shown on the connect screen.
	pub error: Option<String>,
	/// Whether the connect screen is shown even while connected to a hub.
	pub editing: bool,
}

impl Desktop {
	/// Starts targeting `address`.
	#[must_use]
	pub fn new(address: impl Into<String>) -> Self {
		let address = address.into();
		Self {
			draft: address.clone(),
			address,
			error: None,
			editing: false,
		}
	}
}

/// A list sorted by one of its columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
	/// The column, counted from the first.
	pub column: usize,
	/// Largest or latest first.
	pub descending: bool,
}

/// The panel beside the tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Panel {
	/// The selected node: source, frame, classes, other platforms.
	#[default]
	Node,
	/// The selected node's classes and their declarations.
	Styles,
	/// The current route.
	Route,
	/// The query cache.
	Queries,
	/// Mutations.
	Mutations,
	/// Tracked forms.
	Forms,
	/// Named state.
	State,
	/// Plugin and server calls.
	Calls,
	/// Render commits.
	Commits,
}

impl Panel {
	/// Every panel, in tab order.
	pub const ALL: [Self; 9] = [
		Self::Node,
		Self::Styles,
		Self::Route,
		Self::Queries,
		Self::Mutations,
		Self::Forms,
		Self::State,
		Self::Calls,
		Self::Commits,
	];

	/// The panels about the selected element, which share the tree's view.
	pub const ELEMENT: [Self; 2] = [Self::Node, Self::Styles];

	/// The panels about the whole app, each a view of its own.
	pub const APP: [Self; 7] = [
		Self::Route,
		Self::Queries,
		Self::Mutations,
		Self::Forms,
		Self::State,
		Self::Calls,
		Self::Commits,
	];

	/// Whether the panel is about the selected element, beside the tree.
	#[must_use]
	pub fn is_element(self) -> bool {
		matches!(self, Self::Node | Self::Styles)
	}

	/// The tab's label.
	#[must_use]
	pub fn label(self) -> &'static str {
		match self {
			Self::Node => "Node",
			Self::Styles => "Styles",
			Self::Route => "Route",
			Self::Queries => "Queries",
			Self::Mutations => "Mutations",
			Self::Forms => "Forms",
			Self::State => "State",
			Self::Calls => "Calls",
			Self::Commits => "Commits",
		}
	}
}

/// One session the interface knows, with its mirror.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
	/// What the agent said when it opened the session.
	pub info: SessionInfo,
	/// The mirrored state, kept current from the stream.
	pub view: SessionView,
	/// When the guest reloaded, in milliseconds since the session opened.
	pub reloads: Vec<u64>,
	/// Whether commit profiling is on.
	pub profiling: bool,
}

impl Live {
	/// A session with nothing mirrored yet.
	#[must_use]
	pub fn new(info: SessionInfo) -> Self {
		Self {
			info,
			view: SessionView::default(),
			reloads: Vec::new(),
			profiling: false,
		}
	}

	/// Whether the session feeds or accepts `capability`.
	#[must_use]
	pub fn has(&self, capability: Capability) -> bool {
		self.info.hello.has(capability)
	}

	/// Whether the session reports what a panel shows.
	#[must_use]
	pub fn reports(&self, panel: Panel) -> bool {
		// A session that holds values for a view reports it, whatever its
		// hello said, so a link to them never lands on "doesn't report".
		let view = &self.view;

		match panel {
			Panel::Node | Panel::Styles | Panel::Route => true,
			Panel::Queries => self.has(Capability::Queries) || !view.queries.is_empty(),
			Panel::Mutations => self.has(Capability::Mutations) || !view.mutations.is_empty(),
			Panel::Forms => self.has(Capability::Forms) || !view.forms.is_empty(),
			Panel::State => self.has(Capability::State) || !view.state.is_empty(),
			Panel::Calls => {
				self.has(Capability::Calls)
					|| self.has(Capability::Rpc)
					|| !view.calls.is_empty()
					|| !view.rpc.is_empty()
			}
			Panel::Commits => self.has(Capability::Commits) || !view.commits.is_empty(),
		}
	}

	/// The session's platform and device, for labels.
	#[must_use]
	pub fn label(&self) -> String {
		let hello = &self.info.hello;

		match &hello.device {
			Some(device) => format!("{} · {device}", platform_name(hello.platform)),
			None => platform_name(hello.platform).to_owned(),
		}
	}

	/// Whether the guest reloads in place rather than as a new session.
	fn reloads_in_place(&self) -> bool {
		!matches!(
			self.info.hello.platform,
			Platform::Web | Platform::Extension
		)
	}
}

/// The selected node: its id in the shown session, and the key that finds
/// it again after a reload or on another platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
	/// The node in the shown session.
	pub node: NodeRef,
	/// Its cross-platform key.
	pub key: MatchKey,
}

/// Where the person was before following a link: the session, the view,
/// what was picked on it and the selected element, so Back returns there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
	/// The session shown.
	pub session: SessionId,
	/// The view shown.
	pub panel: Panel,
	/// What was picked on that view.
	pub picked: Option<String>,
	/// The selected element.
	pub selected: Option<Selection>,
	/// Words naming it, for the Back button: "Commits on iOS".
	pub name: String,
	/// Its view or element alone, shown on the Back button: "Commits".
	pub short: String,
}

/// How many links back the Back button remembers.
pub const BACK_PLACES: usize = 20;

/// What the user is typing, before it is sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drafts {
	/// The selected node's classes.
	pub classes: Option<String>,
	/// The route to navigate to.
	pub route: Option<String>,
	/// Query data being edited, by key.
	pub queries: BTreeMap<String, String>,
	/// Named state being edited, by name.
	pub state: BTreeMap<String, String>,
	/// The query or state whose edit didn't parse, and why, until it is
	/// edited again or cancelled.
	pub invalid: Option<(String, String)>,
}

/// One visible tree row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row<'a> {
	/// The node.
	pub node: &'a Node,
	/// How deep it is.
	pub depth: usize,
	/// Whether it has children.
	pub parent: bool,
	/// Whether its children are hidden.
	pub collapsed: bool,
	/// Whether it matches the search.
	pub matched: bool,
	/// The `#[component]` whose output starts here: the node's component,
	/// when its parent belongs to another one.
	pub component: Option<&'a str>,
}

/// One entry on the calls or commits timeline.
#[derive(Clone, Debug, PartialEq)]
pub enum Moment<'a> {
	/// A plugin bridge call.
	Call(&'a leptoskit_devtools_protocol::CallRecord),
	/// A server rpc attempt.
	Rpc(&'a leptoskit_devtools_protocol::RpcAttempt),
	/// A render commit.
	Commit(&'a leptoskit_devtools_protocol::Commit),
	/// The guest reloaded.
	Reload(u64),
}

impl Moment<'_> {
	fn at(&self) -> u64 {
		match self {
			Self::Call(call) => call.started_ms,
			Self::Rpc(attempt) => attempt.started_ms,
			Self::Commit(commit) => commit.at_ms,
			Self::Reload(at) => *at,
		}
	}
}

/// The same node in another session of the app.
#[derive(Clone, Debug, PartialEq)]
pub struct Counterpart<'a> {
	/// The other session.
	pub session: &'a Live,
	/// Its node with the same match key.
	pub node: &'a Node,
}

/// Everything the interface shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
	/// Framed by the browser `DevTools` panel: no sessions sidebar.
	pub embed: bool,
	/// Standalone desktop debugger connection state (`None` on the web).
	pub desktop: Option<Desktop>,
	/// Whether the change stream is connected.
	pub connection: Connection,
	/// When the stream was lost, in milliseconds since the epoch, while it
	/// is.
	pub lost_at_ms: Option<u64>,
	/// What the person pressed while the hub wasn't answering, and that it
	/// wasn't sent, until it answers again.
	pub refused: Option<String>,
	/// Whether a reconnect the person asked for is under way.
	pub retrying: bool,
	/// When the last reconnect the person asked for failed, in milliseconds
	/// since the epoch, until the stream opens.
	pub retry_failed_at_ms: Option<u64>,
	/// What the hub said about itself.
	pub hub: Option<HubInfo>,
	/// Every session, by id.
	pub sessions: BTreeMap<SessionId, Live>,
	/// The session shown.
	pub current: Option<SessionId>,
	/// A session asked for before it was known, such as by the panel.
	pub wanted: Option<SessionId>,
	/// In the panel, whether it has had its chance to name a session, so the
	/// interface may choose one itself.
	pub waited: bool,
	/// The selected node.
	pub selected: Option<Selection>,
	/// Nodes whose children are hidden.
	pub collapsed: BTreeSet<NodeRef>,
	/// The tree search.
	pub search: String,
	/// Whether picking is on in the shown session.
	pub picking: bool,
	/// The panel beside the tree.
	pub panel: Panel,
	/// Unsent edits.
	pub drafts: Drafts,
	/// The last problem, until it is dismissed.
	pub notice: Option<String>,
	/// The element "Highlight everywhere" last lit, and in how many
	/// sessions, until the selection changes.
	pub highlighted: Option<(MatchKey, usize)>,
	/// The element whose classes were last applied, and its classes before,
	/// until the selection changes.
	pub applied: Option<(MatchKey, String)>,
	/// The item picked on each of the app's views: a query, a call, a
	/// commit. A view whose pick is gone shows its first item.
	pub picked: BTreeMap<Panel, String>,
	/// Sessions still picking after another session's pick ended it, for
	/// the store to turn off.
	pub unpick: Vec<SessionId>,
	/// The status each of the app's views is filtered to, such as "error".
	pub filters: BTreeMap<Panel, String>,
	/// The words each of the app's views is narrowed to, matched against
	/// what its rows show.
	pub list_search: BTreeMap<Panel, String>,
	/// The column each of the app's views is sorted by, when not in the
	/// order things happened.
	pub sorts: BTreeMap<Panel, Sort>,
	/// JSON objects and arrays folded or unfolded against their default,
	/// by path: the value's name, then each key or index.
	pub json_toggled: BTreeSet<String>,
	/// Values shown whole, past the usual number of lines.
	pub json_all: BTreeSet<String>,
	/// Minutes ahead of UTC where DevTools runs, for times of day.
	pub utc_offset_minutes: i32,
	/// What the last action did, said once to assistive technology and
	/// shown in the pane it was taken in, until the next.
	pub said: Option<String>,
	/// Whether `said` is for assistive technology only, since the change it
	/// describes shows for itself, as a sorted column's arrow does.
	pub quiet: bool,
	/// Grows each time the selection moves by anything but scrolling to it
	/// (a pick, a session switch, a sort or filter, a key), so the selected
	/// row is scrolled into view once.
	pub reveal: u64,
	/// Where each session's calls and commits lists were last cleared, in
	/// milliseconds since it opened: only what starts from then on shows.
	pub cleared: BTreeMap<(SessionId, Panel), u64>,
	/// The list pane's measured width, to the 8px below, once laid out.
	/// Columns and other extras show by it; until it is known, by window
	/// widths worked out from the panes beside the list.
	pub list_width: Option<u32>,
	/// The view, item and details width at which the item's status stamp
	/// wrapped under its name: there the stamp opens the details instead,
	/// so the strip keeps the list toolbar's height and their rules meet.
	pub stamp_below: Option<(Panel, String, Option<u32>)>,
	/// The details pane's measured width, to the 8px below, once laid out:
	/// a folded JSON line is cut to it at a word.
	pub details_width: Option<u32>,
	/// The list toolbar's measured height, once laid out: the details
	/// strip beside it matches it, so their rules meet when it wraps.
	pub toolbar_height: Option<u32>,
	/// Whether the sheet of keyboard keys is open.
	pub keys_open: bool,
	/// Whether the person just narrowed a list by typing, so its count is
	/// said once; data arriving changes the count without a word.
	pub count_due: bool,
	/// Where each link followed was taken from, newest last, for Back.
	pub back: Vec<Place>,
	/// Whether the question mark, a key pressed alone, no longer opens the
	/// keys sheet from anywhere, for those whose speech or switch input
	/// types it by accident.
	pub question_key_off: bool,
}

impl Model {
	/// Where the person is now, to come back to after following a link.
	#[must_use]
	pub fn place(&self) -> Option<Place> {
		let live = self.session()?;
		let what = if self.panel.is_element() {
			self.node().map_or_else(
				|| self.panel.label().to_owned(),
				|node| node.component.clone().unwrap_or_else(|| node.kind.clone()),
			)
		} else {
			self.panel.label().to_owned()
		};

		Some(Place {
			session: live.info.id.clone(),
			panel: self.panel,
			picked: self.picked.get(&self.panel).cloned(),
			selected: self.selected.clone(),
			name: format!("{what} on {}", live.label()),
			short: what,
		})
	}

	/// Remembers `place` for Back, unless it is where the person still is.
	pub fn remember(&mut self, place: Place) {
		let still = self.place().is_some_and(|here| {
			here.session == place.session
				&& here.panel == place.panel
				&& here.picked == place.picked
				&& here.selected == place.selected
		});

		if still {
			return;
		}

		self.back.push(place);

		if self.back.len() > BACK_PLACES {
			self.back.remove(0);
		}
	}

	/// Where the shown session's `panel` list was last cleared.
	#[must_use]
	pub fn cleared(&self, panel: Panel) -> Option<u64> {
		let id = self.current.as_ref()?;
		self.cleared.get(&(id.clone(), panel)).copied()
	}

	/// The shown session.
	#[must_use]
	pub fn session(&self) -> Option<&Live> {
		self.current.as_ref().and_then(|id| self.sessions.get(id))
	}

	/// The selected node, in the shown session's tree.
	#[must_use]
	pub fn node(&self) -> Option<&Node> {
		let selection = self.selected.as_ref()?;
		self.session()?.view.node(&selection.node)
	}

	/// Whether a newer session of the same app runs on the same platform and
	/// device: this one is an earlier page load that hasn't expired yet.
	#[must_use]
	pub fn superseded(&self, live: &Live) -> bool {
		self.sessions.values().any(|other| {
			other.info.hello.app == live.info.hello.app
				&& other.info.hello.platform == live.info.hello.platform
				&& other.info.hello.device == live.info.hello.device
				&& other.info.connected_at_ms > live.info.connected_at_ms
		})
	}

	/// Where Pick arms: the shown session and every current session of its
	/// app that can pick, so an element can be picked on any of them.
	#[must_use]
	pub fn pick_targets(&self) -> Vec<SessionId> {
		let Some(shown) = self.session() else {
			return Vec::new();
		};

		std::iter::once(shown.info.id.clone())
			.chain(
				self.sessions
					.values()
					.filter(|live| {
						live.info.id != shown.info.id
							&& live.info.hello.app == shown.info.hello.app
							&& live.has(Capability::Picking)
							&& !self.superseded(live)
					})
					.map(|live| live.info.id.clone()),
			)
			.collect()
	}

	/// Sessions grouped by app, each group newest first.
	#[must_use]
	pub fn apps(&self) -> Vec<(&str, Vec<&Live>)> {
		let mut apps: BTreeMap<&str, Vec<&Live>> = BTreeMap::new();

		for live in self.sessions.values() {
			apps.entry(live.info.hello.app.as_str())
				.or_default()
				.push(live);
		}

		apps.into_iter()
			.map(|(app, mut sessions)| {
				sessions.sort_by_key(|live| std::cmp::Reverse(live.info.connected_at_ms));
				(app, sessions)
			})
			.collect()
	}

	/// Replace every session with the hub's answers, keeping what is shown
	/// when it still exists.
	pub fn load(&mut self, states: Vec<SessionState>) {
		let previous = std::mem::take(&mut self.sessions);

		for state in states {
			let mut live = Live::new(state.info);
			live.view = state.view;

			if let Some(old) = previous.get(&live.info.id) {
				live.reloads.clone_from(&old.reloads);
				live.profiling = old.profiling;
			}

			self.sessions.insert(live.info.id.clone(), live);
		}

		if self
			.current
			.as_ref()
			.is_some_and(|id| !self.sessions.contains_key(id))
		{
			self.current = None;
		}

		if let Some(wanted) = self.wanted.clone()
			&& self.sessions.contains_key(&wanted)
		{
			self.show(&wanted);
		} else if self.current.is_none() && self.may_choose() {
			self.show_default();
		}
	}

	/// Whether the interface may pick a session itself: always, unless it is
	/// in the panel and the panel may still name one.
	#[must_use]
	pub fn may_choose(&self) -> bool {
		!self.embed || self.waited
	}

	/// In the panel, give up waiting for it to name a session: show the newest
	/// web session, and still switch if the named one appears later.
	pub fn stop_waiting(&mut self) {
		self.waited = true;

		if self.current.is_none() {
			let wanted = self.wanted.clone();
			self.show_default();

			if self.wanted.is_none() {
				self.wanted = wanted.filter(|id| !self.sessions.contains_key(id));
			}
		}
	}

	/// Show the newest web session, else the newest session.
	pub fn show_default(&mut self) {
		let newest = |web: bool| {
			self.sessions
				.values()
				.filter(|live| !web || live.info.hello.platform == Platform::Web)
				.max_by_key(|live| live.info.connected_at_ms)
				.map(|live| live.info.id.clone())
		};

		if let Some(id) = newest(true).or_else(|| newest(false)) {
			self.show(&id);
		}
	}

	/// Show a session, or remember it until the hub reports it.
	pub fn show(&mut self, id: &SessionId) {
		self.reveal += 1;

		if !self.sessions.contains_key(id) {
			self.wanted = Some(id.clone());

			return;
		}

		self.wanted = None;

		if self.current.as_ref() == Some(id) {
			return;
		}

		let same_app = match (self.session(), self.sessions.get(id)) {
			(Some(old), Some(new)) => old.info.hello.app == new.info.hello.app,
			_ => false,
		};

		// Picking stops in every session it was armed in, not only the one
		// left behind.
		if self.picking {
			self.unpick = self.pick_targets();
		}

		self.current = Some(id.clone());
		self.picking = false;
		self.said = None;
		// A class draft follows the element to its counterpart, so a change
		// tried on one platform can be checked on another before applying.
		let classes = self.drafts.classes.take().filter(|_| same_app);
		self.drafts = Drafts {
			classes,
			..Drafts::default()
		};

		// A view the new session doesn't report stays: it says so, and
		// offers the sessions that do, so going back finds the view again.

		if same_app {
			self.reselect();
		} else {
			self.selected = None;
			self.collapsed.clear();
		}
	}

	/// Apply one change from the stream. Returns whether the interface should
	/// ask the hub for every session again, because the change named a
	/// session it does not know.
	pub fn apply(&mut self, change: Change, now_ms: u64) -> bool {
		match change {
			Change::Opened { info } => {
				self.opened(info);
				false
			}
			Change::Closed { session } => {
				self.closed(&session, now_ms);
				false
			}
			Change::Event { session, event } => self.event(&session, &event, now_ms),
			Change::Command { session, command } => {
				self.command(&session, &command);
				false
			}
		}
	}

	fn opened(&mut self, info: SessionInfo) {
		let id = info.id.clone();
		let reload = self.session().is_some_and(|shown| {
			shown.info.hello.app == info.hello.app
				&& shown.info.hello.platform == info.hello.platform
				&& !shown.reloads_in_place()
		});
		self.sessions.insert(id.clone(), Live::new(info));

		if self.wanted.as_ref() == Some(&id)
			|| reload || (self.current.is_none() && self.may_choose())
		{
			self.show(&id);
		}
	}

	fn closed(&mut self, id: &SessionId, now_ms: u64) {
		let Some(gone) = self.sessions.remove(id) else {
			return;
		};

		if self.current.as_ref() != Some(id) {
			return;
		}

		// The session shown went away for good: say so, and where the view
		// went, rather than leave another session's lists to pass for its
		// own.
		let seconds =
			i64::try_from(now_ms / 1000).unwrap_or(0) + i64::from(self.utc_offset_minutes) * 60;
		let day = seconds.rem_euclid(86_400);
		let gone_words = format!(
			"{} disconnected at {:02}:{:02}:{:02}.",
			gone.label(),
			day / 3600,
			day % 3600 / 60,
			day % 60
		);

		self.current = None;
		// Follow the app to its newest session on the same platform, which is
		// where a reloaded page reports from.
		let next = self
			.sessions
			.values()
			.filter(|live| {
				live.info.hello.app == gone.info.hello.app
					&& live.info.hello.platform == gone.info.hello.platform
			})
			.max_by_key(|live| live.info.connected_at_ms)
			.map(|live| live.info.id.clone());

		// A reload is the same app carrying on: it needs no notice.
		match next {
			Some(next) => {
				self.show(&next);
				return;
			}
			None => {
				self.selected = None;
				self.picking = false;
				if self.may_choose() {
					self.show_default();
				}
			}
		}
		self.notice = Some(match self.session() {
			Some(now) => format!("{gone_words} Showing {} instead.", now.label()),
			None => gone_words,
		});
	}

	fn event(&mut self, id: &SessionId, event: &Event, now_ms: u64) -> bool {
		let shown = self.current.as_ref() == Some(id);
		let Some(live) = self.sessions.get_mut(id) else {
			return true;
		};

		if let Event::Snapshot { .. } = event
			&& live.view.tree.is_some()
			&& live.reloads_in_place()
		{
			let at = now_ms.saturating_sub(live.info.connected_at_ms);
			live.reloads.push(at);
		}

		live.view.apply(event);

		// Pick arms every session of the app: the first to report a pick
		// is shown with its element selected, and the others stop.
		if let Event::Picked { node, key } = event
			&& self.picking
		{
			let targets = self.pick_targets();

			if !shown && !targets.contains(id) {
				return false;
			}

			self.picking = false;
			self.show(id);
			self.unpick = targets.into_iter().filter(|target| target != id).collect();

			self.select(node.clone(), key.clone());

			if !self.panel.is_element() {
				self.panel = Panel::Node;
			}

			self.say_picked();

			return false;
		}

		if !shown {
			return false;
		}

		match event {
			Event::Snapshot { .. } | Event::TreePatch { .. } => self.reselect(),
			Event::Picked { node, key } => {
				self.picking = false;
				self.select(node.clone(), key.clone());

				if !self.panel.is_element() {
					self.panel = Panel::Node;
				}

				self.say_picked();
			}
			_ => {}
		}

		false
	}

	/// Says what a pick selected, and where, for the action line and a
	/// screen reader.
	fn say_picked(&mut self) {
		let picked = self.node().map(|node| node.kind.clone());
		let place = self.session().map(Live::label);

		if let (Some(kind), Some(place)) = (picked, place) {
			self.said = Some(format!("Picked {kind} in {place}."));
			self.quiet = false;
		}
	}

	fn command(&mut self, id: &SessionId, command: &Command) {
		if let Some(live) = self.sessions.get_mut(id) {
			match command {
				Command::StartProfiling => live.profiling = true,
				Command::StopProfiling => live.profiling = false,
				_ => {}
			}
		}

		if self.current.as_ref() == Some(id)
			&& let Command::Pick { on } = command
		{
			self.picking = *on;
		}
	}

	/// Select a node and reveal it in the tree.
	pub fn select(&mut self, node: NodeRef, key: MatchKey) {
		self.reveal += 1;
		self.drafts.classes = None;
		self.said = None;

		if self
			.highlighted
			.as_ref()
			.is_some_and(|(lit, _)| *lit != key)
		{
			self.highlighted = None;
		}

		if self
			.applied
			.as_ref()
			.is_some_and(|(applied, _)| *applied != key)
		{
			self.applied = None;
		}

		let ancestors = self
			.session()
			.map(|live| ancestors(&live.view, &node))
			.unwrap_or_default();

		for ancestor in ancestors {
			self.collapsed.remove(&ancestor);
		}

		self.selected = Some(Selection { node, key });
	}

	/// Find the selected node again by its key, after the tree changed or the
	/// session did. The selection clears when the key is gone.
	pub(crate) fn reselect(&mut self) {
		let Some(selection) = self.selected.clone() else {
			return;
		};
		let Some(live) = self.session() else {
			return;
		};
		let Some(tree) = &live.view.tree else {
			return;
		};

		if tree
			.nodes
			.iter()
			.any(|node| node.id == selection.node && node.key == selection.key)
		{
			return;
		}

		match tree.nodes.iter().find(|node| node.key == selection.key) {
			Some(node) => {
				let node = node.id.clone();
				self.select(node, selection.key);
			}
			None => self.selected = None,
		}
	}

	/// Show or hide a node's children.
	pub fn toggle(&mut self, node: &NodeRef) {
		if !self.collapsed.remove(node) {
			self.collapsed.insert(node.clone());
		}
	}

	/// Where the selected row falls among the search's matches, counted
	/// from one, and how many there are.
	#[must_use]
	pub fn match_position(&self) -> (Option<usize>, usize) {
		let rows = self.rows();
		let selected = self.selected.as_ref().map(|selection| &selection.node);
		let mut at = None;
		let mut count = 0;

		for row in rows.iter().filter(|row| row.matched) {
			count += 1;

			if selected == Some(&row.node.id) {
				at = Some(count);
			}
		}

		(at, count)
	}

	/// The tree rows to draw: every expanded node, or with a search, the
	/// matches and their ancestors.
	#[must_use]
	pub fn rows(&self) -> Vec<Row<'_>> {
		let Some(tree) = self.session().and_then(|live| live.view.tree.as_ref()) else {
			return Vec::new();
		};
		let nodes: BTreeMap<&NodeRef, &Node> =
			tree.nodes.iter().map(|node| (&node.id, node)).collect();
		let search = self.search.trim().to_lowercase();
		let keep = if search.is_empty() {
			BTreeSet::new()
		} else {
			matched(&nodes, &search)
		};

		let mut rows = Vec::new();
		let mut pending = vec![(&tree.root, 0)];
		let mut seen = BTreeSet::new();

		while let Some((id, depth)) = pending.pop() {
			if rows.len() == MAX_ROWS {
				break;
			}

			let Some(node) = nodes.get(id) else {
				continue;
			};

			if !seen.insert(id) || (!search.is_empty() && !keep.contains(id)) {
				continue;
			}

			let collapsed = search.is_empty() && self.collapsed.contains(id);
			let component = shown_component(&nodes, node);
			rows.push(Row {
				node,
				depth,
				parent: !node.children.is_empty(),
				collapsed,
				matched: !search.is_empty() && matches(node, component, &search),
				component,
			});

			if !collapsed {
				pending.extend(node.children.iter().rev().map(|child| (child, depth + 1)));
			}
		}

		rows
	}

	/// How many nodes the shown tree has.
	#[must_use]
	pub fn node_count(&self) -> usize {
		self.session()
			.and_then(|live| live.view.tree.as_ref())
			.map_or(0, |tree| tree.nodes.len())
	}

	/// The components whose output holds `node`, outermost first: the node
	/// each one's output starts at, and its name.
	#[must_use]
	pub fn owners<'a>(&'a self, node: &'a Node) -> Vec<(&'a Node, &'a str)> {
		let Some(live) = self.session() else {
			return Vec::new();
		};
		let parent_of = |node: &Node| {
			node.parent
				.as_ref()
				.and_then(|parent| live.view.node(parent))
		};
		let mut owners = Vec::new();
		let mut current = parent_of(node);

		while let Some(ancestor) = current {
			let parent = parent_of(ancestor);

			if let Some(component) = ancestor.component.as_deref()
				&& parent.and_then(|parent| parent.component.as_deref()) != Some(component)
			{
				owners.push((ancestor, component));
			}
			current = parent;
		}

		owners.reverse();
		owners
	}

	/// The selected node in every other session of the same app.
	#[must_use]
	pub fn counterparts(&self) -> Vec<Counterpart<'_>> {
		let (Some(shown), Some(selection)) = (self.session(), &self.selected) else {
			return Vec::new();
		};

		self.sessions
			.values()
			.filter(|live| {
				live.info.id != shown.info.id
					&& live.info.hello.app == shown.info.hello.app
					&& !self.superseded(live)
			})
			.filter_map(|live| {
				let node = live
					.view
					.tree
					.as_ref()?
					.nodes
					.iter()
					.find(|node| node.key == selection.key)?;
				Some(Counterpart {
					session: live,
					node,
				})
			})
			.collect()
	}

	/// The shown session's calls and rpc attempts, with guest reloads, oldest
	/// first.
	#[must_use]
	pub fn calls(&self) -> Vec<Moment<'_>> {
		let Some(live) = self.session() else {
			return Vec::new();
		};
		let mut moments: Vec<Moment<'_>> = live
			.view
			.calls
			.iter()
			.map(Moment::Call)
			.chain(live.view.rpc.iter().map(Moment::Rpc))
			.chain(live.reloads.iter().copied().map(Moment::Reload))
			.filter(|moment| moment.at() >= self.cleared(Panel::Calls).unwrap_or(0))
			.collect();
		moments.sort_by_key(Moment::at);
		moments
	}

	/// The shown session's commits, with guest reloads, oldest first.
	#[must_use]
	pub fn commits(&self) -> Vec<Moment<'_>> {
		let Some(live) = self.session() else {
			return Vec::new();
		};
		let mut moments: Vec<Moment<'_>> = live
			.view
			.commits
			.iter()
			.map(Moment::Commit)
			.chain(live.reloads.iter().copied().map(Moment::Reload))
			.filter(|moment| moment.at() >= self.cleared(Panel::Commits).unwrap_or(0))
			.collect();
		moments.sort_by_key(Moment::at);
		moments
	}

	/// The address that opens a source location in an editor, when the
	/// file is one this project plausibly holds. Guests report their own
	/// file names, so a path that climbs with `..` is refused rather than
	/// opened: the link is a convenience for the developer's own tree, not
	/// a way to make their editor open an arbitrary file.
	#[must_use]
	pub fn editor_url(
		&self,
		source: &leptoskit_devtools_protocol::SourceLocation,
	) -> Option<String> {
		let file = &source.file;

		if std::path::Path::new(&file.as_str())
			.components()
			.any(|component| matches!(component, std::path::Component::ParentDir))
		{
			return None;
		}
		let absolute = file.starts_with('/') || file.get(1..3) == Some(":\\");

		let path = match &self.hub {
			Some(hub) if !absolute && !hub.root.is_empty() => {
				format!("{}/{file}", hub.root.trim_end_matches('/'))
			}

			_ => file.clone(),
		};

		Some(format!(
			"vscode://file/{}:{}:{}",
			path.trim_start_matches('/'),
			source.line,
			source.column
		))
	}
}

/// A platform's name, for labels.
#[must_use]
pub fn platform_name(platform: Platform) -> &'static str {
	match platform {
		Platform::Web => "web",
		Platform::Macos => "macOS",
		Platform::Ios => "iOS",
		Platform::Android => "Android",
		Platform::Windows => "Windows",
		Platform::Linux => "Linux",
		Platform::Harmonyos => "HarmonyOS",
		Platform::Tui => "terminal",
		Platform::Extension => "extension",
	}
}

/// A frame as `x, y · w × h`.
#[must_use]
pub fn frame_text(frame: &Frame) -> String {
	format!(
		"{}, {} · {} × {}",
		round(frame.x),
		round(frame.y),
		round(frame.width),
		round(frame.height)
	)
}

fn round(value: f32) -> String {
	let rounded = (value * 10.0).round() / 10.0;

	if rounded.fract() == 0.0 {
		format!("{rounded:.0}")
	} else {
		format!("{rounded:.1}")
	}
}

/// A node ref as text.
#[must_use]
pub fn node_ref_text(node: &NodeRef) -> String {
	match node {
		NodeRef::Native(id) => id.to_string(),
		NodeRef::Web(path) => path.clone(),
	}
}

/// The component whose output starts at `node`: its component, when its
/// parent belongs to another one.
fn shown_component<'a>(nodes: &BTreeMap<&'a NodeRef, &'a Node>, node: &'a Node) -> Option<&'a str> {
	let parent_component = node
		.parent
		.as_ref()
		.and_then(|parent| nodes.get(parent))
		.and_then(|parent| parent.component.as_deref());
	node.component
		.as_deref()
		.filter(|component| Some(*component) != parent_component)
}

/// Whether `node` matches `search`. A component's name matches only the row
/// its output starts at, where the tree shows it.
fn matches(node: &Node, component: Option<&str>, search: &str) -> bool {
	node.kind.to_lowercase().contains(search)
		|| node
			.classes
			.iter()
			.any(|class| class.to_lowercase().contains(search))
		|| node
			.text
			.as_ref()
			.is_some_and(|text| text.to_lowercase().contains(search))
		|| node.key.as_str().to_lowercase() == search
		|| component.is_some_and(|component| component.to_lowercase().contains(search))
}

/// The nodes matching `search`, with every ancestor of each.
fn matched<'a>(nodes: &BTreeMap<&'a NodeRef, &'a Node>, search: &str) -> BTreeSet<&'a NodeRef> {
	let mut keep = BTreeSet::new();

	for node in nodes
		.values()
		.filter(|node| matches(node, shown_component(nodes, node), search))
	{
		let mut current = Some(&node.id);

		while let Some(id) = current
			&& keep.insert(id)
		{
			current = nodes.get(id).and_then(|node| node.parent.as_ref());
		}
	}

	keep
}

fn ancestors(view: &SessionView, node: &NodeRef) -> Vec<NodeRef> {
	let mut found = Vec::new();
	let mut current = view.node(node).and_then(|node| node.parent.clone());

	while let Some(id) = current {
		if found.contains(&id) {
			break;
		}

		current = view.node(&id).and_then(|node| node.parent.clone());
		found.push(id);
	}

	found
}

#[cfg(test)]
pub(crate) mod tests {
	use leptoskit_devtools_protocol::CallRecord;
	use leptoskit_devtools_protocol::CallStatus;
	use leptoskit_devtools_protocol::Commit;
	use leptoskit_devtools_protocol::Hello;
	use leptoskit_devtools_protocol::Snapshot;
	use leptoskit_devtools_protocol::SourceLocation;
	use leptoskit_devtools_protocol::Tree;

	use super::*;

	pub(crate) fn info(id: &str, app: &str, platform: Platform, at: u64) -> SessionInfo {
		let capabilities = if platform == Platform::Web {
			vec![
				Capability::Tree,
				Capability::Styles,
				Capability::Picking,
				Capability::Navigation,
			]
		} else {
			vec![
				Capability::Tree,
				Capability::Styles,
				Capability::Commits,
				Capability::Calls,
				Capability::Profiling,
				Capability::Queries,
				Capability::State,
				Capability::Editing,
			]
		};

		SessionInfo {
			id: SessionId::new(id),
			hello: Hello::new(
				app,
				platform,
				(platform == Platform::Ios).then(|| "iPhone 17".to_owned()),
				capabilities,
			),
			connected_at_ms: at,
			last_seen_ms: at,
		}
	}

	pub(crate) fn node(id: &str, parent: Option<&str>, kind: &str, children: &[&str]) -> Node {
		Node {
			id: NodeRef::Web(id.into()),
			key: MatchKey::new(format!("src/app.rs#{id}")),
			parent: parent.map(|parent| NodeRef::Web(parent.into())),
			kind: kind.into(),
			source: Some(SourceLocation {
				file: "src/app.rs".into(),
				line: u32::try_from(id.len()).unwrap(),
				column: 1,
			}),
			frame: Some(Frame {
				x: 0.0,
				y: 10.0 * id.len() as f32,
				width: 320.0,
				height: 44.5,
			}),
			classes: vec!["p-4".into(), format!("gap-{}", id.len())],
			text: (kind == "Text").then(|| format!("hello {id}")),
			children: children
				.iter()
				.map(|child| NodeRef::Web((*child).into()))
				.collect(),
			component: None,
			styles: Vec::new(),
		}
	}

	pub(crate) fn tree() -> Tree {
		Tree {
			root: NodeRef::Web("r".into()),
			nodes: vec![
				node("r", None, "View", &["ra", "rb"]),
				node("ra", Some("r"), "Text", &[]),
				node("rb", Some("r"), "View", &["rbc"]),
				node("rbc", Some("rb"), "Button", &[]),
			],
		}
	}

	pub(crate) fn snapshot() -> Event {
		Event::Snapshot {
			snapshot: Snapshot {
				tree: tree(),
				route: Some("/clips".into()),
				queries: Vec::new(),
				mutations: Vec::new(),
				forms: Vec::new(),
				state: Vec::new(),
				calls: Vec::new(),
				rpc: Vec::new(),
				reactive_graph: None,
			},
		}
	}

	fn opened(model: &mut Model, id: &str, platform: Platform, at: u64) {
		model.apply(
			Change::Opened {
				info: info(id, "commonplace", platform, at),
			},
			at,
		);
		model.apply(
			Change::Event {
				session: SessionId::new(id),
				event: snapshot(),
			},
			at,
		);
	}

	#[test]
	fn the_first_session_is_shown() {
		let mut model = Model::default();
		opened(&mut model, "ios", Platform::Ios, 1);
		assert_eq!(model.current, Some(SessionId::new("ios")));
	}

	#[test]
	fn loading_prefers_the_newest_web_session() {
		let mut model = Model::default();
		let state = |id, platform, at| {
			let mut view = SessionView::default();
			view.apply(&snapshot());
			SessionState {
				info: info(id, "commonplace", platform, at),
				view,
			}
		};
		model.load(vec![
			state("old-web", Platform::Web, 1),
			state("web", Platform::Web, 2),
			state("ios", Platform::Ios, 3),
		]);
		assert_eq!(model.current, Some(SessionId::new("web")));
		assert_eq!(
			model.session().unwrap().view.route.as_deref(),
			Some("/clips")
		);
	}

	#[test]
	fn an_embedded_page_waits_for_the_panel_to_name_a_session() {
		let mut model = Model {
			embed: true,
			..Model::default()
		};
		model.show(&SessionId::new("later"));
		opened(&mut model, "web", Platform::Web, 1);
		assert_eq!(model.current, None);
		opened(&mut model, "later", Platform::Web, 2);
		assert_eq!(model.current, Some(SessionId::new("later")));
		assert_eq!(model.wanted, None);
	}

	#[test]
	fn an_embedded_page_falls_back_to_the_newest_web_session() {
		let mut model = Model {
			embed: true,
			..Model::default()
		};
		opened(&mut model, "web", Platform::Web, 1);
		opened(&mut model, "ios", Platform::Ios, 2);
		model.show(&SessionId::new("missing"));
		assert_eq!(model.current, None);
		model.stop_waiting();
		assert_eq!(model.current, Some(SessionId::new("web")));
		// The named session still wins when it turns up.
		opened(&mut model, "missing", Platform::Web, 3);

		assert_eq!(model.current, Some(SessionId::new("missing")));
	}

	#[test]
	fn a_page_reload_switches_to_the_new_session_and_keeps_the_selection() {
		let mut model = Model::default();
		opened(&mut model, "web-1", Platform::Web, 1);
		let node = NodeRef::Web("rbc".into());
		let key = model
			.session()
			.unwrap()
			.view
			.node(&node)
			.unwrap()
			.key
			.clone();
		model.select(node.clone(), key.clone());
		opened(&mut model, "ios", Platform::Ios, 2);
		assert_eq!(model.current, Some(SessionId::new("web-1")));

		opened(&mut model, "web-2", Platform::Web, 3);
		assert_eq!(model.current, Some(SessionId::new("web-2")));
		assert_eq!(model.selected, Some(Selection { node, key }));

		model.apply(
			Change::Closed {
				session: SessionId::new("web-2"),
			},
			4,
		);
		assert_eq!(model.current, Some(SessionId::new("web-1")));
		// A reload is the app carrying on: no notice.
		assert_eq!(model.notice, None);
	}

	#[test]
	fn a_closed_session_falls_back_to_another() {
		let mut model = Model::default();
		opened(&mut model, "ios", Platform::Ios, 1);
		opened(&mut model, "web", Platform::Web, 2);
		model.show(&SessionId::new("ios"));
		model.apply(
			Change::Closed {
				session: SessionId::new("ios"),
			},
			3_723_000,
		);
		assert_eq!(model.current, Some(SessionId::new("web")));
		// It says where the view went, at the time it went.
		assert_eq!(
			model.notice.as_deref(),
			Some("iOS · iPhone 17 disconnected at 01:02:03. Showing web instead.")
		);
	}

	#[test]
	fn a_native_snapshot_after_the_first_marks_a_guest_reload() {
		let mut model = Model::default();
		opened(&mut model, "ios", Platform::Ios, 1000);
		assert!(model.session().unwrap().reloads.is_empty());
		model.apply(
			Change::Event {
				session: SessionId::new("ios"),
				event: Event::Commit {
					commit: Commit {
						seq: 1,
						at_ms: 500,
						mutations: 3,
						layout_us: Some(40),
						apply_us: Some(20),
					},
				},
			},
			1500,
		);
		model.apply(
			Change::Event {
				session: SessionId::new("ios"),
				event: snapshot(),
			},
			3000,
		);
		assert_eq!(model.session().unwrap().reloads, [2000]);
		assert_eq!(model.commits(), [Moment::Reload(2000)]);

		// A web snapshot is a new page, not a reload in place.
		opened(&mut model, "web", Platform::Web, 1);
		model.apply(
			Change::Event {
				session: SessionId::new("web"),
				event: snapshot(),
			},
			2,
		);
		assert!(model.sessions[&SessionId::new("web")].reloads.is_empty());
	}

	#[test]
	fn an_event_for_an_unknown_session_asks_for_a_refresh() {
		let mut model = Model::default();
		assert!(model.apply(
			Change::Event {
				session: SessionId::new("nobody"),
				event: snapshot(),
			},
			1,
		));
	}

	#[test]
	fn rows_follow_collapsing_and_search() {
		let mut model = Model::default();
		opened(&mut model, "web", Platform::Web, 1);
		let ids = |model: &Model| {
			model
				.rows()
				.iter()
				.map(|row| node_ref_text(&row.node.id))
				.collect::<Vec<_>>()
		};
		assert_eq!(ids(&model), ["r", "ra", "rb", "rbc"]);
		assert_eq!(model.rows()[3].depth, 2);

		model.toggle(&NodeRef::Web("rb".into()));
		assert_eq!(ids(&model), ["r", "ra", "rb"]);
		assert!(model.rows()[2].collapsed);

		// A search shows matches inside collapsed nodes, with their ancestors.
		model.search = "button".into();
		assert_eq!(ids(&model), ["r", "rb", "rbc"]);
		assert!(model.rows()[2].matched);
		assert!(!model.rows()[0].matched);

		model.search = "hello ra".into();
		assert_eq!(ids(&model), ["r", "ra"]);
		model.search = "gap-3".into();
		assert_eq!(ids(&model), ["r", "rb", "rbc"]);
	}

	#[test]
	fn a_component_name_matches_where_its_output_starts() {
		let mut nodes = tree().nodes;

		for node in &mut nodes[2..] {
			node.component = Some("Toolbar".into());
		}

		let nodes: BTreeMap<&NodeRef, &Node> = nodes.iter().map(|node| (&node.id, node)).collect();
		let found = matched(&nodes, "toolbar");
		let found: Vec<_> = found.into_iter().map(node_ref_text).collect();

		// `rbc` is inside `<Toolbar>` but doesn't start it, so only `rb` and its
		// ancestor match.
		assert_eq!(found, ["r", "rb"]);
	}

	#[test]
	fn picking_selects_and_reveals_the_node() {
		let mut model = Model::default();
		opened(&mut model, "web", Platform::Web, 1);
		model.toggle(&NodeRef::Web("rb".into()));
		model.picking = true;
		let node = NodeRef::Web("rbc".into());
		model.apply(
			Change::Event {
				session: SessionId::new("web"),
				event: Event::Picked {
					node: node.clone(),
					key: MatchKey::new("src/app.rs#rbc"),
				},
			},
			2,
		);
		assert!(!model.picking);
		assert_eq!(model.node().unwrap().kind, "Button");

		assert!(model.collapsed.is_empty());
	}

	#[test]
	fn counterparts_are_the_same_key_in_other_sessions_of_the_app() {
		let mut model = Model::default();
		opened(&mut model, "web", Platform::Web, 1);
		opened(&mut model, "ios", Platform::Ios, 2);
		model.apply(
			Change::Opened {
				info: info("other", "another-app", Platform::Ios, 3),
			},
			3,
		);
		model.apply(
			Change::Event {
				session: SessionId::new("other"),
				event: snapshot(),
			},
			3,
		);
		let node = NodeRef::Web("ra".into());
		let key = model
			.session()
			.unwrap()
			.view
			.node(&node)
			.unwrap()
			.key
			.clone();
		model.select(node, key);

		let counterparts = model.counterparts();
		assert_eq!(counterparts.len(), 1);
		assert_eq!(counterparts[0].session.info.id, SessionId::new("ios"));

		// An earlier load of the same platform is left out once a newer one
		// runs.
		opened(&mut model, "ios-2", Platform::Ios, 4);
		model.show(&SessionId::new("web"));
		let counterparts = model.counterparts();
		assert_eq!(counterparts.len(), 1);
		assert_eq!(counterparts[0].session.info.id, SessionId::new("ios-2"));
		assert!(model.superseded(&model.sessions[&SessionId::new("ios")]));
	}

	#[test]
	fn the_timeline_interleaves_calls_attempts_and_reloads() {
		let mut model = Model::default();
		opened(&mut model, "ios", Platform::Ios, 0);
		let live = model.sessions.get_mut(&SessionId::new("ios")).unwrap();
		live.view.calls.push(CallRecord {
			id: 1,
			plugin: "http".into(),
			method: "fetch".into(),
			started_ms: 30,
			running_ms: Some(31),
			finished_ms: Some(50),
			taken_ms: Some(51),
			completed_late_ms: None,
			status: CallStatus::Ok,
			request_bytes: None,
			response_bytes: None,
			error: None,
		});
		live.view.rpc.push(leptoskit_devtools_protocol::RpcAttempt {
			id: 1,
			function: "clips".into(),
			attempt: 1,
			started_ms: 10,
			finished_ms: None,
			error: None,
		});
		live.reloads.push(20);
		let order: Vec<u64> = model.calls().iter().map(Moment::at).collect();
		assert_eq!(order, [10, 20, 30]);
	}

	#[test]
	fn profiling_and_picking_follow_commands_from_any_front_end() {
		let mut model = Model::default();
		opened(&mut model, "ios", Platform::Ios, 0);
		let session = SessionId::new("ios");
		model.apply(
			Change::Command {
				session: session.clone(),
				command: Command::StartProfiling,
			},
			1,
		);
		model.apply(
			Change::Command {
				session,
				command: Command::Pick { on: true },
			},
			1,
		);
		assert!(model.session().unwrap().profiling);
		assert!(model.picking);
	}

	#[test]
	fn editor_links_resolve_against_the_project_root() {
		let model = Model {
			hub: Some(HubInfo {
				version: "0.1.0".into(),
				root: "/work/app/".into(),
			}),
			..Model::default()
		};
		let source = SourceLocation {
			file: "src/lib.rs".into(),
			line: 4,
			column: 9,
		};
		assert_eq!(
			model.editor_url(&source),
			Some("vscode://file/work/app/src/lib.rs:4:9".to_owned())
		);
		let source = SourceLocation {
			file: "/abs/lib.rs".into(),
			..source
		};
		assert_eq!(
			model.editor_url(&source),
			Some("vscode://file/abs/lib.rs:4:9".to_owned())
		);
	}

	#[test]
	fn climbing_paths_are_never_opened() {
		let model = Model {
			hub: Some(HubInfo {
				version: "0.1.0".into(),
				root: "/work/app/".into(),
			}),
			..Model::default()
		};
		for file in [
			"../secrets.rs",
			"src/../../.ssh/id_rsa",
			"..",
			"/../../etc/passwd",
		] {
			let source = SourceLocation {
				file: file.into(),
				line: 1,
				column: 1,
			};
			assert_eq!(model.editor_url(&source), None, "{file} must not open");
		}
	}

	#[test]
	fn frames_read_cleanly() {
		let frame = Frame {
			x: 0.0,
			y: 12.25,
			width: 320.0,
			height: 44.5,
		};
		assert_eq!(frame_text(&frame), "0, 12.3 · 320 × 44.5");
	}
}
