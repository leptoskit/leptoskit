//! Where the tour comes from: a file the agent wrote, or the change itself.

use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_review::Change;
use leptoskit_review::Review;
use leptoskit_review::Stop;

use super::checkout::Versions;

/// Reads a tour written as TOML or JSON.
pub(super) fn read(file: &Path) -> Result<Review> {
	let text = std::fs::read_to_string(file)
		.with_context(|| format!("couldn't read the tour at {}", file.display()))?;
	parse(&text).with_context(|| format!("{} isn't a tour", file.display()))
}

/// Reads a tour from text: JSON when it starts like an object, TOML
/// otherwise.
pub(super) fn parse(text: &str) -> Result<Review> {
	let review: Review = if text.trim_start().starts_with('{') {
		serde_json::from_str(text)?
	} else {
		toml::from_str(text)?
	};
	Ok(review.prepare()?)
}

/// A pull request, as GitHub describes it.
#[derive(Debug, Default, serde::Deserialize)]
pub(super) struct PullRequest {
	#[serde(default)]
	pub(super) title: String,
	/// `None` when nobody wrote a description.
	body: Option<String>,
}

impl PullRequest {
	/// Asks GitHub about the pull request a review is of, as the person `gh`
	/// is signed in as.
	pub(super) fn read(change: &Change) -> Result<Self> {
		let (Some(repository), Some(number)) = (&change.repository, change.pull_request) else {
			anyhow::bail!("its repository isn't on GitHub");
		};
		let output = std::process::Command::new("gh")
			.args(["api", &format!("repos/{repository}/pulls/{number}")])
			.output()
			.context("the GitHub command line tool, gh, isn't installed: https://cli.github.com")?;
		anyhow::ensure!(
			output.status.success(),
			"{}",
			String::from_utf8_lossy(&output.stderr).trim()
		);
		Ok(serde_json::from_slice(&output.stdout)?)
	}

	/// The tour in its description, when there is one.
	pub(super) fn tour(&self) -> Result<Option<Review>> {
		self.body
			.as_deref()
			.and_then(block)
			.map(|text| {
				parse(&text).context("the tour in the pull request's description isn't one")
			})
			.transpose()
	}
}

/// What marks the code block that holds a tour, after its language.
const MARK: &str = "leptoskit-review";

/// The text of the first code block marked as a tour, in a description
/// written as Markdown.
fn block(description: &str) -> Option<String> {
	let mut lines = description.lines();
	let fence = lines.find_map(|line| {
		let line = line.trim_start();
		let ticks = line.len() - line.trim_start_matches('`').len();
		(ticks >= 3
			&& line
				.split_whitespace()
				.any(|word| word.trim_matches('`') == MARK))
		.then(|| &line[..ticks])
	})?;
	let text: Vec<&str> = lines.take_while(|line| line.trim() != fence).collect();
	Some(text.join("\n"))
}

/// Fills in the change, which the person or agent who wrote the tour doesn't
/// have to repeat.
pub(super) fn about(mut review: Review, change: &Change) -> Review {
	review.change = change.clone();
	review
}

/// A tour made from the change alone: one stop for each screen whose file
/// changed, so there is something to walk through before anybody writes one.
pub(super) fn from_change(config: &LeptoskitConfig, versions: &Versions) -> Review {
	let mut stops: Vec<Stop> = screens(config, versions)
		.into_iter()
		.map(|route| Stop {
			title: if route == "/" {
				"The first screen".into()
			} else {
				format!("The {route} screen")
			},
			changed: "Its file changed. The list of what is different comes from the running \
			          apps."
				.into(),
			route: Some(route),
			..Stop::default()
		})
		.take(leptoskit_review::review::MAX_STOPS)
		.collect();

	if stops.is_empty() {
		stops.push(Stop {
			title: "Look around".into(),
			changed: "No single screen's file changed, so the difference can be anywhere.".into(),
			..Stop::default()
		});
	}

	let title = match (versions.subject.trim(), &versions.change.branch) {
		("", Some(branch)) => format!("What changed in {branch}"),
		("", None) => "What changed".to_owned(),
		(subject, _) => subject.to_owned(),
	};
	let review = Review {
		title: title
			.chars()
			.take(leptoskit_review::review::MAX_TITLE)
			.collect(),
		summary: "Nobody wrote a tour for this change, so this one is made from the files that \
		          changed."
			.into(),
		change: versions.change.clone(),
		stops,
	};
	// Titles made here are never empty or too long.
	review.clone().prepare().unwrap_or(review)
}

/// The screens whose route files are among the changed files, when the app
/// keeps its screens in files.
fn screens(config: &LeptoskitConfig, versions: &Versions) -> Vec<String> {
	let Some(dir) = config
		.plugins
		.iter()
		.find(|plugin| plugin.name == "router")
		.and_then(|plugin| plugin.options.get("dir"))
		.and_then(|dir| dir.as_str())
	else {
		return Vec::new();
	};
	// A table with a problem in it fails the build, which says so.
	let Ok(table) = leptoskit_router_codegen::generate(&versions.after.join(dir)) else {
		return Vec::new();
	};
	let inside = format!("{}/", dir.trim_matches('/'));
	table
		.routes
		.iter()
		.filter(|route| route.kind == leptoskit_router_codegen::RouteKind::Page)
		.filter(|route| {
			let file = format!("{inside}{}", route.file);
			versions.change.files.iter().any(|changed| {
				changed
					.strip_suffix(&file)
					.is_some_and(|before| before.is_empty() || before.ends_with('/'))
			})
		})
		.filter_map(|route| address(&route.pattern))
		.collect()
}

/// An address the pattern matches, or `None` when it needs a value, since
/// nobody knows one that exists.
fn address(pattern: &str) -> Option<String> {
	let mut address = String::new();

	for part in pattern.split('/').filter(|part| !part.is_empty()) {
		if part.starts_with([':', '*']) {
			if part.ends_with('?') {
				continue;
			}

			return None;
		}

		address.push('/');
		address.push_str(part);
	}

	Some(if address.is_empty() {
		"/".into()
	} else {
		address
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tour_reads_the_same_from_toml_and_json() {
		let toml = parse(
			r#"
title = "Pin an article"

[[stops]]
title = "Pin from the list"
changed = "Every row has a pin."
try = ["Tap the pin", "Reload the page"]
route = "/reading"
look_at = [{ text = "Pin", kind = "Button" }]
"#,
		)
		.unwrap();
		let json = parse(
			r#"{"title": "Pin an article", "stops": [{
				"title": "Pin from the list",
				"changed": "Every row has a pin.",
				"try": ["Tap the pin", "Reload the page"],
				"route": "/reading",
				"look_at": [{"text": "Pin", "kind": "Button"}]
			}]}"#,
		)
		.unwrap();
		assert_eq!(toml, json);
		assert_eq!(toml.stops[0].id, "pin-from-the-list");
	}

	#[test]
	fn a_pull_request_s_description_can_hold_the_tour() {
		let description = "Pins articles.\r\n\r\n```sh\r\ncargo test\r\n```\r\n\r\n\
		                   ```toml leptoskit-review\r\ntitle = \"Pin an article\"\r\n\r\n\
		                   [[stops]]\r\ntitle = \"The list\"\r\n```\r\n\r\nThanks!";
		let about = |body: Option<&str>| PullRequest {
			title: "Pins".into(),
			body: body.map(str::to_owned),
		};
		let tour = about(Some(description)).tour().unwrap().unwrap();
		assert_eq!(tour.title, "Pin an article");
		assert_eq!(tour.stops[0].title, "The list");

		assert_eq!(about(None).tour().unwrap(), None);
		assert_eq!(about(Some("```toml\nname = 1\n```")).tour().unwrap(), None);

		let broken = about(Some("````toml leptoskit-review\ntitel = 1\n````"));
		let error = broken.tour().unwrap_err();
		assert!(format!("{error:#}").contains("titel"), "{error:#}");
	}

	#[test]
	fn a_misspelled_field_is_named() {
		let error = parse("title = \"Pin\"\nstop = []\n").unwrap_err();
		assert!(format!("{error:#}").contains("stop"), "{error:#}");
	}

	#[test]
	fn a_pattern_without_values_is_an_address() {
		for (pattern, expected) in [
			("/", Some("/")),
			("/reading", Some("/reading")),
			("/:lang?/about", Some("/about")),
			("/clips/:id", None),
			("/help/*topic", None),
		] {
			assert_eq!(address(pattern).as_deref(), expected, "{pattern}");
		}
	}

	#[test]
	fn a_change_without_a_tour_stops_at_every_screen_it_touched() {
		let dir = tempfile::tempdir().unwrap();
		let routes = dir.path().join("src/routes");
		std::fs::create_dir_all(&routes).unwrap();

		for file in ["index.rs", "reading.rs", "settings.rs"] {
			std::fs::write(routes.join(file), "pub fn page() {}").unwrap();
		}

		let config: LeptoskitConfig = LeptoskitConfig::from_toml(
			"[app]\nname = \"shop\"\n[[plugins]]\nname = \"router\"\noptions = { dir = \
			 \"src/routes\" }\n",
			dir.path(),
		)
		.unwrap();
		let mut versions = Versions {
			before: dir.path().into(),
			after: dir.path().into(),
			change: Change {
				files: vec![
					"apps/shop/src/routes/reading.rs".into(),
					"apps/shop/src/routes/index.rs".into(),
					"docs/other_src/routes/settings.rs".into(),
				],
				..Change::default()
			},
			subject: "Pin an article".into(),
		};
		let review = from_change(&config, &versions);
		assert_eq!(review.title, "Pin an article");
		let mut routes: Vec<_> = review
			.stops
			.iter()
			.filter_map(|stop| stop.route.as_deref())
			.collect();
		routes.sort_unstable();
		assert_eq!(routes, ["/", "/reading"]);
		assert!(review.stops.iter().all(|stop| !stop.id.is_empty()));

		versions.change.files = vec!["apps/shop/src/style.rs".into()];
		assert_eq!(from_change(&config, &versions).stops.len(), 1);
	}
}
