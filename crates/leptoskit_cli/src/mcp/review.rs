//! The review tools: an agent's side of a guided review, `lk review`.
//!
//! A person uses the app before and after a change and says what should be
//! different. The agent writes the tour they follow, sees where they are, and
//! answers. The tools talk to the review that runs for the project the server
//! was started in, which `.leptoskit/review.json` names.

use std::path::Path;

use leptoskit_review::Action;
use leptoskit_review::Review;
use leptoskit_review::Side;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::review::client::Client;

/// The tools' names, so the server routes them here.
pub(super) const NAMES: &[&str] = &["review_status", "review_wait", "review_act", "review_plan"];

/// How long `review_wait` waits when the caller doesn't say. Clients give up
/// on a tool that takes much longer.
const WAIT: u64 = 45;

/// What the server lists.
pub(super) fn tools() -> Vec<Value> {
	vec![
		json!({
			"name": "review_status",
			"description": "Where the guided review that `leptoskit review` runs stands: both \
				builds, the stop and screen the reviewer is at, what looks different there, what \
				they asked for that isn't done, and their verdict.",
			"inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
		}),
		json!({
			"name": "review_wait",
			"description": "Waits until the reviewer does something: comments on an element, \
				marks a stop, or decides. Each comment names the element, the line of code that \
				made it, and its classes. Returns nothing new when the time is up; call it again \
				with the entry it names to go on waiting.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"after": {
						"type": "integer",
						"minimum": 0,
						"description": "The last entry you know about, as the other review tools \
							print it.",
					},
					"seconds": {"type": "integer", "minimum": 0, "maximum": 600, "default": WAIT},
					"every_step": {
						"type": "boolean",
						"description": "Also return when the reviewer goes to another stop or \
							version.",
					},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "review_act",
			"description": "Does one thing in the review. `say` speaks to the reviewer, `go` \
				takes them to a stop, `show` switches them to one version, and `answer` answers a \
				comment. Set `done` once the change they asked for is in the code: the review \
				builds it and shows it to them.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"do": {"type": "string", "enum": ["say", "go", "show", "answer"]},
					"text": {"type": "string", "description": "The words, for `say` and `answer`."},
					"stop": {"type": "string", "description": "The stop's id, for `go`."},
					"side": {"type": "string", "enum": ["before", "after"], "description": "For `show`."},
					"note": {"type": "integer", "description": "The comment's number, for `answer`."},
					"done": {"type": "boolean", "description": "For `answer`."},
				},
				"required": ["do"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "review_plan",
			"description": "Writes the tour the reviewer follows, or replaces it. Say what \
				changed and why in plain words, one stop for each thing worth looking at, in the \
				order that makes the change easiest to understand. Marks stay with stops that keep \
				their id.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"title": {"type": "string", "description": "What the change does, in one line."},
					"summary": {
						"type": "string",
						"description": "Why, and anything worth knowing before starting.",
					},
					"stops": {
						"type": "array",
						"items": {
							"type": "object",
							"properties": {
								"id": {"type": "string", "description": "Made from the title when left out."},
								"title": {"type": "string"},
								"changed": {"type": "string", "description": "What changed here, and why."},
								"try": {
									"type": "array",
									"items": {"type": "string"},
									"description": "What to do, one action each.",
								},
								"route": {
									"type": "string",
									"description": "The screen to open, such as `/settings`. Both \
										versions go there.",
								},
								"look_at": {
									"type": "array",
									"description": "Elements to outline. Every field given has to match.",
									"items": {
										"type": "object",
										"properties": {
											"text": {"type": "string"},
											"component": {"type": "string"},
											"kind": {"type": "string", "description": "Such as `Button`."},
										},
										"additionalProperties": false,
									},
								},
								"media": {
									"type": "array",
									"description": "Pictures and videos, for what can't be tried here.",
									"items": {
										"type": "object",
										"properties": {
											"file": {
												"type": "string",
												"description": "Relative to the project.",
											},
											"caption": {"type": "string"},
											"side": {"type": "string", "enum": ["before", "after"]},
										},
										"required": ["file"],
										"additionalProperties": false,
									},
								},
							},
							"required": ["title"],
							"additionalProperties": false,
						},
					},
				},
				"required": ["title", "stops"],
				"additionalProperties": false,
			},
		}),
	]
}

/// Runs one of the tools for the project the server was started in.
pub(super) fn call(name: &str, arguments: &Value) -> Value {
	let root = std::env::current_dir().unwrap_or_default();

	match run(&root, name, arguments) {
		Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
		Err(error) => json!({"content": [{"type": "text", "text": error}], "isError": true}),
	}
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Wait {
	after: u64,
	seconds: Option<u64>,
	every_step: bool,
}

/// What `review_act` takes: the actions an agent has, and no others.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Act {
	Say {
		text: String,
	},
	Go {
		stop: String,
	},
	Show {
		side: Side,
	},
	Answer {
		note: u64,
		text: String,
		#[serde(default)]
		done: bool,
	},
}

impl From<Act> for Action {
	fn from(act: Act) -> Self {
		match act {
			Act::Say { text } => Self::Say { text },
			Act::Go { stop } => Self::Go { stop },
			Act::Show { side } => Self::Show { side },
			Act::Answer { note, text, done } => Self::Answer { note, text, done },
		}
	}
}

fn run(root: &Path, name: &str, arguments: &Value) -> Result<String, String> {
	let review = Client::find(root)?;

	match name {
		"review_status" => review.status(),
		"review_wait" => {
			let wait: Wait = read(arguments)?;
			review.wait(wait.after, wait.seconds.unwrap_or(WAIT), wait.every_step)
		}
		"review_act" => {
			let act: Act = read(arguments)?;
			review.act(&act.into())
		}
		"review_plan" => {
			let plan: Review = read(arguments)?;
			let text = serde_json::to_string(&plan).map_err(|error| error.to_string())?;
			review.plan(&text, Some(root))
		}
		other => Err(format!("unknown tool {other:?}")),
	}
}

/// Reads a tool's arguments, or says what is wrong with them.
fn read<T: serde::de::DeserializeOwned>(arguments: &Value) -> Result<T, String> {
	let arguments = if arguments.is_null() {
		json!({})
	} else {
		arguments.clone()
	};
	serde_json::from_value(arguments).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_listed_tools_are_the_ones_routed_here() {
		let tools = tools();
		let names: Vec<&str> = tools
			.iter()
			.map(|tool| tool["name"].as_str().unwrap())
			.collect();
		assert_eq!(names, NAMES);
	}

	#[test]
	fn the_agent_can_do_its_own_part_and_not_the_reviewers() {
		let act = |arguments: Value| read::<Act>(&arguments).map(Action::from);
		assert_eq!(
			act(json!({"do": "answer", "note": 4, "text": "It is blue.", "done": true})).unwrap(),
			Action::Answer {
				note: 4,
				text: "It is blue.".into(),
				done: true
			}
		);
		assert_eq!(
			act(json!({"do": "show", "side": "before"})).unwrap(),
			Action::Show { side: Side::Before }
		);
		assert!(act(json!({"do": "decide", "verdict": "good"})).is_err());
	}

	#[test]
	fn a_tour_in_the_schema_s_words_is_read() {
		let plan: Review = read(&json!({
			"title": "Pin an article",
			"stops": [{
				"title": "The list",
				"try": ["Tap the pin"],
				"route": "/reading",
				"look_at": [{"text": "Pin", "kind": "Button"}],
				"media": [{"file": "shots/pin.png", "side": "after"}],
			}],
		}))
		.unwrap();
		assert_eq!(plan.stops[0].tries, ["Tap the pin"]);
		assert!(read::<Review>(&json!({"title": "Pin", "steps": []})).is_err());
	}

	#[test]
	fn without_a_review_every_tool_says_how_to_start_one() {
		let project = tempfile::tempdir().unwrap();

		for name in NAMES {
			let error = run(project.path(), name, &json!({})).unwrap_err();
			assert!(error.contains("lk review"), "{name}: {error}");
		}
	}
}
