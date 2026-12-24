//! Follows every running copy of the app: what it shows, where it goes, and
//! what to outline in it.
//!
//! One task owns all of it. It hears from both versions' sessions and from
//! the people in the room, waits until things settle, and then works out
//! everything again from what the sessions last reported.

use std::collections::HashMap;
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
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::Tone;
use leptoskit_devtools_protocol::Tree;
use leptoskit_review::Action;
use leptoskit_review::Ask;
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

struct Follower {
	shared: Arc<Shared>,
	live: Live,
	/// The session that said something last, for each version.
	front: HashMap<Side, SessionId>,
	/// The screen each session was on.
	routes: HashMap<SessionId, String>,
	/// Where we sent a session, and when.
	sent: HashMap<SessionId, Instant>,
	/// What is outlined in each session.
	drawn: HashMap<SessionId, Vec<Annotation>>,
	/// The one difference to point at, instead of all of them.
	pointed_at: Option<usize>,
}

impl Follower {
	fn new(shared: Arc<Shared>) -> Self {
		let live = shared.live();
		Self {
			shared,
			live,
			front: HashMap::new(),
			routes: HashMap::new(),
			sent: HashMap::new(),
			drawn: HashMap::new(),
			pointed_at: None,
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

				if let Event::Picked { node, .. } = event {
					self.picked(side, &session, &node).await;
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
			_ => {}
		}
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
		self.routes.retain(|id, _| is_open(id));
		self.sent.retain(|id, _| is_open(id));
		self.drawn.retain(|id, _| is_open(id));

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
		self.keep_in_step(&states).await;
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
		self.shared.show(&self.live);
	}

	/// Takes the other version along when a person opens a screen in one.
	async fn keep_in_step(&mut self, states: &[(Side, SessionState)]) {
		let mut went = None;

		for (side, state) in states {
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
				went = Some((*side, state.info.hello.platform, route.clone()));
			}
		}

		let Some((from, platform, route)) = went.filter(|_| self.live.in_step) else {
			return;
		};

		for (side, state) in states {
			if *side != from && state.info.hello.platform == platform {
				self.send_to(*side, state, &route).await;
			}
		}
	}

	/// The two copies to compare: the ones used last, on the same platform.
	fn pair<'state>(
		&self,
		states: &'state [(Side, SessionState)],
	) -> Option<(&'state SessionState, &'state SessionState)> {
		let on = |side: Side| {
			let front = self.front.get(&side);
			let mut copies: Vec<&SessionState> = states
				.iter()
				.filter(|(of, state)| *of == side && state.view.tree.is_some())
				.map(|(_, state)| state)
				.collect();
			copies.sort_by_key(|state| {
				(
					Some(&state.info.id) != front,
					std::cmp::Reverse(state.info.connected_at_ms),
				)
			});
			copies
		};
		let before = on(Side::Before);
		on(Side::After).into_iter().find_map(|after| {
			before
				.iter()
				.find(|before| before.info.hello.platform == after.info.hello.platform)
				.map(|before| (*before, after))
		})
	}

	/// What is different, when both versions show the same screen.
	fn screen(&self, states: &[(Side, SessionState)]) -> Option<Screen> {
		let (before, after) = self.pair(states)?;
		let (from, to) = (before.view.route.as_deref(), after.view.route.as_deref());

		if from.map(path) != to.map(path) {
			return None;
		}

		Some(Screen {
			route: after.view.route.clone(),
			differences: compare(before.view.tree.as_ref()?, after.view.tree.as_ref()?),
		})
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
