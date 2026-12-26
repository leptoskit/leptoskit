//! Read whole Git trees. Comparing both maps keeps both sides of moves,
//! including removed files, regardless of rename detection or diff drivers.

mod monochange;

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use toml::Value;

use super::Request;
use super::Revision;

fn git(root: &Path, args: &[&str]) -> Result<String> {
	let output = crate::git::command(root)
		.env("GIT_NO_REPLACE_OBJECTS", "1")
		.env("GIT_NO_LAZY_FETCH", "1")
		.env("GIT_ALLOW_PROTOCOL", "")
		.args(args)
		.output()?;
	ensure!(
		output.status.success(),
		"git {} failed: {}",
		args[0],
		String::from_utf8_lossy(&output.stderr).trim()
	);
	Ok(String::from_utf8(output.stdout)?)
}

/// Compare the two untrusted strings to Git's canonical full IDs. Resolve
/// the tree from the checked commit, even if HEAD moves between reads.
pub(super) fn approved_commit(root: &Path, merged: &str, approved: &str) -> Result<String> {
	let head = git(root, &["rev-parse", "--verify", "HEAD"])?;
	let head = head.trim();
	ensure!(head == merged, "expected the full commit ID at HEAD");
	let tree = git(
		root,
		&["rev-parse", "--verify", &format!("{head}^{{tree}}")],
	)?;
	ensure!(
		approved == format!("tree:{}", tree.trim()),
		"candidate.commit must pin the exact merged tree as tree:<full tree ID>"
	);
	Ok(head.to_owned())
}

pub(super) struct Snapshot<'a> {
	build: &'a Revision,
	files: BTreeMap<String, String>,
	config: Value,
	guest: Option<String>,
	pub enabled: bool,
}

fn tree(root: &Path, commit: &str) -> Result<BTreeMap<String, String>> {
	ensure!(
		matches!(commit.len(), 40 | 64)
			&& commit.bytes().all(|b| b.is_ascii_hexdigit())
			&& git(
				root,
				&["rev-parse", "--verify", &format!("{commit}^{{commit}}")]
			)?
			.trim() == commit,
		"expected a full lowercase Git commit ID"
	);
	let mut files = BTreeMap::new();
	let entries = git(root, &["ls-tree", "-rz", "--full-tree", commit])?;

	for record in entries.split_terminator('\0') {
		let (metadata, path) = record.split_once('\t').context("invalid Git tree entry")?;
		ensure!(
			files.insert(path.to_owned(), metadata.to_owned()).is_none(),
			"duplicate Git tree entry"
		);
	}

	Ok(files)
}

fn read(root: &Path, files: &BTreeMap<String, String>, path: &str) -> Result<String> {
	let id = files
		.get(path)
		.and_then(|entry| entry.strip_prefix("100644 blob "))
		.with_context(|| format!("expected a regular file at {path}"))?;
	git(root, &["cat-file", "blob", id])
}

fn field<'a>(mut value: &'a Value, path: &[&str]) -> Option<&'a str> {
	for key in path {
		value = value.get(key)?;
	}

	value.as_str()
}

// Only the selected frontend's conventional source tree can qualify.
// An ambiguous package location or a non-standard layout needs review.
fn guest_prefix(
	root: &Path,
	files: &BTreeMap<String, String>,
	config: &Value,
	target: &Value,
) -> Result<Option<String>> {
	let Some(package) = field(target, &["frontend"])
		.and_then(|name| field(config, &["frontends", name, "package"]))
	else {
		return Ok(None);
	};

	if !package
		.bytes()
		.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
		|| package.is_empty()
	{
		return Ok(None);
	}
	let mut found = None;

	for dir in [package.to_owned(), format!("crates/{package}")] {
		let path = format!("{dir}/Cargo.toml");

		if files.contains_key(&path) {
			let manifest: Value = toml::from_str(&read(root, files, &path)?)?;

			if found.is_some() || field(&manifest, &["package", "name"]) != Some(package) {
				return Ok(None);
			}

			found = Some(format!("{dir}/src/"));
		}
	}

	Ok(found)
}

impl<'a> Snapshot<'a> {
	/// Resolve the target from this exact Git tree, even for archived builds.
	pub(super) fn resolved(&self, request: &Request) -> Result<leptoskit_config::LeptoskitConfig> {
		let mut config = self.config.clone();
		config["app"]["version"] = Value::String(self.build.version.clone());
		Self::resolve(config, request)
	}

	fn resolve(config: Value, request: &Request) -> Result<leptoskit_config::LeptoskitConfig> {
		let config: leptoskit_config::LeptoskitConfig = config.try_into()?;
		ensure!(
			!config.app.name.trim().is_empty(),
			"release evidence requires an explicit app name"
		);
		Ok(config.resolve_target(Some(&request.target))?)
	}

	pub(super) fn load(root: &Path, request: &Request, build: &'a Revision) -> Result<Self> {
		let files = tree(root, &build.commit)?;
		let mut config: Value = toml::from_str(&read(root, &files, "leptoskit.toml")?)?;
		let counter: serde_json::Value = serde_json::from_str(&read(root, &files, "build.json")?)?;
		ensure!(
			counter == serde_json::json!({"build":build.build}),
			"build.json does not match requested build"
		);
		ensure!(
			field(&config, &["app", "version"]) == Some(&build.version),
			"committed app version differs"
		);
		let target = config
			.get("targets")
			.and_then(|targets| targets.get(&request.target))
			.context("missing release target")?;
		ensure!(
			field(target, &["platform"]) == Some(&request.platform),
			"target platform differs"
		);
		let id = field(target, &["native", "package_id"])
			.or_else(|| field(&config, &["native", "package_id"]));

		ensure!(id == Some(&request.app_id), "target package ID differs");
		let guest = guest_prefix(root, &files, &config, target)?;
		let enabled = if target.get("codepush").is_some() {
			let policy = Self::resolve(config.clone(), request)?.codepush;

			if let Some(track) = policy.native_track {
				ensure!(
					track.distribution == request.distribution,
					"target code push distribution differs from the release request"
				);
			}

			policy.enabled
		} else {
			// Legacy plans without receipts can describe older configurations
			// that predate the current full build contract.
			config
				.get("codepush")
				.and_then(|cp| cp.get("enabled"))
				.and_then(Value::as_bool)
				== Some(true)
		};

		config["app"]["version"] = Value::String(String::new());
		Ok(Self {
			build,
			files,
			config,
			guest,
			enabled,
		})
	}

	// Only normalize the app's own version fields and workspace path
	// packages. Registry/git versions, checksums and dependency edges stay.
	fn cargo_changed(&self, root: &Path, path: &str, next: &Self) -> Result<bool> {
		let old: Value = toml::from_str(&read(root, &self.files, path)?)?;
		let mut new: Value = toml::from_str(&read(root, &next.files, path)?)?;
		let normalize = |before: &Value, after: &mut Value| {
			if field(before, &["version"]) == Some(&self.build.version)
				&& field(after, &["version"]) == Some(&next.build.version)
			{
				after["version"] = before["version"].clone();
			}
		};

		if path == "Cargo.lock" {
			let before = old
				.get("package")
				.and_then(Value::as_array)
				.context("invalid Cargo.lock")?;
			let after = new
				.get_mut("package")
				.and_then(Value::as_array_mut)
				.context("invalid Cargo.lock")?;

			for (previous, package) in before.iter().zip(after) {
				if package.get("source").is_none() && package.get("checksum").is_none() {
					normalize(previous, package);
				}
			}
		} else {
			if let (Some(a), Some(b)) = (old.get("package"), new.get_mut("package")) {
				normalize(a, b);
			}
			if let (Some(a), Some(b)) = (
				old.get("workspace").and_then(|w| w.get("package")),
				new.get_mut("workspace").and_then(|w| w.get_mut("package")),
			) {
				normalize(a, b);
			}
		}

		Ok(old != new)
	}
}

#[derive(Default)]
pub(super) struct Changes {
	pub native: bool,
	pub unknown: bool,
	pub guest: bool,
}

fn ancestor(root: &Path, before: &Snapshot<'_>, after: &Snapshot<'_>) -> Result<()> {
	git(
		root,
		&[
			"merge-base",
			"--is-ancestor",
			&before.build.commit,
			&after.build.commit,
		],
	)
	.context("expected shipped, previous and candidate commits in ancestry order")?;
	Ok(())
}

pub(super) fn compare(
	root: &Path,
	base: &Snapshot<'_>,
	previous: Option<&Snapshot<'_>>,
	next: &Snapshot<'_>,
) -> Result<Changes> {
	if let Some(prior) = previous {
		ancestor(root, base, prior)?;
	}

	let last = previous.unwrap_or(base);
	ancestor(root, last, next)?;
	let mut changes = Changes {
		native: base.config != next.config,
		..Changes::default()
	};
	let paths: BTreeSet<_> = base.files.keys().chain(next.files.keys()).collect();
	let bookkeeping = monochange::bookkeeping(root, base, last, next)?;

	for path in paths {
		let before = base.files.get(path);
		let after = next.files.get(path);

		if before == after {
			continue;
		}

		if [before, after]
			.into_iter()
			.flatten()
			.any(|entry| !entry.starts_with("100644 blob "))
		{
			changes.native = true;

			continue;
		}
		let rust = Path::new(path).extension().is_some_and(|ext| ext == "rs");

		match path.as_str() {
			"leptoskit.toml" | "build.json" => {}
			"Cargo.toml" | "Cargo.lock" => {
				changes.native |=
					before.is_none() || after.is_none() || base.cargo_changed(root, path, next)?;
			}

			_ if bookkeeping.contains(path)
				&& (!path.starts_with(".changeset/") || after.is_none())
				&& (!path.starts_with("docs/release-notes/") || before.is_none()) => {}

			_ if native_path(path) => changes.native = true,

			_ if rust
				&& base.guest == next.guest
				&& base
					.guest
					.as_ref()
					.is_some_and(|prefix| path.starts_with(prefix)) =>
			{
				changes.guest |= last.files.get(path) != after;
			}

			_ if rust => changes.native = true,
			_ => changes.unknown = true,
		}
	}

	Ok(changes)
}

fn native_path(path: &str) -> bool {
	let lower = path.to_ascii_lowercase();
	let name = lower.rsplit('/').next().unwrap_or_default();
	lower.split('/').any(|part| {
		matches!(
			part.strip_suffix(".rs").unwrap_or(part),
			"android"
				| "ios" | "macos"
				| "linux" | "windows"
				| "platforms"
				| "native" | "host"
				| "abi" | "ffi"
				| "bridge" | "plugin"
				| "plugins" | "modules"
				| "migrations"
				| "permissions"
				| "entitlements"
				| ".cargo"
		)
	}) || matches!(
		name,
		"cargo.toml"
			| "build.rs"
			| "podfile"
			| "package.swift"
			| "package.resolved"
			| "package.json"
			| "pnpm-lock.yaml"
			| "package-lock.json"
			| "androidmanifest.xml"
			| "rust-toolchain"
			| "rust-toolchain.toml"
			| "cmakelists.txt"
	) || name.contains("entitlement")
		|| name.contains("permission")
		|| matches!(
			name.rsplit('.').next(),
			Some(
				"lock"
					| "lockfile" | "swift"
					| "kt" | "kts" | "java"
					| "gradle" | "plist"
					| "pbxproj" | "xcconfig"
					| "h" | "m" | "mm"
					| "c" | "cc" | "cpp"
					| "so" | "a" | "dylib"
					| "jar" | "aar" | "dll"
					| "wasm" | "sql"
			)
		)
}
