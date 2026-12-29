//! Naming a file in the panel that a Mac's app opens to save one.
//!
//! Its "Save As" field takes only a name. A `/` typed there opens another field
//! over the panel, for a folder, and that a moment later: the letters after the
//! `/` go into the name until it is there.

use std::time::Duration;
use std::time::Instant;

use super::Error;
use super::ExecutionContext;
use super::refs::Found;
use super::refs::POLL;
use super::snapshot::SnapshotOptions;
use super::snapshot::SnapshotResult;

/// The panel's field for the name, and the one for a folder.
const NAME: &str = "saveAsNameTextField";
const FOLDER: &str = "PathTextField";

/// How long the field for a folder takes to open or to close.
const PATIENCE: Duration = Duration::from_secs(3);

/// How often it is asked for. A panel that has just closed it doesn't listen.
const TRIES: usize = 2;

/// The folder and the name in a path, if `text` is one that starts at the top
/// or at home.
fn split(text: &str) -> Option<(&str, &str)> {
	let slash = text.rfind('/')?;
	let is_path = text.starts_with('/') || text.starts_with("~/");
	is_path.then(|| text.split_at(slash + 1))
}

fn has(screen: &SnapshotResult, id: &str) -> bool {
	screen
		.shown
		.iter()
		.any(|entry| entry.id.as_deref() == Some(id))
}

impl ExecutionContext {
	/// Goes to the folder of a path that is meant for the "Save As" field, and
	/// types the name into it. Returns what it did, or nothing if this is another
	/// field or no path.
	pub(super) fn name_file(&mut self, found: &Found, text: &str) -> Result<Option<String>, Error> {
		if found.entry().id.as_deref() != Some(NAME) {
			return Ok(None);
		}

		let is_covered = has(
			&self.read_tree(&SnapshotOptions::default(), false)?.0,
			FOLDER,
		);
		let (folder, name) = match split(text) {
			Some(parts) => parts,
			None if is_covered => {
				return Err(Error::Configuration(
					"the panel's field for a folder is open over this one and takes what is typed. \
					 `enter` goes to the folder in it, and `escape` closes it"
						.to_owned(),
				));
			}
			None => return Ok(None),
		};

		let mut field = None;

		for attempt in 0..TRIES {
			if attempt > 0 || !is_covered {
				self.press_key("cmd+shift+g")?;
			}

			field = Found::with_id(&self.wait_for_folder_field(true)?, FOLDER);

			if field.is_some() {
				break;
			}
		}

		let field = field.ok_or_else(|| {
			Error::Timeout(
				"the panel didn't open its field for a folder. Choose the folder in the panel, and \
				 enter the name alone"
					.to_owned(),
			)
		})?;
		self.type_over(&field, folder)?;
		self.press_key("enter")?;

		let screen = self.wait_for_folder_field(false)?;

		if has(&screen, FOLDER) {
			self.press_key("escape")?;
			self.wait_for_folder_field(false)?;

			return Err(Error::Configuration(format!(
				"there is no folder {folder:?} on this Mac, so nothing was typed"
			)));
		}

		if name.is_empty() {
			return Ok(Some(format!("went to the folder {folder:?}")));
		}

		// The panel may have changed its size for the folder.
		let found = Found::with_id(&screen, NAME).ok_or_else(|| {
			Error::Timeout("the panel closed when it went to the folder".to_owned())
		})?;
		self.touch(&found)?;
		self.type_over(&found, name)?;

		Ok(Some(format!(
			"{}: the name {name:?}, after going to the folder {folder:?}",
			found.words("typed into")
		)))
	}

	/// The screen once the field for a folder is there or gone, or as it is when
	/// that takes too long.
	fn wait_for_folder_field(&mut self, open: bool) -> Result<SnapshotResult, Error> {
		let start = Instant::now();

		loop {
			let (screen, _) = self.read_tree(&SnapshotOptions::default(), false)?;

			if has(&screen, FOLDER) == open || start.elapsed() >= PATIENCE {
				return Ok(screen);
			}

			std::thread::sleep(POLL);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_path_from_the_top_or_from_home_has_a_folder() {
		assert_eq!(split("/Users/ada/list"), Some(("/Users/ada/", "list")));
		assert_eq!(split("~/list.txt"), Some(("~/", "list.txt")));
		assert_eq!(split("/tmp/"), Some(("/tmp/", "")));
		assert_eq!(split("list"), None);
		assert_eq!(split("and/or"), None);
		assert_eq!(split("~list"), None);
	}
}
