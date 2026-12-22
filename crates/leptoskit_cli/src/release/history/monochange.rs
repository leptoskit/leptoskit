//! Recognize only the single-product, primary-tag `MonoChange` layout. A
//! record names bookkeeping files, never guest sources or native inputs.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::hash::DefaultHasher;
use std::hash::Hasher;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use semver::Version;
use serde::Deserialize;
use toml::Value;

use super::Snapshot;
use super::field;
use super::git;
use super::read;
use super::tree;
use crate::release::version;

const PREFIX: &str = ".monochange/releases/";

#[derive(Deserialize)]
struct Record {
	schema_version: String,
	kind: String,
	version: String,
	versions: BTreeMap<String, String>,
	values: BTreeMap<String, String>,
	released_packages: [String; 1],
	release_targets: [Target; 1],
	updated_changelogs: Vec<String>,
	deleted_changesets: BTreeSet<String>,
	changesets: Vec<Change>,
}

#[derive(Deserialize)]
struct Target {
	id: String,
	kind: String,
	version: String,
	version_format: String,
	tag: bool,
	release: bool,
	tag_name: String,
	members: [String; 1],
}

#[derive(Deserialize)]
struct Change {
	path: String,
	targets: Vec<ChangeTarget>,
}

#[derive(Deserialize)]
struct ChangeTarget {
	id: String,
	kind: String,
	bump: String,
	change_type: String,
}

impl Record {
	fn validate(&self, config: &Value, path: &str, build: u64) -> Result<()> {
		let [target] = &self.release_targets;
		let [package] = &self.released_packages;
		let owner = config
			.get(&target.kind)
			.and_then(|owners| owners.get(&target.id))
			.context("unconfigured MonoChange owner")?;
		let member = config
			.get("package")
			.and_then(|packages| packages.get(package))
			.context("unconfigured MonoChange package")?;

		let owns_package = match target.kind.as_str() {
			"package" => target.id == *package,
			"group" => owner
				.get("packages")
				.and_then(Value::as_array)
				.is_some_and(|members| members.as_slice() == [Value::String(package.clone())]),
			_ => false,
		};

		ensure!(
			owns_package
				&& target.members == self.released_packages
				&& owner.get("tag").and_then(Value::as_bool) == Some(true)
				&& owner.get("release").and_then(Value::as_bool) == Some(true)
				&& field(owner, &["version_format"]) == Some("primary")
				&& field(member, &["values", "build", "file"]) == Some("build.json")
				&& field(member, &["values", "build", "field"]) == Some("build")
				&& field(member, &["values", "build", "on_release"]) == Some("increment")
				&& target.tag
				&& target.release
				&& target.version_format == "primary"
				&& target.tag_name == format!("v{}", self.version)
				&& target.version == self.version
				&& self.kind == "monochange.releaseRecord"
				&& self.schema_version == "0.12"
				&& self.versions == BTreeMap::from([(target.id.clone(), self.version.clone())])
				&& self.values == BTreeMap::from([(format!("{package}.build"), build.to_string())]),
			"invalid MonoChange release identity or counter"
		);
		// MonoChange uses this hash for naming, never as authentication.
		let mut hash = DefaultHasher::new();

		for part in [&target.id, &target.kind, &target.version] {
			hash.write(part.as_bytes());
		}

		ensure!(
			path == format!("{PREFIX}{:016x}/release.json", hash.finish()),
			"incorrect MonoChange record path"
		);
		Ok(())
	}

	fn collect(&self, allowed: &mut BTreeSet<String>, major: bool) -> Result<()> {
		let [owner] = &self.release_targets;
		let mut paths = BTreeSet::new();

		for change in &self.changesets {
			let stem = change
				.path
				.strip_prefix(".changeset/")
				.and_then(|name| name.strip_suffix(".md"))
				.context("invalid changeset path")?;
			ensure!(
				!stem.is_empty()
					&& stem
						.bytes()
						.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
					&& paths.insert(change.path.clone())
					&& !change.targets.is_empty(),
				"invalid release changeset"
			);

			for target in &change.targets {
				ensure!(
					(target.id == owner.id && target.kind == owner.kind)
						|| (target.id == self.released_packages[0] && target.kind == "package"),
					"unrelated changeset target"
				);
				ensure!(
					major
						|| (matches!(target.bump.as_str(), "none" | "patch" | "minor")
							&& !matches!(
								target.change_type.as_str(),
								"native" | "breaking" | "major"
							)),
					"breaking changeset needs a major release"
				);
			}
		}

		ensure!(
			!paths.is_empty() && paths == self.deleted_changesets,
			"changeset inventory differs"
		);
		allowed.extend(paths);

		for path in &self.updated_changelogs {
			ensure!(
				matches!(path.as_str(), "CHANGELOG.md" | "WHATS_NEW.md")
					|| *path == format!("docs/release-notes/{}.json", self.version),
				"unexpected changelog path"
			);
			allowed.insert(path.clone());
		}

		Ok(())
	}
}

pub(super) fn bookkeeping(
	root: &Path,
	base: &Snapshot<'_>,
	last: &Snapshot<'_>,
	next: &Snapshot<'_>,
) -> Result<BTreeSet<String>> {
	let mut allowed = BTreeSet::new();

	if !next
		.files
		.keys()
		.any(|p| p.starts_with(PREFIX) && !base.files.contains_key(p))
	{
		return Ok(allowed);
	}
	let config: Value = toml::from_str(&read(root, &base.files, "monochange.toml")?)?;
	let range = format!("{}..{}", base.build.commit, next.build.commit);
	// Check each record at the commit which introduced it. This also covers
	// releases older than the previous guest that share this native line.
	let log = git(
		root,
		&[
			"log",
			"--first-parent",
			"--reverse",
			"--format=%H",
			&range,
			"--",
			PREFIX,
		],
	)?;
	let mut prior = version(base.build)?;
	let mut counter = base.build.build;
	let mut previous_commit = base.build.commit.as_str();

	for commit in log.lines() {
		let files = tree(root, commit)?;
		let entries: Vec<_> = files
			.keys()
			.filter(|p| {
				p.starts_with(PREFIX) && !base.files.contains_key(*p) && !allowed.contains(*p)
			})
			.collect();
		let [path] = entries.as_slice() else {
			anyhow::bail!("expected one new MonoChange record per release")
		};
		ensure!(
			files.get(*path) == next.files.get(*path),
			"release record changed after creation"
		);
		let record: Record = serde_json::from_str(&read(root, &files, path)?)?;
		let app: Value = toml::from_str(&read(root, &files, "leptoskit.toml")?)?;

		let build: serde_json::Value = serde_json::from_str(&read(root, &files, "build.json")?)?;
		let number = build["build"].as_u64().context("missing release counter")?;
		let current = Version::parse(&record.version)?;
		ensure!(
			field(&app, &["app", "version"]) == Some(&record.version)
				&& current > prior
				&& current.pre.is_empty()
				&& current.build.is_empty()
				&& number > counter,
			"out-of-order MonoChange record"
		);
		record.validate(&config, path, number)?;
		record.collect(&mut allowed, current.major > prior.major)?;
		allowed.insert((*path).clone());

		if commit == next.build.commit {
			ensure!(
				previous_commit == last.build.commit,
				"expected the immediately previous MonoChange release"
			);
		}

		previous_commit = commit;
		prior = current;
		counter = number;
	}

	ensure!(
		previous_commit == next.build.commit,
		"candidate must introduce its own MonoChange record"
	);
	Ok(allowed)
}
