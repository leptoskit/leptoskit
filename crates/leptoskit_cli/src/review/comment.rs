//! `leptoskit review --comment`: the review's address and its code on the
//! pull request.
//!
//! It is one comment, written again each time the review starts. It is found
//! by a mark that Markdown doesn't show.

use anyhow::Context as _;
use anyhow::Result;
use leptoskit_review::Change;
use leptoskit_review::Links;
use serde::Deserialize;
use serde_json::json;

use super::address::Public;
use super::github::ask;

/// What the comment starts with.
const MARK: &str = "<!-- leptoskit-review -->";

/// What it says while the review runs, and after.
const RUNNING: &str = "An agent leads you through the change, and what you write goes back to it.";
const STOPPED: &str =
	"**The review isn't running right now.** The links work again once it is started again.";

/// How many comments GitHub gives at a time.
const PAGE: usize = 100;

/// The pull request to write on.
#[derive(Debug)]
pub(super) struct Thread {
	/// The repository's `owner/name`.
	repository: String,
	number: u64,
}

/// The comment, once it is there.
#[derive(Debug)]
pub(super) struct Posted {
	/// What GitHub's API calls it.
	path: String,
	/// Where people read it.
	pub(super) url: String,
	body: String,
}

#[derive(Debug, Deserialize)]
struct Comment {
	id: u64,
	html_url: String,
	/// `None` when it is empty.
	body: Option<String>,
}

#[derive(Deserialize)]
struct Numbered {
	number: u64,
}

#[derive(Deserialize)]
struct Repository {
	private: bool,
}

impl Thread {
	/// The pull request a change is in: the one under review, or the open one
	/// of its branch.
	pub(super) fn find(change: &Change) -> Result<Self> {
		let repository = change
			.repository
			.clone()
			.context("--comment needs a repository on GitHub")?;

		if let Some(number) = change.pull_request {
			return Ok(Self { repository, number });
		}

		let branch = change
			.branch
			.as_deref()
			.context("--comment needs a branch that has a pull request")?;
		let owner = repository.split('/').next().unwrap_or_default();
		let query = url::form_urlencoded::Serializer::new(String::new())
			.append_pair("state", "open")
			.append_pair("head", &format!("{owner}:{branch}"))
			.finish();
		let open: Vec<Numbered> = ask("GET", &format!("repos/{repository}/pulls?{query}"), None)
			.context("couldn't ask GitHub for the pull request")?;
		let number = open
			.first()
			.with_context(|| format!("{branch} has no open pull request to comment on"))?
			.number;
		Ok(Self { repository, number })
	}

	/// Refuses to put a link that lets anyone in where anyone can read it.
	pub(super) fn check(&self, public: &Public) -> Result<()> {
		if public.door.is_some() {
			return Ok(());
		}

		let repository: Repository = ask("GET", &format!("repos/{}", self.repository), None)
			.context("couldn't ask GitHub who can read the pull request")?;
		anyhow::ensure!(
			repository.private,
			"{} is public, and with a relay of your own, whoever has the link is in. Use LeptosKit \
			 Cloud's relay, which has people sign in, or leave out --comment and send the link \
			 yourself",
			self.repository
		);
		Ok(())
	}

	/// Writes the comment, over the one that is there.
	pub(super) fn write(&self, public: &Public, links: &Links) -> Result<Posted> {
		let body = body(public, links);
		let content = json!({ "body": body });
		let all = format!("repos/{}/issues/{}/comments", self.repository, self.number);

		for page in 1_u32.. {
			let some: Vec<Comment> =
				ask("GET", &format!("{all}?per_page={PAGE}&page={page}"), None)?;

			for comment in some.iter().filter(|comment| comment.is_ours()) {
				let path = self.path(comment.id);

				// Someone else's can't be written over, so this gets its own.
				if ask::<Comment>("PATCH", &path, Some(&content)).is_ok() {
					return Ok(Posted {
						path,
						url: comment.html_url.clone(),
						body,
					});
				}
			}

			if some.len() < PAGE {
				break;
			}
		}

		let new: Comment = ask("POST", &all, Some(&content))?;
		Ok(Posted {
			path: self.path(new.id),
			url: new.html_url,
			body,
		})
	}

	fn path(&self, comment: u64) -> String {
		format!("repos/{}/issues/comments/{comment}", self.repository)
	}
}

impl Comment {
	fn is_ours(&self) -> bool {
		self.body
			.as_deref()
			.is_some_and(|body| body.starts_with(MARK))
	}
}

impl Posted {
	/// Says that the review doesn't run any more.
	pub(super) fn stop(&self) -> Result<()> {
		let content = json!({ "body": self.body.replacen(RUNNING, STOPPED, 1) });
		ask::<Comment>("PATCH", &self.path, Some(&content)).map(drop)
	}
}

/// The comment. With a door, nothing in it lets anyone in by itself.
fn body(public: &Public, links: &Links) -> String {
	let (guide, before, after, code, who) = if let Some(door) = &public.door {
		let page = &public.page;
		let others = door
			.project()
			.map(|project| format!(", and everyone who may deploy `{project}`"))
			.unwrap_or_default();
		(
			page.clone(),
			format!("{page}/before"),
			format!("{page}/after"),
			Some(format!("{page}/code.svg")),
			format!("Sign in to LeptosKit Cloud to open it. It lets in whoever shares it{others}."),
		)
	} else {
		(
			links.guide.clone(),
			links.before.clone(),
			links.after.clone(),
			None,
			"Whoever has these links can use both versions and comment.".to_owned(),
		)
	};
	let scan = code
		.map(|code| {
			format!(
				"<a href=\"{guide}\"><img src=\"{code}\" width=\"148\" align=\"right\" alt=\"Scan \
				 this with a phone to open the review\"></a>\n\n"
			)
		})
		.unwrap_or_default();
	let native = if links.app.is_some() {
		" On a phone, **Open in the app** there runs the native app."
	} else {
		""
	};
	format!(
		"{MARK}\n{scan}### Try this change\n\n**[Open the guided review]({guide})** on your \
		 computer or your phone. {RUNNING}{native}\n\nOr open one version by itself: \
		 [before]({before}), [after]({after}).\n\n{who}\n"
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::cloud::Door;

	fn public(door: Option<Door>) -> Public {
		Public {
			page: "https://r-a.example.com".into(),
			before: "https://r-a-before.example.com".into(),
			after: "https://r-a-after.example.com".into(),
			door,
		}
	}

	fn links() -> Links {
		let guide = "https://r-a.example.com/r/key".to_owned();
		Links {
			before: format!("{guide}/before"),
			after: format!("{guide}/after"),
			guide,
			..Links::default()
		}
	}

	#[test]
	fn what_everyone_reads_lets_nobody_in() {
		let door = |project| Some(Door::new("https://cloud.example.com".into(), project));
		let shared = body(
			&public(door(Some(("acme".into(), "reader".into())))),
			&links(),
		);
		assert!(!shared.contains("/r/key"), "{shared}");

		for part in [
			"(https://r-a.example.com)",
			"(https://r-a.example.com/before)",
			"(https://r-a.example.com/after)",
			"\"https://r-a.example.com/code.svg\"",
			"everyone who may deploy `acme/reader`.",
			RUNNING,
		] {
			assert!(shared.contains(part), "{part} in {shared}");
		}

		assert!(!shared.contains("Open in the app"), "{shared}");
		let native = Links {
			app: Some("leptoskit://open?url=key".into()),
			..links()
		};
		let shared = body(&public(door(None)), &native);
		assert!(shared.contains("**Open in the app**"), "{shared}");
		assert!(!shared.contains("key"), "{shared}");

		let alone = body(&public(door(None)), &links());
		assert!(alone.contains("It lets in whoever shares it.\n"), "{alone}");
	}

	#[test]
	fn a_relay_that_knows_nobody_needs_the_key() {
		let text = body(&public(None), &links());
		assert!(text.contains("(https://r-a.example.com/r/key)"), "{text}");
		// Its code would have the key in it, and is not on the page.
		assert!(!text.contains("<img"), "{text}");
	}

	#[test]
	fn the_comment_is_found_again() {
		let comment = |body: Option<String>| Comment {
			id: 1,
			html_url: String::new(),
			body,
		};
		assert!(comment(Some(body(&public(None), &links()))).is_ours());
		assert!(!comment(Some(format!("> {MARK}\nWhat is this?"))).is_ours());
		assert!(!comment(None).is_ours());
	}
}
