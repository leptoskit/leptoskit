//! `leptoskit review --comment`: the review's address and its code on the
//! pull request.
//!
//! It is one comment, written again each time the review starts. It is found
//! by a mark that Markdown doesn't show.

use anyhow::Context as _;
use anyhow::Result;
use leptoskit_review::Change;
use leptoskit_review::Links;

use super::address::Public;
use crate::github;
use crate::github::PullRequest;

/// What the comment starts with.
const MARK: &str = "<!-- leptoskit-review -->";

/// What it says while the review runs, and after.
const RUNNING: &str = "An agent leads you through the change, and what you write goes back to it.";
const STOPPED: &str =
	"**The review isn't running right now.** The links work again once it is started again.";

/// The comment, once it is there.
#[derive(Debug)]
pub(super) struct Posted {
	pub(super) comment: github::Comment,
	body: String,
}

/// The pull request a change is in: the one under review, or the open one of
/// its branch.
pub(super) fn find(change: &Change) -> Result<PullRequest> {
	let repository = change
		.repository
		.clone()
		.context("--comment needs a repository on GitHub")?;

	if let Some(number) = change.pull_request {
		return Ok(PullRequest { repository, number });
	}

	let branch = change
		.branch
		.as_deref()
		.context("--comment needs a branch that has a pull request")?;
	PullRequest::of_branch(repository, branch)
}

/// Refuses to put a link that lets anyone in where anyone can read it.
pub(super) fn check(pull_request: &PullRequest, public: &Public) -> Result<()> {
	anyhow::ensure!(
		public.door.is_some() || pull_request.is_private()?,
		"{} is public, and with a relay of your own, whoever has the link is in. Use LeptosKit \
		 Cloud's relay, which has people sign in, or leave out --comment and send the link \
		 yourself",
		pull_request.repository
	);
	Ok(())
}

/// Writes the comment, over the one that is there.
pub(super) fn write(pull_request: &PullRequest, public: &Public, links: &Links) -> Result<Posted> {
	let body = body(public, links);
	let comment = pull_request.write(MARK, &body)?;
	Ok(Posted { comment, body })
}

impl Posted {
	/// Says that the review doesn't run any more.
	pub(super) fn stop(&self) -> Result<()> {
		self.comment.edit(&self.body.replacen(RUNNING, STOPPED, 1))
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
}
