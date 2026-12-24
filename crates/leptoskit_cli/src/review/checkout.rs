//! The two versions of the project on disk.
//!
//! The after version is the project as it is, with the edits not committed
//! yet, so it follows an agent that is still working. The before version is
//! the commit the change started from, checked out as a git worktree in
//! `.leptoskit/review/before`. It stays there between reviews, so only what
//! differs is built again.

use std::path::Path;
use std::path::PathBuf;
use std::process::Output;

use anyhow::Context;
use anyhow::Result;
use leptoskit_review::Change;

/// The branches a change usually starts from, first match first.
const TRUNKS: &[&str] = &[
	"origin/HEAD",
	"origin/main",
	"origin/master",
	"main",
	"master",
];

/// Where the versions of the project are, and what is between them.
#[derive(Debug)]
pub(super) struct Versions {
	/// The project without the change.
	pub(super) before: PathBuf,
	/// The project with it.
	pub(super) after: PathBuf,
	/// The change.
	pub(super) change: Change,
	/// What the change is called, for a review that has no tour: the newest
	/// commit's subject, or the pull request's title.
	pub(super) subject: String,
}

/// Prepares both versions of the project at `root`: the working tree against
/// `base`, or against where the branch left the trunk. With a pull request,
/// its newest commit is checked out beside the project and takes the place of
/// the working tree.
pub(super) fn prepare(
	root: &Path,
	base: Option<&str>,
	pull_request: Option<u64>,
) -> Result<Versions> {
	let top = PathBuf::from(
		read(root, &["rev-parse", "--show-toplevel"])
			.context("a review compares two versions, so the project has to be in git")?,
	);
	// Paths are compared in one form: git resolves symlinks, and a project
	// found from the working directory may not be.
	let inside = root
		.canonicalize()?
		.strip_prefix(top.canonicalize()?)
		.context("the project is outside its own repository")?
		.to_path_buf();
	let kept = root.join(".leptoskit/review");

	let head = match pull_request {
		Some(number) => {
			fetch(root, number)?;
			read(root, &["rev-parse", &kept_ref(number)])?
		}
		None => read(root, &["rev-parse", "HEAD"]).context("the repository has no commits yet")?,
	};
	let base = start_of_change(root, base, &head)?;
	let is_edited = pull_request.is_none()
		&& !read(root, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty();
	anyhow::ensure!(
		base != head || is_edited,
		"nothing changed since {}: commit or edit something, or name an older commit with --base",
		short(&base)
	);

	let before = checkout(root, &kept.join("before"), &base)?;
	let after = match pull_request {
		Some(_) => checkout(root, &kept.join("after"), &head)?.join(&inside),
		None => root.to_path_buf(),
	};
	let before = before.join(&inside);
	anyhow::ensure!(
		before.join(leptoskit_config::CONFIG_FILE).is_file(),
		"the project didn't exist at {}, so there is nothing to compare with; name a later commit \
		 with --base",
		short(&base)
	);

	let files = read(
		root,
		&["diff", "--name-only", &base, &diff_end(pull_request, &head)],
	)
	.map(|files| files.lines().map(str::to_owned).collect())
	.unwrap_or_default();
	let repository = read(root, &["remote", "get-url", "origin"])
		.ok()
		.and_then(|url| repository(&url));
	let url = repository
		.as_ref()
		.zip(pull_request)
		.map(|(repository, number)| format!("https://github.com/{repository}/pull/{number}"));

	let is_committed = head != base;

	Ok(Versions {
		before,
		after,
		change: Change {
			branch: branch(root, pull_request),
			repository,
			pull_request,
			url,
			base,
			head: head.clone(),
			files,
		},
		// Before anything is committed, the newest commit is about
		// something else.
		subject: if is_committed {
			read(root, &["log", "-1", "--format=%s", &head]).unwrap_or_default()
		} else {
			String::new()
		},
	})
}

/// What `git diff` compares the base with. Nothing means the working tree.
fn diff_end(pull_request: Option<u64>, head: &str) -> String {
	pull_request.map_or_else(|| "--".to_owned(), |_| head.to_owned())
}

fn branch(root: &Path, pull_request: Option<u64>) -> Option<String> {
	if pull_request.is_some() {
		return None;
	}

	read(root, &["branch", "--show-current"])
		.ok()
		.filter(|branch| !branch.is_empty())
}

/// The commit the change started from.
fn start_of_change(root: &Path, base: Option<&str>, head: &str) -> Result<String> {
	if let Some(base) = base {
		let base = commit(root, base).with_context(|| format!("git knows no commit `{base}`"))?;
		// A branch moves on after a change starts. Comparing with its newest
		// commit would show other people's work as removed.
		return Ok(read(root, &["merge-base", &base, head]).unwrap_or(base));
	}

	let trunk = TRUNKS
		.iter()
		.find_map(|trunk| commit(root, trunk).ok())
		.context(
			"couldn't tell what the change started from; name a branch or commit with --base",
		)?;
	read(root, &["merge-base", &trunk, head])
		.context("this branch shares no commit with the main one; name a commit with --base")
}

fn commit(root: &Path, name: &str) -> Result<String> {
	anyhow::ensure!(!name.starts_with('-'), "`{name}` isn't a commit");
	read(
		root,
		&[
			"rev-parse",
			"--verify",
			"--quiet",
			&format!("{name}^{{commit}}"),
		],
	)
}

fn kept_ref(number: u64) -> String {
	format!("refs/leptoskit/review/{number}")
}

/// Fetches a pull request's newest commit, without touching any branch.
fn fetch(root: &Path, number: u64) -> Result<()> {
	read(
		root,
		&[
			"fetch",
			"--quiet",
			"origin",
			&format!("+refs/pull/{number}/head:{}", kept_ref(number)),
		],
	)
	.with_context(|| format!("couldn't fetch pull request {number}"))?;
	Ok(())
}

/// Checks `commit` out at `path`, reusing the worktree a review left there.
fn checkout(root: &Path, path: &Path, commit: &str) -> Result<PathBuf> {
	if path.join(".git").exists() && read(path, &["rev-parse", "HEAD"]).is_ok() {
		if read(path, &["rev-parse", "HEAD"])? != commit {
			// The worktree is the review's own, and nobody edits it.
			read(
				path,
				&["checkout", "--quiet", "--force", "--detach", commit],
			)?;
		}

		return Ok(path.to_path_buf());
	}

	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent)
			.with_context(|| format!("couldn't create {}", parent.display()))?;
	}

	// A worktree whose directory was deleted is still listed, which would
	// refuse the new one.
	read(root, &["worktree", "prune"])?;
	let place = path
		.to_str()
		.with_context(|| format!("{} isn't readable as text", path.display()))?;
	read(
		root,
		&["worktree", "add", "--quiet", "--detach", place, commit],
	)
	.with_context(|| format!("couldn't check out {} at {place}", short(commit)))?;
	Ok(path.to_path_buf())
}

/// A repository's `owner/name` on GitHub, from the address it is cloned from.
fn repository(url: &str) -> Option<String> {
	let path = url
		.strip_prefix("git@github.com:")
		.or_else(|| url.split_once("github.com/").map(|(_, path)| path))?;
	let path = path.trim_end_matches('/').trim_end_matches(".git");
	(path.split('/').filter(|part| !part.is_empty()).count() == 2).then(|| path.to_owned())
}

/// A commit as people write it.
pub(super) fn short(commit: &str) -> &str {
	commit.get(..8).unwrap_or(commit)
}

/// Runs git and returns what it printed, without the final line break.
fn read(root: &Path, arguments: &[&str]) -> Result<String> {
	let Output {
		status,
		stdout,
		stderr,
	} = crate::git::command(root)
		.args(arguments)
		.output()
		.context("couldn't run git")?;
	anyhow::ensure!(
		status.success(),
		"git {} failed: {}",
		arguments.first().copied().unwrap_or_default(),
		String::from_utf8_lossy(&stderr).trim()
	);
	Ok(String::from_utf8_lossy(&stdout).trim_end().to_owned())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn git(root: &Path, arguments: &[&str]) -> String {
		let mut all = vec![
			"-c",
			"user.name=Test",
			"-c",
			"user.email=test@example.com",
			"-c",
			"commit.gpgsign=false",
			"-c",
			"init.defaultBranch=main",
		];
		all.extend(arguments);
		read(root, &all).unwrap()
	}

	/// A repository with an app in `apps/shop`, and a branch that changes it.
	fn project() -> (tempfile::TempDir, PathBuf) {
		let dir = tempfile::tempdir().unwrap();
		let app = dir.path().join("apps/shop");
		std::fs::create_dir_all(&app).unwrap();
		git(dir.path(), &["init", "--quiet"]);
		// Git on Windows may be set to check files out with other line ends.
		git(dir.path(), &["config", "core.autocrlf", "false"]);
		std::fs::write(app.join("leptoskit.toml"), "# app\n").unwrap();
		std::fs::write(app.join("home.rs"), "old\n").unwrap();
		std::fs::write(dir.path().join(".gitignore"), ".leptoskit/\n").unwrap();
		git(dir.path(), &["add", "."]);
		git(dir.path(), &["commit", "--quiet", "-m", "Start"]);
		git(dir.path(), &["checkout", "--quiet", "-b", "pin"]);
		std::fs::write(app.join("home.rs"), "new\n").unwrap();
		git(dir.path(), &["commit", "--quiet", "-am", "Pin an article"]);
		(dir, app)
	}

	#[test]
	fn the_before_version_is_where_the_branch_started() {
		let (_dir, app) = project();
		std::fs::write(app.join("home.rs"), "newer\n").unwrap();
		let versions = prepare(&app, None, None).unwrap();

		let home = |root: &Path| std::fs::read_to_string(root.join("home.rs")).unwrap();
		assert_eq!(home(&versions.before), "old\n");
		assert_eq!(home(&versions.after), "newer\n", "edits count at once");
		assert_eq!(versions.after, app);
		assert_eq!(versions.subject, "Pin an article");
		assert_eq!(versions.change.branch.as_deref(), Some("pin"));
		assert_eq!(versions.change.files, ["apps/shop/home.rs"]);
	}

	#[test]
	fn the_worktree_is_used_again_for_the_next_review() {
		let (dir, app) = project();
		let first = prepare(&app, None, None).unwrap();
		std::fs::write(first.before.join("built"), "kept").unwrap();

		// The trunk moves on, and the branch takes it in.
		git(dir.path(), &["checkout", "--quiet", "main"]);
		std::fs::write(app.join("other.rs"), "other\n").unwrap();
		git(dir.path(), &["add", "."]);
		git(dir.path(), &["commit", "--quiet", "-m", "Other work"]);
		git(dir.path(), &["checkout", "--quiet", "pin"]);
		git(dir.path(), &["rebase", "--quiet", "main"]);

		let second = prepare(&app, None, None).unwrap();
		assert_eq!(second.before, first.before);
		assert_ne!(second.change.base, first.change.base);
		assert!(second.before.join("other.rs").is_file());
		assert!(second.before.join("built").is_file(), "builds are kept");
	}

	#[test]
	fn other_people_s_newer_work_is_not_part_of_the_change() {
		let (dir, app) = project();
		git(dir.path(), &["checkout", "--quiet", "main"]);
		std::fs::write(app.join("other.rs"), "other\n").unwrap();
		git(dir.path(), &["add", "."]);
		git(dir.path(), &["commit", "--quiet", "-m", "Other work"]);
		git(dir.path(), &["checkout", "--quiet", "pin"]);

		let versions = prepare(&app, Some("main"), None).unwrap();
		assert_eq!(versions.change.files, ["apps/shop/home.rs"]);
		assert!(!versions.before.join("other.rs").exists());
	}

	#[test]
	fn a_review_needs_a_change_and_an_app_to_compare_with() {
		let (dir, app) = project();
		git(dir.path(), &["checkout", "--quiet", "main"]);
		let error = prepare(&app, None, None).unwrap_err();
		assert!(error.to_string().contains("nothing changed"), "{error}");

		let new = dir.path().join("apps/new");
		std::fs::create_dir_all(&new).unwrap();
		std::fs::write(new.join("leptoskit.toml"), "# app\n").unwrap();
		let error = prepare(&new, None, None).unwrap_err();
		assert!(error.to_string().contains("didn't exist"), "{error}");

		let error = prepare(&app, Some("--output=x"), None).unwrap_err();
		assert!(error.to_string().contains("no commit"), "{error}");
	}

	#[test]
	fn a_repository_is_named_from_either_kind_of_address() {
		for url in [
			"git@github.com:acme/shop.git",
			"https://github.com/acme/shop",
			"https://x-access-token:secret@github.com/acme/shop.git",
		] {
			assert_eq!(repository(url).as_deref(), Some("acme/shop"));
		}

		assert_eq!(repository("http://127.0.0.1:9/git/acme/shop"), None);
	}
}
