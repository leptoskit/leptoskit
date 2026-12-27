//! What `leptoskit dev` tells the program that started it.
//!
//! `leptoskit review` runs one `leptoskit dev` for each version of the app,
//! and has to know where each serves it and how each build went. With
//! `--progress`, `dev` prints those as marked lines of JSON between its
//! ordinary output, which stays readable for a log.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde::Serialize;

/// Starts every line that is for a program. The control character keeps an
/// app's own output from being taken for one.
const MARK: &str = "\u{1}leptoskit ";

static ON: AtomicBool = AtomicBool::new(false);

/// One step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub(crate) enum Progress {
	/// The web app answers here.
	Web {
		/// The host and port.
		address: std::net::SocketAddr,
	},
	/// The compiled guests for phones are served here.
	Guests {
		/// The port on this machine.
		port: u16,
		/// What every request has to carry.
		token: String,
		/// The platforms there is a guest for.
		platforms: Vec<String>,
	},
	/// A change is being built.
	Building,
	/// The newest build runs.
	Ready,
	/// The newest build failed.
	Failed {
		/// Why.
		reason: String,
	},
}

/// Turns the lines on for this process.
pub(super) fn turn_on() {
	ON.store(true, Ordering::Relaxed);
}

/// Prints a step, when somebody asked for them.
pub(super) fn say(progress: &Progress) {
	if ON.load(Ordering::Relaxed)
		&& let Ok(json) = serde_json::to_string(progress)
	{
		println!("{MARK}{json}");
	}
}

/// The step a line of output carries, or `None` for ordinary output.
pub(crate) fn read(line: &str) -> Option<Progress> {
	serde_json::from_str(line.trim_end().strip_prefix(MARK)?).ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_marked_lines_are_steps() {
		let step = Progress::Failed {
			reason: "error: two\nlines".into(),
		};
		let line = format!("{MARK}{}", serde_json::to_string(&step).unwrap());
		assert_eq!(line.lines().count(), 1);
		assert_eq!(read(&line), Some(step));
		assert_eq!(read(r#"{"is":"ready"}"#), None);
		assert_eq!(read(&format!("{MARK}not json")), None);
	}
}
