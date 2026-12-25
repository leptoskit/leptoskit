//! `leptoskit skill`: offline-embedded agent skill and topic documentation.
//!
//! The full skill (`SKILL.md` plus every reference guide in `references/`) is
//! embedded directly in the CLI binary at compile time, so coding agents and
//! developers can discover and read everything leptoskit does completely
//! offline (`lk skill list`, `lk skill show <topic>`, `lk skill`, or
//! `lk skill install`). Pass `--ref <git_ref>` to fetch a different git
//! revision from GitHub explicitly.

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use serde::Serialize;

include!(concat!(env!("OUT_DIR"), "/embedded_skill.rs"));

/// Where explicitly requested git revisions (`--ref`) are fetched from.
const RAW: &str = "https://raw.githubusercontent.com/leptoskit/leptoskit";
/// The skill's folder in the repository.
const FOLDER: &str = "skills/leptoskit";
/// The file an install leaves, naming the version and the files it wrote.
const MARKER: &str = ".leptoskit-skill";

/// `leptoskit skill`'s subcommands.
#[derive(Debug, Clone, clap::Subcommand)]
pub enum SkillCommand {
	/// Lists every embedded skill topic and its summary (works offline).
	List {
		/// Print machine-readable JSON for agents and scripts.
		#[arg(long)]
		json: bool,
	},
	/// Prints one skill topic offline (e.g. `overview`, `components`,
	/// `mcp-and-agents`, `platforms`).
	Show {
		/// Topic slug (`overview`, `components`, `mcp-and-agents`, ...) or
		/// relative path (`SKILL.md`, `references/components.md`).
		topic: String,
	},
	/// Installs the skill offline into `.claude/skills/leptoskit` and
	/// `.agents/skills/leptoskit`, `--global` for every project, or `--dir`.
	Install {
		/// Install into this folder instead.
		#[arg(long, conflicts_with = "global")]
		dir: Option<PathBuf>,
		/// Install into `~/.claude/skills/leptoskit`, for every project.
		#[arg(long)]
		global: bool,
		/// Replace a folder this command didn't write.
		#[arg(long)]
		force: bool,
	},
}

/// `leptoskit skill`'s arguments.
#[derive(Debug, Clone, clap::Args)]
#[command(after_help = "\
Examples:
  lk skill list                      List every embedded documentation topic
  lk skill show overview             Read the core SKILL.md guide
  lk skill show components           Read the complete component & UI kit catalog
  lk skill show mcp-and-agents       Read App MCP, CLI MCP & agent UI best practices
  lk skill install                   Install into .claude/skills and .agents/skills
  lk skill                           Print the entire skill as one document")]
pub struct SkillArgs {
	#[command(subcommand)]
	pub command: Option<SkillCommand>,
	/// Fetch a different git revision from GitHub (such as `main`) instead of
	/// reading the skill embedded in this CLI binary.
	#[arg(long = "ref", global = true)]
	pub git_ref: Option<String>,
}

/// The skill's files, as `(relative path, contents)`.
type Files = Vec<(String, String)>;

/// Metadata for one topic printed by `lk skill list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct TopicInfo {
	slug: String,
	file: String,
	title: String,
}

fn embedded_files() -> Files {
	EMBEDDED_SKILL
		.iter()
		.map(|(name, contents)| ((*name).to_owned(), contents.replace("\r\n", "\n")))
		.collect()
}

fn listed(list: &str) -> Vec<String> {
	list.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && !line.starts_with('#'))
		.map(str::to_owned)
		.collect()
}

/// A listed name, checked to stay inside the directory the skill installs
/// into: relative, and normal components only, so a hostile `files.txt`
/// cannot write or remove files anywhere else on the machine.
fn inside(name: &str) -> Result<&Path> {
	let path = Path::new(name);
	anyhow::ensure!(
		!name.is_empty()
			&& path.is_relative()
			&& path
				.components()
				.all(|component| matches!(component, std::path::Component::Normal(_))),
		"{name:?} is not a file inside the skill"
	);
	Ok(path)
}

/// Fetches the skill at `git_ref` from `base`.
fn fetch(base: &str, git_ref: &str) -> Result<Files> {
	let agent: ureq::Agent = ureq::Agent::config_builder()
		.timeout_global(Some(Duration::from_secs(30)))
		.http_status_as_error(false)
		.build()
		.into();
	let get = |name: &str| -> Result<String> {
		let url = format!("{base}/{git_ref}/{FOLDER}/{name}");
		let mut response = agent.get(&url).call().with_context(|| {
			format!(
				"could not reach {url}; check your connection, or omit --ref to use the offline embedded skill"
			)
		})?;
		anyhow::ensure!(
			response.status() == 200,
			"{url} answered {}; pass --ref main for a CLI that isn't a release",
			response.status()
		);
		Ok(response.body_mut().read_to_string()?)
	};
	let list = get("files.txt")?;
	listed(&list)
		.into_iter()
		.map(|name| Ok((name.clone(), get(&name)?)))
		.collect()
}

fn load(git_ref: Option<&str>) -> Result<(Files, String)> {
	if let Some(git_ref) = git_ref {
		return Ok((fetch(RAW, git_ref)?, git_ref.to_owned()));
	}

	Ok((
		embedded_files(),
		format!("embedded v{}", env!("CARGO_PKG_VERSION")),
	))
}

fn slug_for(file: &str) -> String {
	if file == "SKILL.md" {
		return "overview".to_owned();
	}

	file.strip_prefix("references/")
		.unwrap_or(file)
		.strip_suffix(".md")
		.unwrap_or(file)
		.to_owned()
}

fn title_for(file: &str, contents: &str) -> String {
	if file == "SKILL.md" {
		return "Core overview, CLI commands, workspace layout, builder syntax & topic index"
			.to_owned();
	}

	for line in contents.lines() {
		if let Some(heading) = line.strip_prefix("# ") {
			return heading.trim().to_owned();
		}
	}

	slug_for(file)
}

fn topics(files: &Files) -> Vec<TopicInfo> {
	files
		.iter()
		.map(|(file, contents)| TopicInfo {
			slug: slug_for(file),
			file: file.clone(),
			title: title_for(file, contents),
		})
		.collect()
}

fn resolve_topic<'a>(files: &'a Files, query: &str) -> Result<(&'a str, &'a str)> {
	let needle = query.trim().to_ascii_lowercase();
	let normalized = needle
		.strip_prefix("references/")
		.unwrap_or(&needle)
		.strip_suffix(".md")
		.unwrap_or(&needle);

	// Exact match on slug, alias (`skill`), or relative path.
	for (file, contents) in files {
		let slug = slug_for(file);

		if file.eq_ignore_ascii_case(&needle)
			|| slug == needle
			|| slug == normalized
			|| (file == "SKILL.md" && matches!(normalized, "overview" | "skill" | "index" | "all"))
		{
			return Ok((file.as_str(), contents.as_str()));
		}
	}

	// Unique prefix or substring match (e.g. `mcp` -> `mcp-and-agents`).
	let matches: Vec<_> = files
		.iter()
		.filter(|(file, _)| {
			let slug = slug_for(file);
			slug.starts_with(normalized) || slug.contains(normalized)
		})
		.collect();

	if matches.len() == 1 {
		let (file, contents) = matches[0];

		return Ok((file.as_str(), contents.as_str()));
	}

	let available = files
		.iter()
		.map(|(file, _)| slug_for(file))
		.collect::<Vec<_>>()
		.join(", ");

	if matches.len() > 1 {
		let ambiguous = matches
			.iter()
			.map(|(file, _)| slug_for(file))
			.collect::<Vec<_>>()
			.join(", ");
		anyhow::bail!(
			"topic {query:?} is ambiguous (matches: {ambiguous}); pick one of: {available}"
		);
	}

	anyhow::bail!("unknown skill topic {query:?}; available topics: {available}")
}

/// The skill as one document: `SKILL.md`, then each reference under its path.
fn printed(files: &Files) -> String {
	let mut out = String::new();

	for (name, contents) in files {
		if name != "SKILL.md" {
			let _ = write!(out, "\n\n<!-- {name} -->\n\n");
		}

		out.push_str(contents.trim_end());
		out.push('\n');
	}

	out
}

/// Writes the skill into `dir`, replacing only what an earlier install wrote.
fn install(dir: &Path, files: &Files, source: &str, force: bool) -> Result<()> {
	let marker = dir.join(MARKER);

	if dir.exists() && !marker.is_file() && std::fs::read_dir(dir)?.next().is_some() {
		anyhow::ensure!(
			force,
			"{} has files leptoskit didn't write; pass --force to replace them",
			dir.display()
		);
	}

	if let Ok(previous) = std::fs::read_to_string(&marker) {
		for name in listed(&previous).into_iter().skip(1) {
			if !files.iter().any(|(file, _)| *file == name) {
				let _ = std::fs::remove_file(dir.join(inside(&name)?));
			}
		}
	}

	for (name, contents) in files {
		let path = dir.join(inside(name)?);

		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)?;
		}

		std::fs::write(&path, contents)
			.with_context(|| format!("could not write {}", path.display()))?;
	}

	let mut written = format!("# leptoskit skill from {source}\n");

	for (name, _) in files {
		written.push_str(name);
		written.push('\n');
	}

	std::fs::write(marker, written)?;
	Ok(())
}

/// `leptoskit skill`.
///
/// # Errors
///
/// When a requested topic does not exist, a `--ref` fetch fails, or files
/// cannot be written.
pub fn run(args: &SkillArgs) -> Result<()> {
	let (files, source) = load(args.git_ref.as_deref())?;

	match &args.command {
		None => print!("{}", printed(&files)),
		Some(SkillCommand::List { json }) => {
			let list = topics(&files);
			if *json {
				println!("{}", serde_json::to_string_pretty(&list)?);
			} else {
				println!("Embedded leptoskit skill topics ({source}):\n");
				let width = list.iter().map(|t| t.slug.len()).max().unwrap_or(10);

				for topic in &list {
					println!("  {:<width$}  {}", topic.slug, topic.title);
				}

				println!("\nRead any topic offline with: lk skill show <topic>");
				println!("Install into this project with: lk skill install");
			}
		}
		Some(SkillCommand::Show { topic }) => {
			let (_file, contents) = resolve_topic(&files, topic)?;
			print!("{}", contents.trim_end());
			println!();
		}
		Some(SkillCommand::Install { dir, global, force }) => {
			let dirs: Vec<PathBuf> = match (dir, global) {
				(Some(dir), _) => vec![dir.clone()],
				(None, true) => {
					let home = std::env::var_os("HOME")
						.or_else(|| std::env::var_os("USERPROFILE"))
						.context("no home folder to install into")?;
					vec![PathBuf::from(home).join(".claude/skills/leptoskit")]
				}
				(None, false) => {
					vec![
						PathBuf::from(".claude/skills/leptoskit"),
						PathBuf::from(".agents/skills/leptoskit"),
					]
				}
			};
			for dir in dirs {
				install(&dir, &files, &source, *force)?;
				println!(
					"installed the leptoskit skill ({source}) in {}",
					dir.display()
				);
			}
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn files() -> Files {
		vec![
			("SKILL.md".into(), "# skill\n".into()),
			(
				"references/components.md".into(),
				"# Components & UI Kit\n".into(),
			),
			(
				"references/mcp-and-agents.md".into(),
				"# MCP Integration & AI Agents\n".into(),
			),
			("references/publishing.md".into(), "# Publishing\n".into()),
		]
	}

	#[test]
	fn embedded_skill_matches_workspace_skill_verbatim() {
		let workspace_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
			.join("../..")
			.join(FOLDER);

		if !workspace_dir.join("files.txt").is_file() {
			return;
		}

		let list = std::fs::read_to_string(workspace_dir.join("files.txt")).unwrap();
		let expected: Files = listed(&list)
			.into_iter()
			.map(|name| {
				let contents = std::fs::read_to_string(workspace_dir.join(&name)).unwrap();
				(name, contents.replace("\r\n", "\n"))
			})
			.collect();
		let actual = embedded_files();
		assert_eq!(
			actual.len(),
			expected.len(),
			"crates/leptoskit_cli/skill is out of sync with skills/leptoskit; run `cp -r skills/leptoskit/* crates/leptoskit_cli/skill/`"
		);

		for ((a_name, a_body), (e_name, e_body)) in actual.iter().zip(expected.iter()) {
			assert_eq!(a_name, e_name, "skill file order/name mismatch");
			assert_eq!(
				a_body, e_body,
				"embedded skill file {a_name} differs from skills/leptoskit/{e_name}; resync crates/leptoskit_cli/skill/"
			);
		}

		for page in std::fs::read_dir(workspace_dir.join("references")).unwrap() {
			let page = page.unwrap().file_name();
			let page = format!("references/{}", page.to_string_lossy());
			assert!(
				actual.iter().any(|(name, _)| *name == page),
				"{page} is not in skills/leptoskit/files.txt, so `lk skill` doesn't have it"
			);
		}
	}

	#[test]
	fn embedded_skill_contains_core_and_all_references() {
		let files = embedded_files();
		assert_eq!(files[0].0, "SKILL.md");
		for expected in [
			"references/components.md",
			"references/mcp-and-agents.md",
			"references/platforms.md",
			"references/publishing.md",
			"references/extensions.md",
			"references/cloud-and-infra.md",
		] {
			assert!(
				files.iter().any(|(name, _)| name == expected),
				"missing embedded skill file {expected}"
			);
		}
		let printed = printed(&files);
		assert!(printed.starts_with("---\nname: leptoskit"));
		assert!(printed.contains("<!-- references/mcp-and-agents.md -->"));
	}

	#[test]
	fn resolve_topic_supports_slugs_paths_aliases_and_prefixes() {
		let sample = files();
		assert_eq!(resolve_topic(&sample, "overview").unwrap().0, "SKILL.md");
		assert_eq!(resolve_topic(&sample, "SKILL.md").unwrap().0, "SKILL.md");
		assert_eq!(
			resolve_topic(&sample, "components").unwrap().0,
			"references/components.md"
		);
		assert_eq!(
			resolve_topic(&sample, "references/components.md")
				.unwrap()
				.0,
			"references/components.md"
		);
		assert_eq!(
			resolve_topic(&sample, "mcp").unwrap().0,
			"references/mcp-and-agents.md"
		);
		let err = resolve_topic(&sample, "nonexistent")
			.unwrap_err()
			.to_string();
		assert!(err.contains("available topics:"), "{err}");

		assert!(err.contains("components"), "{err}");
	}

	#[test]
	fn installs_replace_only_what_they_wrote() {
		let root = tempfile::tempdir().unwrap();
		let dir = root.path().join("skill");
		install(&dir, &files(), "v1", false).unwrap();
		assert_eq!(
			std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
			"# skill\n"
		);
		// A newer skill without a reference removes the old one.
		install(&dir, &files()[..1].to_vec(), "v2", false).unwrap();
		assert!(!dir.join("references/publishing.md").exists());
		assert!(
			std::fs::read_to_string(dir.join(MARKER))
				.unwrap()
				.contains("v2")
		);

		let theirs = root.path().join("theirs");
		std::fs::create_dir_all(&theirs).unwrap();
		std::fs::write(theirs.join("notes.md"), "mine").unwrap();
		assert!(install(&theirs, &files(), "v1", false).is_err());
		install(&theirs, &files(), "v1", true).unwrap();
	}

	#[test]
	fn fetches_the_files_the_list_names() {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let address = listener.local_addr().unwrap();
		listener.set_nonblocking(true).unwrap();
		std::thread::spawn(move || {
			let runtime = tokio::runtime::Builder::new_current_thread()
				.enable_all()
				.build()
				.unwrap();
			runtime.block_on(async move {
				let listener = tokio::net::TcpListener::from_std(listener).unwrap();
				let router = axum::Router::new()
					.route(
						"/v9.9.9/skills/leptoskit/files.txt",
						axum::routing::get(|| async { "SKILL.md\n# a comment\nreferences/a.md\n" }),
					)
					.route(
						"/v9.9.9/skills/leptoskit/SKILL.md",
						axum::routing::get(|| async { "skill" }),
					)
					.route(
						"/v9.9.9/skills/leptoskit/references/a.md",
						axum::routing::get(|| async { "a" }),
					);
				axum::serve(listener, router).await.unwrap();
			});
		});
		let base = format!("http://{address}");
		let files = fetch(&base, "v9.9.9").unwrap();
		assert_eq!(
			files,
			vec![
				("SKILL.md".into(), "skill".into()),
				("references/a.md".into(), "a".into())
			]
		);
		let error = fetch(&base, "v0.0.0").unwrap_err().to_string();

		assert!(error.contains("--ref main"), "{error}");
	}

	#[test]
	fn names_that_escape_the_folder_are_refused() {
		assert_eq!(
			inside("references/publishing.md").unwrap(),
			Path::new("references/publishing.md")
		);

		for escape in ["", "..", "../escape", "/absolute", "a/../../b"] {
			assert!(inside(escape).is_err(), "{escape:?} must not install");
		}
	}
}
