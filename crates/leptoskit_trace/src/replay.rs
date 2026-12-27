//! Pure replay outcome and tree snapshot types.

use serde::Deserialize;
use serde::Serialize;

use crate::Outcome;

/// Result of replaying a [`Trace`](crate::Trace) against a guest module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum ReplayOutcome {
	/// Replay reproduced the trace's failure at the recorded step.
	Reproduced {
		/// Tape step where the failure occurred.
		step: u64,
		/// The reproduced failure outcome (including guest panic info when available).
		outcome: Outcome,
	},
	/// Replay stopped matching the recorded tape or observations.
	Diverged {
		/// Tape step where divergence was detected.
		step: u64,
		/// What the trace expected at this point.
		expected: String,
		/// What the replayed guest actually produced.
		found: String,
	},
	/// The tape finished cleanly without reproducing the recorded failure
	/// (or replay stopped early at a caller-requested `--until` step).
	NotReproduced,
}

/// Viewport-space frame of a committed element in a [`TreeSnapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreeFrame {
	/// Left edge in layout units.
	pub x: f32,
	/// Top edge in layout units.
	pub y: f32,
	/// Width in layout units.
	pub width: f32,
	/// Height in layout units.
	pub height: f32,
}

/// Plain description of one committed element, available without `devtools`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TreeNode {
	/// Surface node id.
	pub id: u64,
	/// Guest wire id, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub wire_id: Option<i64>,
	/// Native widget kind name (for example `View`, `Text`, `Button`).
	pub kind: String,
	/// Active class list, when present.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub classes: Vec<String>,
	/// Displayed text content, when present.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
	/// Accessibility label or input placeholder, when present.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
	/// Source location (`file:line:column`) where the node was created, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<String>,
	/// Component name whose body created the node, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
	/// Computed layout frame, when available.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub frame: Option<TreeFrame>,
	/// Ordered child nodes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub children: Vec<Self>,
}

/// Plain snapshot of the committed element tree at a replay step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TreeSnapshot {
	/// Root node of the committed tree, or `None` if nothing has committed yet.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub root: Option<TreeNode>,
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::GuestPanic;

	#[test]
	fn replay_outcomes_round_trip_through_json() {
		let outcomes = [
			ReplayOutcome::Reproduced {
				step: 16,
				outcome: Outcome::Trap {
					step: 16,
					message: "unreachable".to_owned(),
					panic: Some(GuestPanic {
						message: "boom".to_owned(),
						location: None,
					}),
				},
			},
			ReplayOutcome::Diverged {
				step: 3,
				expected: "commit 1".to_owned(),
				found: "commit 2".to_owned(),
			},
			ReplayOutcome::NotReproduced,
		];

		for outcome in outcomes {
			let json = serde_json::to_string(&outcome).unwrap();
			assert_eq!(
				serde_json::from_str::<ReplayOutcome>(&json).unwrap(),
				outcome
			);
		}
	}
}
