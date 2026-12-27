//! `lk cloud preview`: a pull request's version of the app, running at an
//! address of its own for as long as the pull request is open.
//!
//! A preview is an environment, `pr-42` for pull request 42, that this makes,
//! deploys to and removes. The pull request gets one comment, which says what
//! runs there and is written again whenever that changes.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context as _;
use anyhow::Result;
use clap::Subcommand;
use leptoskit_cloud::deployment::DeploymentState;
use leptoskit_cloud::deployments;
use leptoskit_cloud::previews;
use leptoskit_cloud::projects;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::CloudCommand;
use super::Context;
use super::printable;
use super::transport::Rejected;
use crate::github;
use crate::github::PullRequest;

/// What the comment starts with.
const MARK: &str = "<!-- leptoskit-preview -->";

/// Where the workflow goes.
const WORKFLOW: &str = ".github/workflows/preview.yml";

/// How often to ask whether an earlier release has finished.
const POLL: Duration = if cfg!(test) {
	Duration::from_millis(10)
} else {
	Duration::from_secs(5)
};

/// How long an earlier release has to finish.
const PATIENCE: Duration = Duration::from_mins(15);

/// What `lk cloud preview` does.
#[derive(Debug, Subcommand)]
pub enum PreviewCommand {
	/// Ships this version of the app to the pull request's preview, which is
	/// made when it isn't there yet.
	Deploy {
		/// The pull request. Defaults to the open one of this branch.
		#[arg(long)]
		pr: Option<u64>,
		/// An environment, such as `staging`, whose variables and secrets the
		/// preview gets when it doesn't have them. Never production.
		#[arg(long)]
		from: Option<String>,
		/// Keeps a comment on the pull request with the address and a code to
		/// scan.
		#[arg(long, conflicts_with = "detach")]
		comment: bool,
		/// Return as soon as the deployment is queued without following logs.
		#[arg(long)]
		detach: bool,
	},
	/// Removes the pull request's preview, with its database.
	Remove {
		/// The pull request. Defaults to the open one of this branch.
		#[arg(long)]
		pr: Option<u64>,
		/// Says so in the comment on the pull request.
		#[arg(long)]
		comment: bool,
	},
	/// Writes a GitHub workflow that gives every pull request a preview, and
	/// removes it when the pull request closes.
	Setup {
		/// An environment, such as `staging`, whose variables and secrets
		/// each preview gets. Never production.
		#[arg(long)]
		from: Option<String>,
		/// Writes over a workflow that is different.
		#[arg(long)]
		force: bool,
	},
}

pub(super) fn run(command: &PreviewCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	match command {
		PreviewCommand::Deploy {
			pr,
			from,
			comment,
			detach,
		} => deploy(
			&Preview::find(args, context, *pr, *comment)?,
			context,
			from.as_deref(),
			*detach,
		),
		PreviewCommand::Remove { pr, comment } => {
			remove(&Preview::find(args, context, *pr, *comment)?, context)
		}
		PreviewCommand::Setup { from, force } => {
			let root = root(context)?;
			// The repository's own folder, which the project may be inside of.
			let top = github::git(root, &["rev-parse", "--show-toplevel"])
				.context("the workflow runs on GitHub, so the project has to be in git")?;
			setup(Path::new(&top), root, from.as_deref(), *force)
		}
	}
}

/// One preview, and where to talk about it.
struct Preview {
	/// The command's own arguments, about the preview's environment.
	args: CloudArgs,
	organization: String,
	project: String,
	name: String,
	/// The pull request that has the comment.
	pull_request: Option<PullRequest>,
}

impl Preview {
	/// The preview `--environment` names, or else the pull request's.
	fn find(args: &CloudArgs, context: &Context, pr: Option<u64>, comment: bool) -> Result<Self> {
		let pull_request = if comment || (pr.is_none() && args.environment.is_none()) {
			Some(pull_request(root(context)?, pr)?)
		} else {
			None
		};
		let name = args
			.environment
			.clone()
			.or_else(|| {
				pr.or(pull_request.as_ref().map(|found| found.number))
					.map(|number| format!("pr-{number}"))
			})
			.context("Name the pull request with --pr.")?;

		Ok(Self {
			args: CloudArgs {
				url: args.url.clone(),
				json: args.json,
				org: args.org.clone(),
				project: args.project.clone(),
				environment: Some(name.clone()),
				command: CloudCommand::Status,
			},
			organization: context.organization(args)?,
			project: context.project(args)?,
			name,
			pull_request: pull_request.filter(|_| comment),
		})
	}

	fn say(&self, words: std::fmt::Arguments<'_>) {
		if !self.args.json {
			anstream::eprintln!("{words}");
		}
	}

	/// Writes the comment, when there is to be one. A preview is worth having
	/// without it.
	fn tell(&self, news: &News<'_>) -> Option<String> {
		let pull_request = self.pull_request.as_ref()?;

		match pull_request.write(MARK, &news.text()) {
			Ok(comment) => Some(comment.url),
			Err(error) => {
				self.say(format_args!(
					"Couldn't write the comment on the pull request: {error:#}"
				));
				None
			}
		}
	}

	/// The hostname `environment` is served at, once something ran there.
	fn hostname(&self, context: &Context, environment: &str) -> Option<String> {
		let status = context
			.client
			.environment_status(projects::EnvironmentStatus {
				organization: self.organization.clone(),
				project: self.project.clone(),
				environment: environment.to_owned(),
			})
			.ok()?;
		let has_run = self
			.newest(context, environment, 20)
			.ok()?
			.iter()
			.any(|deployment| {
				matches!(
					deployment.state,
					DeploymentState::Live | DeploymentState::Superseded
				)
			});
		status.hostname.filter(|_| has_run)
	}

	fn newest(
		&self,
		context: &Context,
		environment: &str,
		limit: u32,
	) -> Result<Vec<deployments::DeploymentSummary>> {
		context.client.deployments(deployments::Deployments {
			organization: self.organization.clone(),
			project: self.project.clone(),
			environment: Some(environment.to_owned()),
			before: None,
			limit: Some(limit),
		})
	}

	/// Stops a build of an earlier version, or waits for its release: an
	/// environment takes one change at a time, and only the newest is worth
	/// looking at.
	fn make_way(&self, context: &Context) -> Result<()> {
		let since = Instant::now();
		let mut told = false;

		loop {
			let Some(newest) = self.newest(context, &self.name, 1)?.into_iter().next() else {
				return Ok(());
			};

			match newest.state {
				DeploymentState::Queued | DeploymentState::Building => {
					let cancelled =
						context
							.client
							.cancel_deployment(deployments::CancelDeployment {
								organization: self.organization.clone(),
								project: self.project.clone(),
								environment: self.name.clone(),
								number: newest.number,
							});

					if cancelled.is_ok() {
						self.say(format_args!(
							"Stopped deployment #{}, of an earlier version.",
							newest.number
						));
						return Ok(());
					}

					// It may have got further in the meantime.
				}
				DeploymentState::Migrating | DeploymentState::RollingOut => {
					if !told {
						self.say(format_args!(
							"Deployment #{}, of an earlier version, is going live. Waiting for \
							 it…",
							newest.number
						));
						told = true;
					}
				}
				DeploymentState::Live
				| DeploymentState::Superseded
				| DeploymentState::Failed { .. }
				| DeploymentState::Cancelled => return Ok(()),
			}

			anyhow::ensure!(
				since.elapsed() < PATIENCE,
				"deployment #{} of `{}` has been going live for {} minutes. `lk cloud \
				 deployments{}{}` says where it is.",
				newest.number,
				printable(&self.name),
				PATIENCE.as_secs() / 60,
				super::scope_flags(&self.args),
				super::environment_flag(&self.args)
			);
			std::thread::sleep(POLL);
		}
	}
}

/// Pull request `number` of the project at `root`, or else the open one of its
/// branch.
fn pull_request(root: &Path, number: Option<u64>) -> Result<PullRequest> {
	let repository =
		github::repository(root).context("this project's `origin` isn't a repository on GitHub")?;

	if let Some(number) = number {
		return Ok(PullRequest { repository, number });
	}

	let branch = github::git(root, &["branch", "--show-current"])
		.filter(|branch| !branch.is_empty())
		.context("no branch is checked out: name the pull request with --pr")?;
	PullRequest::of_branch(repository, &branch)
}

/// The project's folder.
fn root(context: &Context) -> Result<&Path> {
	context
		.file
		.as_deref()
		.and_then(Path::parent)
		.context("Run this in a project's folder, which has a leptoskit.toml.")
}

/// The commit in the project's folder, and whether there are edits beside it.
fn version(root: &Path) -> Option<String> {
	let commit = github::git(root, &["rev-parse", "--short=8", "HEAD"])?;
	let is_edited = github::git(root, &["status", "--porcelain", "--untracked-files=no"])
		.is_some_and(|edits| !edits.is_empty());
	Some(if is_edited {
		format!("`{commit}` with local edits")
	} else {
		format!("`{commit}`")
	})
}

fn deploy(preview: &Preview, context: &Context, from: Option<&str>, detach: bool) -> Result<Value> {
	let version = version(root(context)?).unwrap_or_else(|| "this version".to_owned());
	let prepared = context.client.prepare_preview(previews::PreparePreview {
		organization: preview.organization.clone(),
		project: preview.project.clone(),
		name: preview.name.clone(),
		from: from.map(str::to_owned),
	})?;

	if prepared.created {
		preview.say(format_args!(
			"Made the preview `{}`.",
			printable(&preview.name)
		));
	}

	if let Some(from) = from.filter(|_| !prepared.copied.is_empty()) {
		preview.say(format_args!(
			"It has {} from `{}`.",
			super::and_list(
				&prepared
					.copied
					.iter()
					.map(|name| printable(name))
					.collect::<Vec<_>>()
			),
			printable(from)
		));
	}

	let before = preview.hostname(context, projects::PRODUCTION);
	let running = (!prepared.created)
		.then(|| preview.hostname(context, &preview.name))
		.flatten();
	let page = format!(
		"{}/{}/{}/{}",
		context.url, preview.organization, preview.project, preview.name
	);
	let news = |state| News {
		state,
		version: &version,
		before: before.as_deref(),
		number: preview.pull_request.as_ref().map(|found| found.number),
		cloud: &context.url,
	};
	preview.tell(&news(State::Building {
		running: running.as_deref(),
	}));

	let mut result = preview
		.make_way(context)
		.and_then(|()| super::deploy::deploy(&preview.args, context, detach))
		.inspect_err(|_| {
			preview.tell(&news(State::Failed {
				running: running.as_deref(),
				page: &page,
			}));
		})?;

	// With --detach, nothing runs yet.
	let hostname = result["url"]
		.as_str()
		.and_then(|url| url.strip_prefix("https://"))
		.map(str::to_owned);
	let comment = hostname
		.as_deref()
		.and_then(|hostname| preview.tell(&news(State::Running { hostname })));

	if let Some(fields) = result.as_object_mut() {
		fields.insert("preview".to_owned(), json!(preview.name));
		fields.insert(
			"before".to_owned(),
			json!(before.map(|hostname| format!("https://{hostname}"))),
		);
		fields.insert("comment".to_owned(), json!(comment));
	}

	Ok(result)
}

fn remove(preview: &Preview, context: &Context) -> Result<Value> {
	super::ship::announce(
		&preview.args,
		&preview.organization,
		&preview.project,
		&preview.name,
		"Removing the preview",
	);
	let ask = || {
		context.client.remove_preview(previews::RemovePreview {
			organization: preview.organization.clone(),
			project: preview.project.clone(),
			name: preview.name.clone(),
		})
	};
	let since = Instant::now();
	let is_removed = loop {
		match ask() {
			Ok(()) => break true,
			// It was removed before, or never made.
			Err(error) if code(&error) == Some("environment_not_found") => break false,
			Err(error)
				if code(&error) == Some("deployment_in_flight") && since.elapsed() < PATIENCE =>
			{
				std::thread::sleep(POLL);
			}
			Err(error) => return Err(error),
		}
	};

	let mut comment = None;

	// Only a comment that is there has something to take back.
	if let Some(pull_request) = &preview.pull_request {
		match pull_request.find(MARK) {
			Ok(None) => {}
			Ok(Some(found)) => {
				let news = News {
					state: State::Removed,
					version: "",
					before: None,
					number: None,
					cloud: &context.url,
				};

				if let Err(error) = found.edit(&news.text()) {
					preview.say(format_args!(
						"Couldn't change the comment on the pull request: {error:#}"
					));
				}

				comment = Some(found.url);
			}
			Err(error) => preview.say(format_args!(
				"Couldn't read the comments on the pull request: {error:#}"
			)),
		}
	}

	Ok(json!({ "preview": preview.name, "removed": is_removed, "comment": comment }))
}

/// Why the cloud refused, by its code.
fn code(error: &anyhow::Error) -> Option<&str> {
	error
		.downcast_ref::<Rejected>()
		.map(|rejected| rejected.code.as_str())
}

/// What the comment has to say.
struct News<'a> {
	state: State<'a>,
	/// What was built, such as a commit.
	version: &'a str,
	/// Where the app runs as it is without the change.
	before: Option<&'a str>,
	/// The pull request.
	number: Option<u64>,
	/// The cloud's origin.
	cloud: &'a str,
}

#[derive(Clone, Copy)]
enum State<'a> {
	/// `running` has an earlier version, when there is one.
	Building {
		running: Option<&'a str>,
	},
	Running {
		hostname: &'a str,
	},
	/// `page` says more, to who can sign in.
	Failed {
		running: Option<&'a str>,
		page: &'a str,
	},
	Removed,
}

impl News<'_> {
	fn text(&self) -> String {
		let mut text = format!("{MARK}\n");
		let running = match self.state {
			State::Building { running } | State::Failed { running, .. } => running,
			State::Running { hostname } => Some(hostname),
			State::Removed => None,
		};

		if let Some(hostname) = running {
			let _ = write!(
				text,
				"<a href=\"https://{hostname}\"><img src=\"{}/_leptoskit/codes/{hostname}.svg\" \
				 width=\"148\" align=\"right\" alt=\"Scan this with a phone to open the \
				 preview\"></a>\n\n",
				self.cloud
			);
		}

		text.push_str("### Preview\n\n");

		if let Some(hostname) = running {
			let _ = write!(
				text,
				"**[Open the app with this change](https://{hostname})** on your computer or your \
				 phone."
			);

			if let Some(before) = self.before {
				let _ = write!(
					text,
					" To compare, open [the app before it](https://{before})."
				);
			}

			text.push_str("\n\n");
		}

		let version = self.version;
		let earlier = if running.is_some() {
			" The link has the version before that."
		} else {
			""
		};
		let _ = match self.state {
			State::Building { .. } if running.is_some() => write!(
				text,
				"{version} is being built. Until it runs, the link has the version before it."
			),
			State::Building { .. } => {
				write!(text, "{version} is being built. The link will be here.")
			}
			State::Running { .. } => write!(text, "It runs {version}."),
			State::Failed { page, .. } => write!(
				text,
				"**{version} didn't deploy.** [What went wrong]({page}) is in LeptosKit \
				 Cloud.{earlier}"
			),
			State::Removed => write!(
				text,
				"This preview has been removed, as it is when the pull request closes."
			),
		};

		if let (Some(_), Some(number)) = (running, self.number) {
			let _ = write!(
				text,
				" To have an agent show you around, run `lk review --pr {number}`."
			);
		}

		text.push('\n');
		text
	}
}

/// Writes the workflow into the repository at `top`, for the project at
/// `root`.
fn setup(top: &Path, root: &Path, from: Option<&str>, force: bool) -> Result<Value> {
	anyhow::ensure!(
		from != Some(projects::PRODUCTION),
		"A preview runs code nobody has merged, so it never gets production's variables and \
		 secrets. Name another environment, such as `staging`."
	);
	anyhow::ensure!(
		from.is_none_or(|from| from.parse::<leptoskit_cloud::slug::Slug>().is_ok()),
		"`{}` isn't an environment's name.",
		printable(from.unwrap_or_default())
	);
	let text = workflow(
		root.canonicalize()?
			.strip_prefix(top.canonicalize()?)
			.context("the project is outside its own repository")?,
		from,
	)?;
	let path = top.join(WORKFLOW);
	let is_different = std::fs::read_to_string(&path).is_ok_and(|there| there != text);
	anyhow::ensure!(
		force || !is_different,
		"{WORKFLOW} is there already, and is different. Look at it first, then write over it with \
		 --force."
	);
	std::fs::create_dir_all(path.parent().context("a workflow has a folder")?)?;
	std::fs::write(&path, text)?;
	Ok(json!({ "workflow": WORKFLOW }))
}

/// The workflow for the project in the repository's folder `inside`.
fn workflow(inside: &Path, from: Option<&str>) -> Result<String> {
	let mut text = include_str!("preview.yml")
		.replace("__VERSION__", env!("CARGO_PKG_VERSION"))
		.replace(
			"__FROM__",
			&from
				.map(|from| format!(" --from {from}"))
				.unwrap_or_default(),
		);

	if !inside.as_os_str().is_empty() {
		// JSON's strings are YAML's, whatever is in them.
		let inside = serde_json::to_string(&inside.to_str().context("the folder's name")?)?;
		text = text.replace(
			"        run: lk cloud",
			&format!("        working-directory: {inside}\n        run: lk cloud"),
		);
	}

	Ok(text)
}

/// `result` in words.
pub(super) fn text(command: &PreviewCommand, result: &Value) -> String {
	match command {
		PreviewCommand::Deploy { .. } => {
			let Some(url) = result["url"].as_str() else {
				return format!(
					"The preview `{}` is being built. `lk cloud deployments --environment {0}` \
					 says how far it is.",
					printable(result["preview"].as_str().unwrap_or_default())
				);
			};
			let mut text = format!("With the change: {url}");

			if let Some(before) = result["before"].as_str() {
				let _ = write!(text, "\nBefore it: {before}");
			}

			if let Some(comment) = result["comment"].as_str() {
				let _ = write!(text, "\nOn the pull request: {comment}");
			}

			text
		}
		PreviewCommand::Remove { .. } => {
			let name = printable(result["preview"].as_str().unwrap_or_default());

			if result["removed"] == true {
				format!("The preview `{name}` is removed.")
			} else {
				format!("There is no preview `{name}`.")
			}
		}
		PreviewCommand::Setup { .. } => format!(
			"Wrote {WORKFLOW}. It needs a token that can deploy this project, as the repository's \
			 secret LEPTOSKIT_CLOUD_TOKEN:\n\n  lk cloud token create previews --scope deploy\n  \
			 gh secret set LEPTOSKIT_CLOUD_TOKEN\n\nThen commit it. The next pull request gets a \
			 preview."
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn news(state: State<'_>) -> String {
		News {
			state,
			version: "`1a2b3c4d`",
			before: Some("notes-acme.apps.example.com"),
			number: Some(42),
			cloud: "https://cloud.example.com",
		}
		.text()
	}

	#[test]
	fn the_comment_says_what_runs() {
		let hostname = "pr-42-notes-acme.apps.example.com";
		let running = news(State::Running { hostname });

		for part in [
			"(https://pr-42-notes-acme.apps.example.com)",
			"\"https://cloud.example.com/_leptoskit/codes/pr-42-notes-acme.apps.example.com.svg\"",
			"[the app before it](https://notes-acme.apps.example.com)",
			"It runs `1a2b3c4d`.",
			"`lk review --pr 42`",
		] {
			assert!(running.contains(part), "{part} in {running}");
		}

		let first = news(State::Building { running: None });
		assert!(!first.contains("https://"), "{first}");
		assert!(first.contains("`1a2b3c4d` is being built."), "{first}");

		let next = news(State::Building {
			running: Some(hostname),
		});
		assert!(
			next.contains("the link has the version before it"),
			"{next}"
		);

		let failed = news(State::Failed {
			running: Some(hostname),
			page: "https://cloud.example.com/acme/notes/pr-42",
		});
		assert!(failed.contains("didn't deploy"), "{failed}");
		assert!(failed.contains("(https://pr-42-notes"), "{failed}");

		let removed = news(State::Removed);
		assert!(!removed.contains("https://"), "{removed}");

		for text in [running, first, next, failed, removed] {
			assert!(text.starts_with(MARK), "{text}");
		}
	}

	#[test]
	fn the_workflow_deploys_and_removes() {
		let text = workflow(Path::new(""), Some("staging")).unwrap();

		for part in [
			"lk cloud preview deploy --pr \"$NUMBER\" --comment --from staging\n",
			"lk cloud preview remove --pr \"$NUMBER\" --comment\n",
			concat!("VERSION: ", env!("CARGO_PKG_VERSION"), "\n"),
		] {
			assert!(text.contains(part), "{part} in {text}");
		}

		assert!(!text.contains("__"), "{text}");
		assert!(!text.contains("working-directory"), "{text}");

		let inside = workflow(Path::new("apps/notes"), None).unwrap();
		assert_eq!(
			inside
				.matches("        working-directory: \"apps/notes\"\n        run: lk cloud preview")
				.count(),
			2,
			"{inside}"
		);
	}

	#[test]
	fn a_workflow_of_theirs_is_left_alone() {
		let folder = tempfile::tempdir().unwrap();
		let top = folder.path();
		setup(top, top, None, false).unwrap();
		// The same again changes nothing.
		setup(top, top, None, false).unwrap();
		let error = setup(top, top, Some("staging"), false).unwrap_err();
		assert!(error.to_string().contains("--force"), "{error}");
		setup(top, top, Some("staging"), true).unwrap();
		let error = setup(top, top, Some("production"), true).unwrap_err();
		assert!(error.to_string().contains("never gets"), "{error}");
		assert!(setup(top, top, Some("a b; rm"), true).is_err());
	}
}
