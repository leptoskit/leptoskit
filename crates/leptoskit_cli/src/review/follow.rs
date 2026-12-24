//! Follows every running copy of the app: what it shows, where it goes, and
//! what to outline in it.
//!
//! One task owns all of it. It hears from both versions' sessions and from
//! the people in the room, waits until things settle, and then works out
//! everything again from what the sessions last reported.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_devtools_protocol::Annotation;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Change;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Panel;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::SessionView;
use leptoskit_devtools_protocol::Tone;
use leptoskit_devtools_protocol::Tree;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::BuildState;
use leptoskit_review::By;
use leptoskit_review::Device;
use leptoskit_review::Difference;
use leptoskit_review::Live;
use leptoskit_review::Pin;
use leptoskit_review::Screen;
use leptoskit_review::Side;
use leptoskit_review::Stop;
use leptoskit_review::What;
use leptoskit_review::compare;
use tokio::sync::broadcast;
use tokio::sync::mpsc;

use super::panel;
use super::panel::Doing;
use super::server::Shared;

/// How long things have to be quiet before everything is worked out again.
const SETTLE: Duration = Duration::from_millis(60);

/// The longest a busy app can put that off.
const PATIENCE: Duration = Duration::from_millis(400);

/// How long after we sent an app somewhere its next address is an answer to
/// that, such as a redirect, and not the person going somewhere.
const ANSWERING: Duration = Duration::from_millis(1500);

/// The most elements outlined in one app at a time.
const MAX_OUTLINES: usize = 12;

/// The most screens kept of a phone's versions.
const MAX_REMEMBERED: usize = 64;

/// The longest label on an outline, in characters.
const MAX_LABEL: usize = 64;

/// Something to take in.
enum Heard {
	Ask(Ask),
	Change(Side, Change),
	/// Some changes were missed. What the sessions hold is still right.
	Missed,
}

struct Ears {
	asks: mpsc::UnboundedReceiver<Ask>,
	before: broadcast::Receiver<Change>,
	after: broadcast::Receiver<Change>,
}

impl Ears {
	/// The next thing, or `None` when the review is over.
	async fn next(&mut self) -> Option<Heard> {
		let (side, change) = tokio::select! {
			ask = self.asks.recv() => return ask.map(Heard::Ask),
			change = self.before.recv() => (Side::Before, change),
			change = self.after.recv() => (Side::After, change),
		};

		match change {
			Ok(change) => Some(Heard::Change(side, change)),
			Err(broadcast::error::RecvError::Lagged(_)) => Some(Heard::Missed),
			Err(broadcast::error::RecvError::Closed) => None,
		}
	}
}

/// Follows the apps until the review is over.
pub(super) async fn follow(shared: Arc<Shared>, asks: mpsc::UnboundedReceiver<Ask>) {
	let mut ears = Ears {
		asks,
		before: shared.served(Side::Before).sessions.subscribe(),
		after: shared.served(Side::After).sessions.subscribe(),
	};
	let mut follower = Follower::new(shared);

	while let Some(heard) = ears.next().await {
		if !follower.hear(heard).await {
			continue;
		}

		let deadline = Instant::now() + PATIENCE;

		while Instant::now() < deadline
			&& let Ok(heard) = tokio::time::timeout(SETTLE, ears.next()).await
		{
			let Some(heard) = heard else { return };
			follower.hear(heard).await;
		}

		follower.update().await;
	}
}

/// What somebody is in the middle of in a phone's panel.
struct Hand {
	session: SessionId,
	doing: Doing,
	/// Why the last button didn't do what it says.
	problem: Option<String>,
}

struct Follower {
	shared: Arc<Shared>,
	live: Live,
	/// The session that said something last, for each version.
	front: HashMap<Side, SessionId>,
	/// The sessions that were open the last time.
	arrived: HashSet<SessionId>,
	/// The screen each session was on.
	routes: HashMap<SessionId, String>,
	/// Where we sent a session, and when.
	sent: HashMap<SessionId, Instant>,
	/// What is outlined in each session.
	drawn: HashMap<SessionId, Vec<Annotation>>,
	/// What each phone's panel says.
	panels: HashMap<SessionId, Panel>,
	/// Who is in the middle of something in one.
	hand: Option<Hand>,
	/// The one difference to point at, instead of all of them.
	pointed_at: Option<usize>,
	/// A phone runs one version at a time, so its screens are compared with
	/// what they looked like when it ran the other one.
	remembered: HashMap<(Side, Platform, String), Tree>,
	/// The screen a phone was on, to return to when it switches versions.
	left_on: HashMap<Platform, String>,
}

impl Follower {
	fn new(shared: Arc<Shared>) -> Self {
		let live = shared.live();
		Self {
			shared,
			live,
			front: HashMap::new(),
			arrived: HashSet::new(),
			routes: HashMap::new(),
			sent: HashMap::new(),
			drawn: HashMap::new(),
			panels: HashMap::new(),
			hand: None,
			pointed_at: None,
			remembered: HashMap::new(),
			left_on: HashMap::new(),
		}
	}

	/// Takes something in, and says whether it can change what is going on.
	async fn hear(&mut self, heard: Heard) -> bool {
		match heard {
			// Our own commands come back this way.
			Heard::Change(_, Change::Command { .. }) => false,
			Heard::Missed | Heard::Change(_, Change::Opened { .. } | Change::Closed { .. }) => true,
			Heard::Change(side, Change::Event { session, event }) => {
				self.front.insert(side, session.clone());

				match event {
					Event::Picked { node, .. } => self.picked(side, &session, &node).await,
					Event::Pressed { button, text } => self.pressed(session, &button, &text).await,
					_ => {}
				}

				true
			}
			Heard::Ask(ask) => {
				self.asked(ask).await;
				true
			}
		}
	}

	async fn asked(&mut self, ask: Ask) {
		match ask {
			Ask::Act { action } => self.acted(action).await,
			Ask::Point { on } => {
				self.live.pointing = on;
				self.live.picked = None;
				self.tell_all(&Command::Pick { on }).await;
			}
			Ask::Unpick => self.unpick().await,
			Ask::Outline { on } => {
				self.live.outline = on;
				self.pointed_at = None;
			}
			Ask::InStep { on } => self.live.in_step = on,
			Ask::PointAt { difference } => self.pointed_at = difference,
		}
	}

	async fn acted(&mut self, action: Action) {
		match action {
			Action::Go { .. } | Action::Plan { .. } => {
				self.pointed_at = None;
				let route = self
					.shared
					.room()
					.stop()
					.and_then(|stop| stop.route.clone());

				if let Some(route) = route {
					for (side, state) in self.states().await {
						self.send_to(side, &state, &route).await;
					}
				}
			}
			// The element has done its work.
			Action::Note { .. } => self.unpick().await,
			// What a phone showed was another build's.
			Action::Build {
				side,
				state: BuildState::Ready,
			} => self.remembered.retain(|(of, ..), _| *of != side),
			_ => {}
		}
	}

	/// Does what a button of a phone's panel says.
	async fn pressed(&mut self, session: SessionId, button: &str, text: &str) {
		let was = self.doing(&session);
		let (doing, asks, missing) = {
			let room = self.shared.room();
			let picked = self.live.picked.as_ref();
			let (doing, asks) = panel::press(&room, picked, was, button, text);
			(doing, asks, panel::missing(&room, button, text))
		};
		let mut problem = missing.map(str::to_owned);

		if problem.is_none() {
			for ask in asks {
				match ask {
					Ask::Act { action } => {
						if let Err(refused) = self.shared.act(By::Reviewer, action) {
							problem = Some(format!("That didn't work: {refused}."));
						}
					}
					ask => self.asked(ask).await,
				}
			}
		}

		// What didn't work can be tried again.
		self.hand = if problem.is_some() { was } else { doing }.map(|doing| Hand {
			session,
			doing,
			problem,
		});
	}

	/// What somebody is in the middle of in one phone's panel.
	fn doing(&self, session: &SessionId) -> Option<Doing> {
		self.hand
			.as_ref()
			.filter(|hand| hand.session == *session)
			.map(|hand| hand.doing)
	}

	async fn picked(&mut self, side: Side, session: &SessionId, node: &NodeRef) {
		let Some(state) = self.shared.served(side).sessions.read(session).await else {
			return;
		};
		self.live.pointing = false;
		self.live.picked = pin(side, &state, node);
		// The others still wait for a tap.
		self.tell_all(&Command::Pick { on: false }).await;
	}

	async fn unpick(&mut self) {
		if self.live.picked.take().is_some() {
			self.tell_all(&Command::Highlight {
				key: MatchKey::new(""),
			})
			.await;
		}
	}

	async fn tell_all(&self, command: &Command) {
		for (side, state) in self.states().await {
			self.tell(side, &state.info.id, command.clone()).await;
		}
	}

	async fn tell(&self, side: Side, session: &SessionId, command: Command) {
		self.shared
			.served(side)
			.sessions
			.send(session, command)
			.await;
	}

	/// Every running copy, and what it last reported.
	async fn states(&self) -> Vec<(Side, SessionState)> {
		let mut states = Vec::new();

		for side in Side::ALL {
			let sessions = &self.shared.served(side).sessions;

			for info in sessions.list().await {
				if let Some(state) = sessions.read(&info.id).await {
					states.push((side, state));
				}
			}
		}

		states
	}

	/// Opens a screen in one app, unless it is there already.
	async fn send_to(&mut self, side: Side, state: &SessionState, route: &str) {
		if state.info.hello.has(Capability::Navigation)
			&& state.view.route.as_deref() != Some(route)
		{
			self.sent.insert(state.info.id.clone(), Instant::now());
			self.tell(
				side,
				&state.info.id,
				Command::Navigate {
					href: route.to_owned(),
				},
			)
			.await;
		}
	}

	/// Works out everything again.
	async fn update(&mut self) {
		let states = self.states().await;
		let is_open = |id: &SessionId| states.iter().any(|(_, state)| state.info.id == *id);
		self.front.retain(|_, id| is_open(id));
		let arrived: Vec<SessionId> = states
			.iter()
			.map(|(_, state)| &state.info.id)
			.filter(|id| !self.arrived.contains(*id))
			.cloned()
			.collect();
		self.arrived.retain(is_open);
		self.routes.retain(|id, _| is_open(id));
		self.sent.retain(|id, _| is_open(id));
		self.drawn.retain(|id, _| is_open(id));
		self.panels.retain(|id, _| is_open(id));

		if self
			.hand
			.as_ref()
			.is_some_and(|hand| !is_open(&hand.session))
		{
			self.hand = None;
		}

		self.live.devices = states
			.iter()
			.map(|(side, state)| Device {
				session: state.info.id.clone(),
				side: *side,
				platform: state.info.hello.platform,
				name: state.info.hello.device.clone(),
				route: state.view.route.clone(),
				navigates: state.info.hello.has(Capability::Navigation),
			})
			.collect();
		self.welcome(&states, &arrived).await;
		self.keep_in_step(&states).await;
		self.remember(&states);
		self.live.screen = self.screen(&states);

		if self
			.live
			.screen
			.as_ref()
			.zip(self.pointed_at)
			.is_none_or(|(screen, at)| at >= screen.differences.len())
		{
			self.pointed_at = None;
		}

		self.outline(&states).await;
		self.guide(&states).await;
		self.shared.show(&self.live);
	}

	/// Opens the right screen in a phone that just started a version: the one
	/// it was on in the other version, or the stop's. The page does the same
	/// for the copies in its frames.
	async fn welcome(&mut self, states: &[(Side, SessionState)], arrived: &[SessionId]) {
		self.arrived.extend(arrived.iter().cloned());

		for (side, state) in states {
			let platform = state.info.hello.platform;

			if platform == Platform::Web || !arrived.contains(&state.info.id) {
				continue;
			}

			let left_on = self.left_on.get(&platform).cloned();
			let route = left_on.or_else(|| self.shared.room().stop()?.route.clone());

			if let Some(route) = route {
				self.send_to(*side, state, &route).await;
			}
		}
	}

	/// Keeps what phones show, for when they switch versions.
	fn remember(&mut self, states: &[(Side, SessionState)]) {
		for (side, state) in states {
			let platform = state.info.hello.platform;
			let (Some(tree), Some(route)) = (&state.view.tree, &state.view.route) else {
				continue;
			};
			let is_answer = self
				.sent
				.get(&state.info.id)
				.is_some_and(|sent| sent.elapsed() < ANSWERING);

			if platform == Platform::Web {
				continue;
			}

			// A version that just started is on its way to the screen.
			if !is_answer {
				self.left_on.insert(platform, route.clone());
			}

			if self.remembered.len() >= MAX_REMEMBERED {
				self.remembered.clear();
			}

			self.remembered
				.insert((*side, platform, path(route).to_owned()), tree.clone());
		}
	}

	/// Takes the others along when a person opens a screen in one copy.
	async fn keep_in_step(&mut self, states: &[(Side, SessionState)]) {
		let mut went = None;

		for (_, state) in states {
			let Some(route) = &state.view.route else {
				continue;
			};
			let id = &state.info.id;
			let was = self.routes.insert(id.clone(), route.clone());
			let is_answer = self
				.sent
				.get(id)
				.is_some_and(|sent| sent.elapsed() < ANSWERING);

			// The first screen an app reports is where it opened, not
			// somewhere a person went.
			if was.is_some_and(|was| was != *route) && !is_answer {
				went = Some((id.clone(), route.clone()));
			}
		}

		let Some((from, route)) = went.filter(|_| self.live.in_step) else {
			return;
		};

		for (side, state) in states {
			if state.info.id != from {
				self.send_to(*side, state, &route).await;
			}
		}
	}

	/// What is different, when both versions show the same screen: in the two
	/// copies used last on one platform, or in a phone and what it showed
	/// when it ran the other version.
	fn screen(&self, states: &[(Side, SessionState)]) -> Option<Screen> {
		let mut copies: Vec<&(Side, SessionState)> = states
			.iter()
			.filter(|(_, state)| state.view.tree.is_some())
			.collect();
		copies.sort_by_key(|(side, state)| {
			(
				self.front.get(side) != Some(&state.info.id),
				std::cmp::Reverse(state.info.connected_at_ms),
			)
		});
		copies
			.iter()
			.filter(|(side, _)| *side == Side::After)
			.find_map(|(_, after)| {
				let platform = after.info.hello.platform;
				copies
					.iter()
					.find(|(side, before)| {
						*side == Side::Before && before.info.hello.platform == platform
					})
					.map(|(_, before)| difference(&before.view, &after.view))
			})
			.or_else(|| {
				copies.iter().find_map(|(side, state)| {
					let route = state.view.route.as_deref()?;
					let other = self.remembered.get(&(
						side.other(),
						state.info.hello.platform,
						path(route).to_owned(),
					))?;
					let shown = state.view.tree.as_ref()?;
					let (before, after) = match side {
						Side::Before => (shown, other),
						Side::After => (other, shown),
					};
					Some(Some(Screen {
						route: Some(route.to_owned()),
						differences: compare(before, after),
					}))
				})
			})
			.flatten()
	}

	/// Has every phone say where the review is.
	async fn guide(&mut self, states: &[(Side, SessionState)]) {
		for (side, state) in states {
			let id = &state.info.id;

			if !state.info.hello.has(Capability::Panel) {
				continue;
			}

			let hand = self.hand.as_ref().filter(|hand| hand.session == *id);
			let panel = panel::panel(
				&self.shared.room(),
				&self.live,
				hand.map(|hand| hand.doing),
				hand.and_then(|hand| hand.problem.as_deref()),
			);

			if self.panels.get(id) != Some(&panel) {
				let command = Command::Panel {
					panel: Some(panel.clone()),
				};
				self.tell(*side, id, command).await;
				self.panels.insert(id.clone(), panel);
			}
		}
	}

	/// Outlines what to look at in every copy.
	async fn outline(&mut self, states: &[(Side, SessionState)]) {
		let stop = self.shared.room().stop().cloned();

		for (side, state) in states {
			let Some(tree) = &state.view.tree else {
				continue;
			};
			let is_here = |route: Option<&str>| {
				route.is_none() || route.map(path) == state.view.route.as_deref().map(path)
			};
			let differences = self
				.live
				.screen
				.as_ref()
				.filter(|screen| self.live.outline && is_here(screen.route.as_deref()))
				.map_or(&[][..], |screen| &screen.differences);
			let stop = stop.as_ref().filter(|stop| is_here(stop.route.as_deref()));
			let wanted = outlines(*side, tree, stop, differences, self.pointed_at);
			let id = &state.info.id;

			if self.drawn.get(id).map_or(&[][..], Vec::as_slice) == wanted {
				continue;
			}

			let command = if state.info.hello.has(Capability::Annotations) {
				Command::Annotate {
					annotations: wanted.clone(),
				}
			} else {
				// An app that shows one outline gets the most important one.
				Command::Highlight {
					key: wanted
						.first()
						.map_or_else(|| MatchKey::new(""), |first| first.key.clone()),
				}
			};
			self.tell(*side, id, command).await;
			self.drawn.insert(id.clone(), wanted);
		}
	}
}

/// What is different between two copies, when they show the same screen.
fn difference(before: &SessionView, after: &SessionView) -> Option<Screen> {
	let (from, to) = (before.route.as_deref(), after.route.as_deref());

	if from.map(path) != to.map(path) {
		return None;
	}

	Some(Screen {
		route: after.route.clone(),
		differences: compare(before.tree.as_ref()?, after.tree.as_ref()?),
	})
}

/// The part of an address that names the screen.
fn path(route: &str) -> &str {
	let path = route.split(['?', '#']).next().unwrap_or(route);
	let path = path.trim_end_matches('/');
	if path.is_empty() { "/" } else { path }
}

/// What to outline in one copy: what the stop points at first, then what is
/// different.
fn outlines(
	side: Side,
	tree: &Tree,
	stop: Option<&Stop>,
	differences: &[Difference],
	pointed_at: Option<usize>,
) -> Vec<Annotation> {
	let mut different = differences
		.iter()
		.enumerate()
		.filter_map(|(index, difference)| {
			let spot = match side {
				Side::Before => &difference.before,
				Side::After => &difference.after,
			}
			.as_ref()?;
			Some((
				index,
				Annotation {
					key: spot.key.clone(),
					label: said(difference, side, pointed_at == Some(index)),
					tone: match difference.what {
						What::Added => Tone::Added,
						What::Removed => Tone::Removed,
						What::Changed | What::Moved => Tone::Changed,
					},
				},
			))
		});

	if let Some(at) = pointed_at {
		return different
			.find(|(index, _)| *index == at)
			.map(|(_, annotation)| Annotation {
				tone: Tone::Look,
				..annotation
			})
			.into_iter()
			.collect();
	}

	let mut outlines: Vec<Annotation> = stop
		.into_iter()
		.flat_map(|stop| &stop.look_at)
		.filter_map(|target| target.find(tree))
		.map(|node| Annotation {
			key: node.key.clone(),
			label: "Look here".to_owned(),
			tone: Tone::Look,
		})
		.collect();

	for (_, annotation) in different {
		match outlines
			.iter_mut()
			.find(|drawn| drawn.key == annotation.key)
		{
			// What changed says more than that something did.
			Some(drawn) => drawn.label = annotation.label,
			None => outlines.push(annotation),
		}
	}

	outlines.truncate(MAX_OUTLINES);
	outlines
}

/// A difference in a few words, or in all of them when it is the only one
/// outlined.
fn said(difference: &Difference, side: Side, in_full: bool) -> String {
	let text = match (difference.what, side) {
		(What::Added, _) => "New".to_owned(),
		(What::Removed, _) => "Gone after".to_owned(),
		(What::Moved, _) => "Moved".to_owned(),
		(What::Changed, _) if in_full => values(&difference.details, side),
		(What::Changed, Side::Before) => "Changes".to_owned(),
		(What::Changed, Side::After) => format!("Changed {}", properties(&difference.details)),
	};

	if text.chars().count() <= MAX_LABEL {
		return text.trim_end().to_owned();
	}

	let start: String = text.chars().take(MAX_LABEL - 1).collect();
	format!("{start}…")
}

/// What changed without the values: `text, background, corners`.
fn properties(details: &[String]) -> String {
	details
		.iter()
		.filter_map(|detail| detail.split_once(':'))
		.map(|(property, _)| property)
		.collect::<Vec<_>>()
		.join(", ")
}

/// What one version has where the other has something else:
/// `text “Save”, background green-600`.
fn values(details: &[String], side: Side) -> String {
	details
		.iter()
		.filter_map(|detail| {
			let (property, values) = detail.split_once(": ")?;
			let (before, after) = values.split_once(" → ")?;
			let value = match side {
				Side::Before => before,
				Side::After => after,
			};
			Some(format!("{property} {value}"))
		})
		.collect::<Vec<_>>()
		.join(", ")
}

/// A picked element, with what an agent needs to find it.
fn pin(side: Side, state: &SessionState, node: &NodeRef) -> Option<Pin> {
	let tree = state.view.tree.as_ref()?;
	let node = tree.nodes.iter().find(|known| known.id == *node)?;
	Some(Pin {
		side,
		label: compare::label(node, tree),
		key: node.key.clone(),
		kind: node.kind.clone(),
		component: node.component.clone(),
		source: node.source.clone(),
		classes: leptoskit_review::words::own(&node.classes)
			.cloned()
			.collect(),
		route: state.view.route.clone(),
		platform: state.info.hello.platform,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_change_is_told_shortly_and_in_full_by_what_each_version_has() {
		let change = Difference {
			what: What::Changed,
			label: "“Save” button".into(),
			details: vec![
				"text: “Go” → “Save”".into(),
				"background on hover: none → green-600".into(),
			],
			before: None,
			after: None,
			count: 1,
		};
		assert_eq!(said(&change, Side::Before, false), "Changes");
		assert_eq!(
			said(&change, Side::After, false),
			"Changed text, background on hover"
		);
		assert_eq!(
			said(&change, Side::Before, true),
			"text “Go”, background on hover none"
		);
		assert_eq!(
			said(&change, Side::After, true),
			"text “Save”, background on hover green-600"
		);
	}

	#[test]
	fn a_screen_is_the_path_of_an_address() {
		assert_eq!(path("/settings/?tab=1"), "/settings");
		assert_eq!(path("/#top"), "/");
	}
}
