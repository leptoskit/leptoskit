//! The room: one review, live, with everybody looking at it.
//!
//! A room is its log. Every message that was accepted is an [`Entry`], and
//! everything else, such as the stop you are at or the notes still open, is
//! worked out from the log. The computer, a phone, and the agent hold the same
//! room by receiving the same entries, and a restart loses nothing.

use std::collections::BTreeMap;

use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SourceLocation;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

use crate::review::Invalid;
use crate::review::MAX_TEXT;
use crate::review::Review;
use crate::review::Side;
use crate::review::Stop;
use crate::review::at_most;

/// The most entries one room keeps. A review has tens; this only stops a
/// program that repeats itself.
pub const MAX_ENTRIES: usize = 10_000;

/// Who did something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
	/// Whoever made the change and leads the tour.
	Agent,
	/// The person looking at it.
	Reviewer,
	/// The program that runs the review.
	System,
}

/// One thing somebody does in the room.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
	/// Start the tour, or replace it with a better one.
	Plan {
		/// The tour.
		review: Box<Review>,
	},
	/// Go to a stop. Everybody's app opens its screen.
	Go {
		/// The stop's id.
		stop: String,
	},
	/// Switch to a version, on every device that shows one at a time.
	Show {
		/// The version.
		side: Side,
	},
	/// Say something to the room.
	Say {
		/// The words.
		text: String,
	},
	/// Ask for something to change.
	Note {
		/// The words.
		text: String,
		/// The stop it was said at.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		stop: Option<String>,
		/// The element it is about.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		pin: Option<Box<Pin>>,
	},
	/// Answer a note.
	Answer {
		/// The note's number.
		note: u64,
		/// The words.
		text: String,
		/// Whether what it asked for is done.
		#[serde(default)]
		done: bool,
	},
	/// Say whether a stop is good.
	Mark {
		/// The stop's id.
		stop: String,
		/// What you think of it, or nothing to take the mark back.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		verdict: Option<Verdict>,
	},
	/// End the review.
	Decide {
		/// What you think of the whole change.
		verdict: Verdict,
		/// Anything to add.
		#[serde(default, skip_serializing_if = "String::is_empty")]
		text: String,
	},
	/// A version was built, or is being built.
	Build {
		/// The version.
		side: Side,
		/// How it went.
		state: BuildState,
	},
}

/// What a person thinks of a stop, or of the whole change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
	/// It can go in.
	Good,
	/// Something has to change first.
	NeedsWork,
}

/// How a build is going.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum BuildState {
	/// It is being built. The previous build, if there is one, still runs.
	#[default]
	Building,
	/// It runs.
	Ready,
	/// It didn't build. The previous build, if there is one, still runs.
	Failed {
		/// Why.
		reason: String,
	},
	/// It doesn't run any more, since the review was started again.
	Stopped,
}

/// The element a note is about, with what an agent needs to find it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
	/// The version it was picked in.
	pub side: Side,
	/// What it looks like in words, such as `“Save” button`.
	pub label: String,
	/// The element's key in that build.
	pub key: MatchKey,
	/// Its kind, such as `Button`.
	pub kind: String,
	/// The `#[component]` that made it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
	/// The line that made it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<SourceLocation>,
	/// Its classes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub classes: Vec<String>,
	/// The screen it was on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub route: Option<String>,
	/// The platform it was picked on.
	pub platform: Platform,
}

/// One accepted message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
	/// Its number, from one, without gaps.
	pub seq: u64,
	/// When it was said, in milliseconds since the Unix epoch.
	pub at_ms: u64,
	/// Who said it.
	pub by: By,
	/// What was done.
	#[serde(flatten)]
	pub action: Action,
}

/// One version's builds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Build {
	/// How many builds have run. Zero until the first one does.
	pub number: u32,
	/// How the newest one is going.
	pub state: BuildState,
	/// Whether one of them is running now.
	is_running: bool,
}

impl Build {
	/// Whether there is something to look at, even while a newer build is on
	/// its way.
	#[must_use]
	pub const fn runs(&self) -> bool {
		self.is_running
	}
}

/// What a person thought of a stop, and the build they were looking at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
	/// What they thought.
	pub verdict: Verdict,
	/// The build of the after version they had.
	pub build: u32,
}

/// Something the reviewer asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
	/// The number answers use: the entry that asked.
	pub id: u64,
	/// The words.
	pub text: String,
	/// The stop it was said at.
	pub stop: Option<String>,
	/// The element it is about.
	pub pin: Option<Box<Pin>>,
	/// What was answered, oldest first.
	pub answers: Vec<Answer>,
	/// Whether the agent said it is done.
	pub done: bool,
}

/// An answer to a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
	/// Who answered.
	pub by: By,
	/// The words.
	pub text: String,
}

/// How the review ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
	/// What the reviewer thought.
	pub verdict: Verdict,
	/// Anything they added.
	pub text: String,
	/// The build of the after version they had.
	pub build: u32,
}

/// Why something can't be done.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum Refused {
	/// Somebody else has to do it.
	#[error("{0}")]
	NotYours(&'static str),
	/// The tour isn't written yet.
	#[error("there is no tour yet")]
	NoTour,
	/// The stop isn't in the tour.
	#[error("the tour has no stop `{0}`")]
	NoStop(String),
	/// The note doesn't exist.
	#[error("there is no note {0}")]
	NoNote(u64),
	/// The words or the tour can't be used.
	#[error(transparent)]
	Invalid(#[from] Invalid),
	/// The room is full.
	#[error("this review has had {MAX_ENTRIES} messages; start another")]
	Full,
	/// The entry isn't the next one.
	#[error("entry {got} came when {expected} was next")]
	OutOfOrder {
		/// The number that was next.
		expected: u64,
		/// The number that came.
		got: u64,
	},
}

/// A review and everything that happened in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Entry>", into = "Vec<Entry>")]
pub struct Room {
	entries: Vec<Entry>,
	review: Option<Review>,
	stop: Option<String>,
	side: Side,
	before: Build,
	after: Build,
	marks: BTreeMap<String, Mark>,
	notes: Vec<Note>,
	decision: Option<Decision>,
}

impl From<Room> for Vec<Entry> {
	fn from(room: Room) -> Self {
		room.entries
	}
}

impl TryFrom<Vec<Entry>> for Room {
	type Error = Refused;

	fn try_from(entries: Vec<Entry>) -> Result<Self, Refused> {
		let mut room = Self::default();

		for entry in entries {
			room.receive(entry)?;
		}

		Ok(room)
	}
}

impl Room {
	/// Does something, and returns the entry to send to everybody.
	///
	/// # Errors
	///
	/// When `by` isn't the one to do it, or it names something that isn't
	/// there. The room is unchanged.
	pub fn act(&mut self, by: By, at_ms: u64, action: Action) -> Result<&Entry, Refused> {
		if self.entries.len() >= MAX_ENTRIES {
			return Err(Refused::Full);
		}

		let action = self.check(by, action)?;
		let entry = Entry {
			seq: self.next(),
			at_ms,
			by,
			action,
		};
		self.apply(&entry);
		self.entries.push(entry);
		Ok(&self.entries[self.entries.len() - 1])
	}

	/// Adds an entry another copy of this room accepted.
	///
	/// # Errors
	///
	/// When it isn't the next entry: this copy missed some, and has to ask
	/// for the room again.
	pub fn receive(&mut self, entry: Entry) -> Result<(), Refused> {
		if entry.seq != self.next() {
			return Err(Refused::OutOfOrder {
				expected: self.next(),
				got: entry.seq,
			});
		}

		self.apply(&entry);
		self.entries.push(entry);
		Ok(())
	}

	/// Everything that happened, oldest first.
	#[must_use]
	pub fn entries(&self) -> &[Entry] {
		&self.entries
	}

	/// What happened after entry `seq`, oldest first.
	#[must_use]
	pub fn since(&self, seq: u64) -> &[Entry] {
		let from =
			usize::try_from(seq).map_or(self.entries.len(), |seq| seq.min(self.entries.len()));
		&self.entries[from..]
	}

	/// The tour, once there is one.
	#[must_use]
	pub fn review(&self) -> Option<&Review> {
		self.review.as_ref()
	}

	/// The stop everybody is at.
	#[must_use]
	pub fn stop(&self) -> Option<&Stop> {
		self.review.as_ref()?.stop(self.stop.as_deref()?)
	}

	/// The version shown where there is room for one.
	#[must_use]
	pub fn side(&self) -> Side {
		self.side
	}

	/// The builds of one version.
	#[must_use]
	pub fn build(&self, side: Side) -> &Build {
		match side {
			Side::Before => &self.before,
			Side::After => &self.after,
		}
	}

	/// What the reviewer thought of a stop.
	#[must_use]
	pub fn mark(&self, stop: &str) -> Option<Mark> {
		self.marks.get(stop).copied()
	}

	/// Whether the app was built again since the reviewer marked a stop, so
	/// it is worth another look.
	#[must_use]
	pub fn is_stale(&self, mark: Mark) -> bool {
		mark.build < self.after.number
	}

	/// Everything the reviewer asked for, oldest first.
	#[must_use]
	pub fn notes(&self) -> &[Note] {
		&self.notes
	}

	/// What the reviewer asked for that isn't done.
	pub fn open_notes(&self) -> impl Iterator<Item = &Note> {
		self.notes.iter().filter(|note| !note.done)
	}

	/// How the review ended, if it has.
	#[must_use]
	pub fn decision(&self) -> Option<&Decision> {
		self.decision.as_ref()
	}

	/// Whether the reviewer approved the build that runs now. A later build is
	/// a change they haven't seen, so it needs another look.
	#[must_use]
	pub fn is_approved(&self) -> bool {
		self.decision.as_ref().is_some_and(|decision| {
			decision.verdict == Verdict::Good && decision.build == self.after.number
		})
	}

	fn next(&self) -> u64 {
		self.entries.len() as u64 + 1
	}

	/// Checks an action against the room, and makes a tour ready to use.
	fn check(&self, by: By, action: Action) -> Result<Action, Refused> {
		match &action {
			Action::Plan { .. } if by == By::Reviewer => {
				return Err(Refused::NotYours("the agent writes the tour"));
			}
			Action::Build { .. } if by != By::System => {
				return Err(Refused::NotYours(
					"builds are reported by the review itself",
				));
			}
			// An approval has to come from a person, never from whoever made
			// the change.
			Action::Mark { .. } | Action::Decide { .. } | Action::Note { .. }
				if by != By::Reviewer =>
			{
				return Err(Refused::NotYours("only the reviewer decides what is good"));
			}
			Action::Go { stop } | Action::Mark { stop, .. } => self.has_stop(stop)?,
			Action::Note { text, stop, .. } => {
				said(text)?;

				if let Some(stop) = stop {
					self.has_stop(stop)?;
				}
			}
			Action::Answer { note, text, .. } => {
				said(text)?;

				if !self.notes.iter().any(|known| known.id == *note) {
					return Err(Refused::NoNote(*note));
				}
			}
			Action::Say { text } => said(text)?,
			Action::Decide { text, .. } => at_most("the message", text, MAX_TEXT)?,
			Action::Plan { .. } | Action::Build { .. } | Action::Show { .. } => {}
		}

		Ok(match action {
			Action::Plan { review } => Action::Plan {
				review: Box::new(review.prepare()?),
			},
			action => action,
		})
	}

	fn has_stop(&self, stop: &str) -> Result<(), Refused> {
		let review = self.review.as_ref().ok_or(Refused::NoTour)?;
		review
			.stop(stop)
			.map(|_| ())
			.ok_or_else(|| Refused::NoStop(stop.to_owned()))
	}

	fn apply(&mut self, entry: &Entry) {
		match &entry.action {
			Action::Plan { review } => self.plan(review),
			Action::Go { stop } => self.stop = Some(stop.clone()),
			Action::Show { side } => self.side = *side,
			Action::Say { .. } => {}
			Action::Note { text, stop, pin } => self.notes.push(Note {
				id: entry.seq,
				text: text.clone(),
				stop: stop.clone(),
				pin: pin.clone(),
				answers: Vec::new(),
				done: false,
			}),
			Action::Answer { note, text, done } => {
				if let Some(note) = self.notes.iter_mut().find(|known| known.id == *note) {
					note.answers.push(Answer {
						by: entry.by,
						text: text.clone(),
					});
					// A reviewer who writes back wants something more.
					note.done = *done;
				}
			}
			Action::Mark { stop, verdict } => {
				match verdict {
					Some(verdict) => self.marks.insert(
						stop.clone(),
						Mark {
							verdict: *verdict,
							build: self.after.number,
						},
					),
					None => self.marks.remove(stop),
				};
			}
			Action::Decide { verdict, text } => {
				self.decision = Some(Decision {
					verdict: *verdict,
					text: text.clone(),
					build: self.after.number,
				});
			}
			Action::Build { side, state } => {
				let build = match side {
					Side::Before => &mut self.before,
					Side::After => &mut self.after,
				};

				match state {
					BuildState::Ready => {
						build.number += 1;
						build.is_running = true;
					}
					BuildState::Stopped => build.is_running = false,
					BuildState::Building | BuildState::Failed { .. } => {}
				}

				build.state = state.clone();
			}
		}
	}

	/// Takes a new tour, staying at the same stop when it still has it.
	fn plan(&mut self, review: &Review) {
		self.marks.retain(|stop, _| review.stop(stop).is_some());

		if self
			.stop
			.as_ref()
			.is_none_or(|stop| review.stop(stop).is_none())
		{
			self.stop = review.stops.first().map(|stop| stop.id.clone());
		}

		self.review = Some(review.clone());
	}
}

fn said(text: &str) -> Result<(), Invalid> {
	if text.trim().is_empty() {
		return Err(Invalid::Empty {
			what: "the message".into(),
		});
	}

	at_most("the message", text, MAX_TEXT)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn tour(titles: &[&str]) -> Action {
		Action::Plan {
			review: Box::new(Review {
				title: "Pin an article".into(),
				stops: titles
					.iter()
					.map(|title| Stop {
						title: (*title).into(),
						..Stop::default()
					})
					.collect(),
				..Review::default()
			}),
		}
	}

	fn ready(side: Side) -> Action {
		Action::Build {
			side,
			state: BuildState::Ready,
		}
	}

	fn room() -> Room {
		let mut room = Room::default();
		room.act(By::Agent, 1, tour(&["List", "Detail"])).unwrap();
		room.act(By::System, 2, ready(Side::Before)).unwrap();
		room.act(By::System, 3, ready(Side::After)).unwrap();
		room
	}

	fn note(room: &mut Room, text: &str) -> u64 {
		room.act(
			By::Reviewer,
			9,
			Action::Note {
				text: text.into(),
				stop: Some("list".into()),
				pin: None,
			},
		)
		.unwrap()
		.seq
	}

	#[test]
	fn a_review_that_starts_again_runs_nothing_yet() {
		let mut room = room();
		let build = |room: &mut Room, state| {
			room.act(
				By::System,
				9,
				Action::Build {
					side: Side::After,
					state,
				},
			)
			.unwrap();
		};
		let failed = || BuildState::Failed {
			reason: "a type".into(),
		};

		// While it runs, a build that fails leaves the one before.
		build(&mut room, failed());
		assert!(room.build(Side::After).runs());

		build(&mut room, BuildState::Stopped);
		build(&mut room, BuildState::Building);
		assert!(!room.build(Side::After).runs());
		build(&mut room, failed());
		assert!(!room.build(Side::After).runs());
		assert!(room.build(Side::Before).runs());

		// The numbers go on, so a mark still says which build it was for.
		build(&mut room, BuildState::Ready);
		assert!(room.build(Side::After).runs());
		assert_eq!(room.build(Side::After).number, 2);
	}

	#[test]
	fn a_tour_starts_at_its_first_stop() {
		let room = room();
		assert_eq!(room.stop().unwrap().id, "list");
		assert_eq!(room.side(), Side::After);
		assert!(room.build(Side::After).runs());
	}

	#[test]
	fn a_copy_that_receives_every_entry_is_the_same_room() {
		let mut room = room();
		room.act(
			By::Reviewer,
			4,
			Action::Go {
				stop: "detail".into(),
			},
		)
		.unwrap();
		let id = note(&mut room, "Too loud");
		room.act(
			By::Agent,
			5,
			Action::Answer {
				note: id,
				text: "Quieter now".into(),
				done: true,
			},
		)
		.unwrap();

		let json = serde_json::to_string(&room).unwrap();
		assert_eq!(serde_json::from_str::<Room>(&json).unwrap(), room);

		let mut copy = Room::default();
		let missed = copy.receive(room.entries()[1].clone());
		assert_eq!(
			missed,
			Err(Refused::OutOfOrder {
				expected: 1,
				got: 2
			})
		);

		for entry in room.since(0) {
			copy.receive(entry.clone()).unwrap();
		}

		assert_eq!(copy, room);
		assert_eq!(room.since(5).len(), 1);
		assert_eq!(room.since(u64::MAX), []);
	}

	#[test]
	fn only_the_reviewer_approves() {
		let mut room = room();
		let approve = Action::Decide {
			verdict: Verdict::Good,
			text: String::new(),
		};

		for by in [By::Agent, By::System] {
			assert!(matches!(
				room.act(by, 4, approve.clone()),
				Err(Refused::NotYours(_))
			));
			assert!(matches!(
				room.act(
					by,
					4,
					Action::Mark {
						stop: "list".into(),
						verdict: Some(Verdict::Good)
					}
				),
				Err(Refused::NotYours(_))
			));
		}

		assert!(!room.is_approved());
		room.act(By::Reviewer, 5, approve).unwrap();
		assert!(room.is_approved());
	}

	#[test]
	fn a_later_build_needs_another_look() {
		let mut room = room();
		room.act(
			By::Reviewer,
			4,
			Action::Mark {
				stop: "list".into(),
				verdict: Some(Verdict::Good),
			},
		)
		.unwrap();
		room.act(
			By::Reviewer,
			5,
			Action::Decide {
				verdict: Verdict::Good,
				text: String::new(),
			},
		)
		.unwrap();
		assert!(!room.is_stale(room.mark("list").unwrap()));

		room.act(
			By::System,
			6,
			Action::Build {
				side: Side::After,
				state: BuildState::Building,
			},
		)
		.unwrap();
		assert!(room.is_approved(), "nothing new runs yet");

		room.act(By::System, 7, ready(Side::After)).unwrap();
		assert!(!room.is_approved());
		assert!(room.is_stale(room.mark("list").unwrap()));
	}

	#[test]
	fn a_note_is_open_until_it_is_done_and_opens_again_with_a_reply() {
		let mut room = room();
		let id = note(&mut room, "Too loud");
		assert_eq!(room.open_notes().count(), 1);

		room.act(
			By::Agent,
			5,
			Action::Answer {
				note: id,
				text: "Quieter now".into(),
				done: true,
			},
		)
		.unwrap();
		assert_eq!(room.open_notes().count(), 0);

		room.act(
			By::Reviewer,
			6,
			Action::Answer {
				note: id,
				text: "Still loud".into(),
				done: false,
			},
		)
		.unwrap();
		assert_eq!(room.open_notes().next().unwrap().answers.len(), 2);

		assert_eq!(
			room.act(
				By::Agent,
				7,
				Action::Answer {
					note: 1,
					text: "?".into(),
					done: true
				}
			),
			Err(Refused::NoNote(1))
		);
	}

	#[test]
	fn a_better_tour_keeps_the_marks_of_the_stops_it_keeps() {
		let mut room = room();

		for stop in ["list", "detail"] {
			room.act(
				By::Reviewer,
				4,
				Action::Mark {
					stop: stop.into(),
					verdict: Some(Verdict::Good),
				},
			)
			.unwrap();
		}

		room.act(
			By::Reviewer,
			5,
			Action::Go {
				stop: "detail".into(),
			},
		)
		.unwrap();
		room.act(By::Agent, 6, tour(&["Settings", "Detail"]))
			.unwrap();
		assert_eq!(room.stop().unwrap().id, "detail");
		assert_eq!(room.mark("list"), None);
		assert!(room.mark("detail").is_some());

		room.act(By::Agent, 7, tour(&["Settings"])).unwrap();
		assert_eq!(room.stop().unwrap().id, "settings");
	}

	#[test]
	fn what_is_refused_leaves_the_room_alone() {
		let mut room = room();
		let before = room.clone();

		for (by, action) in [
			(By::Reviewer, tour(&["Mine"])),
			(By::Agent, ready(Side::After)),
			(
				By::Agent,
				Action::Go {
					stop: "nowhere".into(),
				},
			),
			(By::Agent, Action::Say { text: "  ".into() }),
			(
				By::Agent,
				Action::Say {
					text: "a".repeat(MAX_TEXT + 1),
				},
			),
			(By::Agent, tour(&[""])),
		] {
			assert!(room.act(by, 4, action).is_err());
		}

		assert_eq!(room, before);
		assert_eq!(
			Room::default().act(
				By::Agent,
				1,
				Action::Go {
					stop: "list".into()
				}
			),
			Err(Refused::NoTour)
		);
	}
}
