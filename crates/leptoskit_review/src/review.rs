//! What a review says: the change, and the stops of its tour.

use std::collections::BTreeSet;
use std::fmt;

use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::Tree;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

/// The most stops one tour has.
pub const MAX_STOPS: usize = 50;

/// The longest title, in characters.
pub const MAX_TITLE: usize = 200;

/// The longest piece of writing, in characters.
pub const MAX_TEXT: usize = 4_000;

/// Which version of the app somebody is using.
#[derive(
	Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
	/// The app without the change.
	Before,
	/// The app with the change.
	#[default]
	After,
}

impl Side {
	/// Both sides, in the order they are shown.
	pub const ALL: [Self; 2] = [Self::Before, Self::After];

	/// The name used in addresses and files.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Before => "before",
			Self::After => "after",
		}
	}

	/// The other version.
	#[must_use]
	pub const fn other(self) -> Self {
		match self {
			Self::Before => Self::After,
			Self::After => Self::Before,
		}
	}
}

impl fmt::Display for Side {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(self.name())
	}
}

/// The change under review, as version control knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
	/// The repository, such as `acme/app`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repository: Option<String>,
	/// The pull request's number.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub pull_request: Option<u64>,
	/// Where the pull request can be read.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
	/// The branch with the change.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub branch: Option<String>,
	/// The commit the before version is built from.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub base: String,
	/// The commit the after version is built from.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub head: String,
	/// The files that differ, relative to the repository.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub files: Vec<String>,
}

/// A tour of a change: what it is, and where to look.
///
/// It is written by whoever made the change, usually an agent, and read from
/// a TOML or JSON file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Review {
	/// What the change does, in one line.
	pub title: String,
	/// Why, and anything worth knowing before you start.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub summary: String,
	/// The change itself. The command that runs the review fills it in.
	pub change: Change,
	/// The places to look, in order.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub stops: Vec<Stop>,
}

/// One place to look at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stop {
	/// The name other messages use. It is made from the title when left out,
	/// and stays the same when a tour is revised, so marks stay with their
	/// stop.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub id: String,
	/// What this stop shows.
	pub title: String,
	/// What changed here, and why.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub changed: String,
	/// What to do, one action per line.
	#[serde(rename = "try", skip_serializing_if = "Vec::is_empty")]
	pub tries: Vec<String>,
	/// The screen to open, such as `/settings`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub route: Option<String>,
	/// The elements to point at.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub look_at: Vec<Target>,
	/// Pictures and videos, for what can't be tried here.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub media: Vec<Media>,
}

/// An element, described by what is known about it. Every field given has to
/// match.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Target {
	/// Text the element shows.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
	/// The `#[component]` that made it.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
	/// Its kind, such as `Button`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub kind: Option<String>,
}

/// A picture or video of one side.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Media {
	/// Where the file is, relative to the tour.
	pub file: String,
	/// What it shows.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub caption: String,
	/// Which version it shows.
	pub side: Side,
}

/// Why a tour can't be used.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum Invalid {
	/// Something needs words.
	#[error("{what} is empty")]
	Empty {
		/// The part that is empty.
		what: String,
	},
	/// Something is too long to read.
	#[error("{what} is longer than {limit} characters")]
	TooLong {
		/// The part that is too long.
		what: String,
		/// How long it can be.
		limit: usize,
	},
	/// The tour goes on for too long.
	#[error("a tour has at most {MAX_STOPS} stops, and this one has {0}")]
	TooManyStops(usize),
	/// Two stops share an id.
	#[error("two stops are named `{0}`; give one of them another `id`")]
	SameId(String),
	/// A route that isn't a path in the app.
	#[error("`{0}` isn't a screen in the app; a route starts with one `/`, such as `/settings`")]
	Route(String),
	/// A file outside the tour's directory.
	#[error("`{0}` has to be a file beside the tour, or in a folder there")]
	File(String),
	/// A target that would match every element.
	#[error("`{0}` has a `look_at` that names nothing; give it a `text`, `component`, or `kind`")]
	Target(String),
}

impl Review {
	/// Checks the tour, and gives every stop its id.
	///
	/// # Errors
	///
	/// When a part is missing, too long, or points outside the app.
	pub fn prepare(mut self) -> Result<Self, Invalid> {
		words("the title", &self.title, MAX_TITLE)?;
		at_most("the summary", &self.summary, MAX_TEXT)?;

		if self.stops.len() > MAX_STOPS {
			return Err(Invalid::TooManyStops(self.stops.len()));
		}

		let mut ids = BTreeSet::new();

		for (index, stop) in self.stops.iter_mut().enumerate() {
			stop.prepare(index)?;

			if !ids.insert(stop.id.clone()) {
				return Err(Invalid::SameId(stop.id.clone()));
			}
		}

		Ok(self)
	}

	/// The stop named `id`.
	#[must_use]
	pub fn stop(&self, id: &str) -> Option<&Stop> {
		self.stops.iter().find(|stop| stop.id == id)
	}

	/// Where the stop named `id` comes in the tour, from zero.
	#[must_use]
	pub fn position(&self, id: &str) -> Option<usize> {
		self.stops.iter().position(|stop| stop.id == id)
	}
}

impl Stop {
	fn prepare(&mut self, index: usize) -> Result<(), Invalid> {
		let name = format!("stop {}", index + 1);
		words(&format!("the title of {name}"), &self.title, MAX_TITLE)?;
		at_most(&format!("what changed at {name}"), &self.changed, MAX_TEXT)?;

		for step in &self.tries {
			words(&format!("a step of {name}"), step, MAX_TEXT)?;
		}

		if self.id.trim().is_empty() {
			self.id = slug(&self.title).unwrap_or_else(|| format!("stop-{}", index + 1));
		}

		if let Some(route) = &self.route
			&& !is_route(route)
		{
			return Err(Invalid::Route(route.clone()));
		}

		if self.look_at.iter().any(Target::is_empty) {
			return Err(Invalid::Target(self.title.clone()));
		}

		for media in &self.media {
			if !is_beside(&media.file) {
				return Err(Invalid::File(media.file.clone()));
			}
		}

		Ok(())
	}
}

impl Target {
	/// Whether the target names nothing.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		[&self.text, &self.component, &self.kind]
			.into_iter()
			.all(|part| part.as_deref().is_none_or(|part| part.trim().is_empty()))
	}

	/// Whether `node` is what the target describes. Text matches when the
	/// node shows it anywhere, whatever the case.
	#[must_use]
	pub fn matches(&self, node: &Node) -> bool {
		let text = self.text.as_deref().is_none_or(|wanted| {
			node.text
				.as_deref()
				.is_some_and(|text| contains(text, wanted))
		});
		let component = self
			.component
			.as_deref()
			.is_none_or(|wanted| node.component.as_deref() == Some(wanted));
		let kind = self
			.kind
			.as_deref()
			.is_none_or(|wanted| node.kind.eq_ignore_ascii_case(wanted));
		text && component && kind
	}

	/// The first element in `tree` the target describes. An exact text wins
	/// over one that only contains it.
	#[must_use]
	pub fn find<'tree>(&self, tree: &'tree Tree) -> Option<&'tree Node> {
		if self.is_empty() {
			return None;
		}

		let exact = |node: &&Node| {
			self.text.is_some()
				&& node.text.as_deref().map(str::trim) == self.text.as_deref().map(str::trim)
		};
		let mut found = tree.nodes.iter().filter(|node| self.matches(node));
		let first = found.clone().next();
		found.find(exact).or(first)
	}
}

fn contains(text: &str, wanted: &str) -> bool {
	text.to_lowercase()
		.contains(wanted.trim().to_lowercase().as_str())
}

/// Whether `route` stays in the app: one leading slash, since `//host` is
/// another site.
fn is_route(route: &str) -> bool {
	route.starts_with('/')
		&& !route.starts_with("//")
		&& !route.contains('\\')
		&& !route.chars().any(char::is_control)
}

/// Whether `file` is relative and never climbs out of its directory.
fn is_beside(file: &str) -> bool {
	!file.is_empty()
		&& !file.starts_with('/')
		&& !file.contains(['\\', ':', '\0'])
		&& file
			.split('/')
			.all(|part| !part.is_empty() && part != "." && part != "..")
}

fn words(what: &str, text: &str, limit: usize) -> Result<(), Invalid> {
	if text.trim().is_empty() {
		return Err(Invalid::Empty { what: what.into() });
	}

	at_most(what, text, limit)
}

pub(crate) fn at_most(what: &str, text: &str, limit: usize) -> Result<(), Invalid> {
	if text.chars().count() > limit {
		return Err(Invalid::TooLong {
			what: what.into(),
			limit,
		});
	}

	Ok(())
}

/// A short name for an address: lowercase words joined by hyphens.
fn slug(title: &str) -> Option<String> {
	let mut slug = String::new();

	for part in title
		.split(|character: char| !character.is_ascii_alphanumeric())
		.filter(|part| !part.is_empty())
	{
		if slug.len() + part.len() > 48 {
			break;
		}

		if !slug.is_empty() {
			slug.push('-');
		}

		slug.push_str(&part.to_ascii_lowercase());
	}

	(!slug.is_empty()).then_some(slug)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::testing::button;
	use crate::testing::text;
	use crate::testing::tree;
	use crate::testing::view;

	fn review(stops: Vec<Stop>) -> Review {
		Review {
			title: "Pin an article".into(),
			stops,
			..Review::default()
		}
	}

	fn stop(title: &str) -> Stop {
		Stop {
			title: title.into(),
			..Stop::default()
		}
	}

	#[test]
	fn stops_are_named_after_their_titles() {
		let review = review(vec![stop("Pin it, from the list!"), stop("日本語")])
			.prepare()
			.unwrap();
		assert_eq!(review.stops[0].id, "pin-it-from-the-list");
		assert_eq!(review.stops[1].id, "stop-2");
		assert_eq!(review.position("stop-2"), Some(1));
	}

	#[test]
	fn two_stops_cannot_share_a_name() {
		assert_eq!(
			review(vec![stop("Pin"), stop("pin")]).prepare(),
			Err(Invalid::SameId("pin".into()))
		);
	}

	#[test]
	fn a_route_stays_in_the_app() {
		for route in [
			"//evil.example",
			"https://evil.example",
			"settings",
			"/\\evil",
		] {
			let mut stop = stop("Pin");
			stop.route = Some(route.into());
			assert_eq!(
				review(vec![stop]).prepare(),
				Err(Invalid::Route(route.into()))
			);
		}

		let mut stop = stop("Pin");
		stop.route = Some("/reading?sort=new".into());
		assert!(review(vec![stop]).prepare().is_ok());
	}

	#[test]
	fn media_stays_beside_the_tour() {
		for file in ["../secret.png", "/etc/passwd", "a/../../b", "C:\\x.png", ""] {
			let mut stop = stop("Pin");
			stop.media = vec![Media {
				file: file.into(),
				..Media::default()
			}];
			assert_eq!(
				review(vec![stop]).prepare(),
				Err(Invalid::File(file.into()))
			);
		}
	}

	#[test]
	fn a_target_finds_the_element_that_says_exactly_that_first() {
		let tree = tree(view(vec![
			text("Save as a copy"),
			button("Save"),
			button("Cancel"),
		]));
		let target = Target {
			text: Some("save".into()),
			..Target::default()
		};
		assert_eq!(
			target.find(&tree).unwrap().text.as_deref(),
			Some("Save as a copy")
		);

		let target = Target {
			text: Some("Save".into()),
			..Target::default()
		};
		assert_eq!(target.find(&tree).unwrap().text.as_deref(), Some("Save"));

		assert_eq!(Target::default().find(&tree), None);
	}
}
