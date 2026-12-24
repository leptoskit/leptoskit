//! Asking GitHub, as whoever `gh` is signed in as: the person at the
//! computer, or a workflow's own token.

use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

use anyhow::Context as _;
use anyhow::Result;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json;

/// How many comments GitHub gives at a time.
const PAGE: usize = 100;

/// Calls GitHub's REST API, with `body` as JSON.
pub(crate) fn ask<T: DeserializeOwned>(
	method: &str,
	path: &str,
	body: Option<&Value>,
) -> Result<T> {
	let mut command = Command::new("gh");
	command
		.args(["api", "--method", method, path])
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped());

	if body.is_some() {
		command.args(["--input", "-"]).stdin(Stdio::piped());
	}

	let mut child = command
		.spawn()
		.context("the GitHub command line tool, gh, isn't installed: https://cli.github.com")?;

	if let (Some(body), Some(mut input)) = (body, child.stdin.take()) {
		input.write_all(&serde_json::to_vec(body)?)?;
	}

	let output = child.wait_with_output()?;
	anyhow::ensure!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr).trim()
	);
	Ok(serde_json::from_slice(&output.stdout)?)
}

/// What git prints about the project at `root`, without the final line break,
/// when it knows.
pub(crate) fn git(root: &Path, arguments: &[&str]) -> Option<String> {
	let output = crate::git::command(root)
		.args(arguments)
		.stderr(Stdio::null())
		.output()
		.ok()?;
	output.status.success().then(|| {
		String::from_utf8_lossy(&output.stdout)
			.trim_end()
			.to_owned()
	})
}

/// The `owner/name` on GitHub of the repository `root` is in.
pub(crate) fn repository(root: &Path) -> Option<String> {
	named(&git(root, &["remote", "get-url", "origin"])?)
}

/// A repository's `owner/name` on GitHub, from the address it is cloned from.
fn named(url: &str) -> Option<String> {
	let path = url
		.strip_prefix("git@github.com:")
		.or_else(|| url.split_once("github.com/").map(|(_, path)| path))?;
	let path = path.trim_end_matches('/').trim_end_matches(".git");
	(path.split('/').filter(|part| !part.is_empty()).count() == 2).then(|| path.to_owned())
}

/// A pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullRequest {
	/// The repository's `owner/name`.
	pub(crate) repository: String,
	pub(crate) number: u64,
}

/// A comment of ours on a pull request.
#[derive(Clone, Debug)]
pub(crate) struct Comment {
	/// What GitHub's API calls it.
	path: String,
	/// Where people read it.
	pub(crate) url: String,
}

#[derive(Debug, Deserialize)]
struct Written {
	id: u64,
	html_url: String,
	/// `None` when it is empty.
	body: Option<String>,
	/// What its author is to the repository, such as `MEMBER`.
	#[serde(default)]
	author_association: String,
	user: Option<User>,
}

#[derive(Debug, Deserialize)]
struct User {
	login: String,
	/// `User` or `Bot`.
	#[serde(rename = "type", default)]
	kind: String,
}

#[derive(Deserialize)]
struct Numbered {
	number: u64,
}

#[derive(Deserialize)]
struct Repository {
	private: bool,
}

impl PullRequest {
	/// The open pull request of `branch`.
	pub(crate) fn of_branch(repository: String, branch: &str) -> Result<Self> {
		let owner = repository.split('/').next().unwrap_or_default();
		let query = url::form_urlencoded::Serializer::new(String::new())
			.append_pair("state", "open")
			.append_pair("head", &format!("{owner}:{branch}"))
			.finish();
		let open: Vec<Numbered> = ask("GET", &format!("repos/{repository}/pulls?{query}"), None)
			.context("couldn't ask GitHub for the pull request")?;
		let number = open
			.first()
			.with_context(|| format!("{branch} has no open pull request"))?
			.number;
		Ok(Self { repository, number })
	}

	/// Whether only people who were let in can read it.
	pub(crate) fn is_private(&self) -> Result<bool> {
		ask::<Repository>("GET", &format!("repos/{}", self.repository), None)
			.map(|repository| repository.private)
			.context("couldn't ask GitHub who can read the pull request")
	}

	/// Our comment that starts with `mark`, when there is one.
	pub(crate) fn find(&self, mark: &str) -> Result<Option<Comment>> {
		// A workflow's token has no user, and isn't told of one.
		let own = ask::<User>("GET", "user", None).ok().map(|user| user.login);

		for page in 1_u32.. {
			let some: Vec<Written> = ask(
				"GET",
				&format!("{}?per_page={PAGE}&page={page}", self.comments()),
				None,
			)?;

			if let Some(comment) = some
				.iter()
				.find(|comment| comment.is_ours(mark, own.as_deref()))
			{
				return Ok(Some(self.comment(comment)));
			}

			if some.len() < PAGE {
				break;
			}
		}

		Ok(None)
	}

	/// Writes `body`, which starts with `mark`, over our comment that starts
	/// with it, or as a new one.
	pub(crate) fn write(&self, mark: &str, body: &str) -> Result<Comment> {
		// One that can't be written over, such as another person's, stays,
		// and this gets its own.
		if let Some(comment) = self.find(mark)?
			&& comment.edit(body).is_ok()
		{
			return Ok(comment);
		}

		let new = ask("POST", &self.comments(), Some(&json!({ "body": body })))?;
		Ok(self.comment(&new))
	}

	fn comments(&self) -> String {
		format!("repos/{}/issues/{}/comments", self.repository, self.number)
	}

	fn comment(&self, written: &Written) -> Comment {
		Comment {
			path: format!("repos/{}/issues/comments/{}", self.repository, written.id),
			url: written.html_url.clone(),
		}
	}
}

impl Comment {
	/// Replaces what it says.
	pub(crate) fn edit(&self, body: &str) -> Result<()> {
		ask::<Written>("PATCH", &self.path, Some(&json!({ "body": body }))).map(drop)
	}
}

impl Written {
	/// Whether it has the mark, and is from `own`, from someone who can write
	/// to the repository, or from a workflow. Anyone can put the mark in a
	/// comment of theirs, and could change it again after it was written over.
	fn is_ours(&self, mark: &str, own: Option<&str>) -> bool {
		self.body
			.as_deref()
			.is_some_and(|body| body.starts_with(mark))
			&& (matches!(
				self.author_association.as_str(),
				"OWNER" | "MEMBER" | "COLLABORATOR"
			) || self
				.user
				.as_ref()
				.is_some_and(|user| user.kind == "Bot" || own == Some(user.login.as_str())))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn repositories_are_named_from_their_address() {
		for url in [
			"git@github.com:acme/shop.git",
			"https://github.com/acme/shop",
			"https://github.com/acme/shop.git/",
			"https://x-access-token:secret@github.com/acme/shop.git",
		] {
			assert_eq!(named(url).as_deref(), Some("acme/shop"), "{url}");
		}

		assert_eq!(named("http://127.0.0.1:9/git/acme/shop"), None);
	}

	#[test]
	fn a_strangers_comment_is_not_ours() {
		let written = |body: &str, association: &str, kind: &str| {
			serde_json::from_value::<Written>(json!({
				"id": 1,
				"html_url": "https://github.com/acme/shop/pull/1#issuecomment-1",
				"body": body,
				"author_association": association,
				"user": { "login": "sam", "type": kind },
			}))
			.unwrap()
			.is_ours("<!-- mark -->", Some("ana"))
		};
		assert!(written("<!-- mark -->\nHello", "MEMBER", "User"));
		assert!(written("<!-- mark -->\nHello", "NONE", "Bot"));
		assert!(!written("<!-- mark -->\nHello", "CONTRIBUTOR", "User"));
		assert!(!written("Look: <!-- mark -->", "OWNER", "User"));

		// Someone who can't write to the repository still finds their own.
		let own: Written = serde_json::from_value(json!({
			"id": 1,
			"html_url": "",
			"body": "<!-- mark -->",
			"author_association": "NONE",
			"user": { "login": "ana", "type": "User" },
		}))
		.unwrap();
		assert!(own.is_ours("<!-- mark -->", Some("ana")));
		assert!(!own.is_ours("<!-- mark -->", None));
	}
}
