//! Choosing the mutants of each package and running them.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use serde::Deserialize;
use serde::Serialize;

use crate::left_out::LeftOut;
use crate::predicate::Target;

/// The file that says what a run set out to test, beside its results.
pub const PLAN: &str = "plan.json";

/// The file with the changes of a branch, for `cargo mutants --in-diff`.
const DIFF: &str = "changes.diff";

/// What to test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
	/// The lines that differ from the merge base with this revision.
	Changed {
		base: String,
	},
	Packages(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
	pub scope: Scope,
	/// Test at most this many mutants of a package, spread over its code.
	pub limit: Option<usize>,
	/// Test one part of each package, as `index/count`.
	pub shard: Option<Shard>,
	pub jobs: Option<usize>,
	/// Change the checkout itself instead of a copy of it.
	pub in_place: bool,
	/// Only say what would be tested.
	pub list: bool,
	pub output: PathBuf,
}

/// One of `count` parts, counting from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shard {
	pub index: usize,
	pub count: usize,
}

impl Shard {
	/// How many of `total` mutants fall in this part. cargo-mutants deals them
	/// out one at a time with `--sharding round-robin`.
	fn share_of(self, total: usize) -> usize {
		(self.index..total).step_by(self.count).len()
	}

	/// The first of as many parts as keep each within `limit`.
	fn within(limit: usize, total: usize) -> Option<Self> {
		(total > limit).then(|| Self {
			index: 0,
			count: total.div_ceil(limit),
		})
	}
}

impl std::str::FromStr for Shard {
	type Err = String;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		text.split_once('/')
			.and_then(|(index, count)| {
				Some(Self {
					index: index.parse().ok()?,
					count: count.parse().ok()?,
				})
			})
			.filter(|shard| shard.index < shard.count)
			.ok_or_else(|| format!("`{text}` isn't a part such as 0/4"))
	}
}

impl std::fmt::Display for Shard {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(formatter, "{}/{}", self.index, self.count)
	}
}

/// What a run set out to test.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
	pub packages: Vec<PackagePlan>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagePlan {
	pub name: String,
	/// The mutants that this run tests.
	pub planned: usize,
	/// The mutants that it could test: more than `planned` for a sample or a
	/// shard.
	pub candidates: usize,
	/// The mutants left out because this machine doesn't build their code, or
	/// because it's the code of a test.
	pub left_out: usize,
	/// Why none of the package's mutants run, when that's a choice.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub skipped: Option<String>,
}

/// One entry of `cargo mutants --list --json`, and of its results.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Mutant {
	pub name: String,
	pub file: String,
	pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Span {
	pub start: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Position {
	pub line: usize,
}

#[derive(Debug, Deserialize)]
struct Metadata {
	packages: Vec<Package>,
}

#[derive(Debug, Clone, Deserialize)]
struct Package {
	name: String,
	manifest_path: PathBuf,
	targets: Vec<CargoTarget>,
}

#[derive(Debug, Clone, Deserialize)]
struct CargoTarget {
	kind: Vec<String>,
	src_path: PathBuf,
}

impl Package {
	fn directory(&self) -> &Path {
		self.manifest_path.parent().unwrap_or(Path::new(""))
	}

	/// What of the package this machine doesn't build.
	fn left_out(&self, target: &Target) -> LeftOut {
		let mut left_out = LeftOut::default();
		let is_product = |kind: &String| {
			matches!(
				kind.as_str(),
				"lib" | "rlib" | "cdylib" | "dylib" | "staticlib" | "proc-macro" | "bin"
			)
		};

		for cargo_target in &self.targets {
			if cargo_target.kind.iter().any(is_product) {
				left_out.add_target(&cargo_target.src_path, target);
			}
		}

		left_out
	}
}

/// Runs cargo-mutants for every package in scope, one after the other, and
/// leaves the plan and the results in `options.output`.
pub fn run(root: &Path, options: &Options) -> Result<Plan, String> {
	let output = root.join(&options.output);
	fs::create_dir_all(&output).map_err(|error| format!("{}: {error}", output.display()))?;
	let session = Session {
		root,
		options,
		target: Target::parse(&capture(root, "rustc", &["--print", "cfg"])?),
		diff: match &options.scope {
			Scope::Changed { base } => Some(write_diff(root, base, &output)?),
			Scope::Packages(_) => None,
		},
		output,
	};
	let mut plan = Plan::default();
	let mut selections = Vec::new();

	for package in session.packages()? {
		let (package_plan, arguments) = session.select(&package)?;
		eprintln!("{}", describe(&package_plan));

		if package_plan.planned > 0 && package_plan.skipped.is_none() {
			selections.push((package.name.clone(), arguments));
		}

		plan.packages.push(package_plan);
	}

	// Written before the tests run, so a run that is stopped can still say how
	// much of it is missing.
	session.write_plan(&plan)?;

	if !options.list {
		for (package, arguments) in &selections {
			session.test(package, arguments)?;
		}
	}

	Ok(plan)
}

struct Session<'a> {
	root: &'a Path,
	options: &'a Options,
	target: Target,
	diff: Option<PathBuf>,
	output: PathBuf,
}

impl Session<'_> {
	/// The packages in scope, in the workspace's order.
	fn packages(&self) -> Result<Vec<Package>, String> {
		let metadata = capture(
			self.root,
			"cargo",
			&["metadata", "--locked", "--no-deps", "--format-version", "1"],
		)?;
		let metadata: Metadata =
			serde_json::from_str(&metadata).map_err(|error| format!("cargo metadata: {error}"))?;
		let names = match &self.options.scope {
			Scope::Packages(names) => names.iter().cloned().collect(),
			Scope::Changed { base } => {
				let files = changed_files(self.root, base)?;
				changed_packages(self.root, &metadata.packages, &files)
			}
		};
		let known: BTreeSet<_> = metadata
			.packages
			.iter()
			.map(|package| package.name.as_str())
			.collect();

		if let Some(unknown) = names.iter().find(|name| !known.contains(name.as_str())) {
			return Err(format!("no workspace package is named `{unknown}`"));
		}

		Ok(metadata
			.packages
			.into_iter()
			.filter(|package| names.contains(&package.name))
			.collect())
	}

	/// The mutants of a package to test, and the arguments that select them.
	fn select(&self, package: &Package) -> Result<(PackagePlan, Vec<String>), String> {
		let mut arguments = vec!["--package".to_owned(), package.name.clone()];

		if let Some(diff) = &self.diff {
			arguments.extend(["--in-diff".to_owned(), diff.display().to_string()]);
		}

		let mut listing = vec!["mutants", "--list", "--json"];
		listing.extend(arguments.iter().map(String::as_str));
		let listed = capture(self.root, "cargo", &listing)?;
		let mutants = parse_list(&listed)?;
		let untestable = package.left_out(&self.target);
		let (left_out, candidates): (Vec<_>, Vec<_>) = mutants.iter().partition(|mutant| {
			untestable.contains(&self.root.join(&mutant.file), mutant.span.start.line)
		});
		arguments.extend(
			exclusions(&left_out)
				.into_iter()
				.map(|pattern| format!("--exclude-re={pattern}")),
		);
		let shard = self.options.shard.or_else(|| {
			self.options
				.limit
				.and_then(|limit| Shard::within(limit, candidates.len()))
		});

		if let Some(shard) = shard {
			arguments.push(format!("--shard={shard}"));
			arguments.push("--sharding=round-robin".to_owned());
		}

		let skipped = match self.options.scope {
			Scope::Changed { .. } => slow_package(&package.name),
			Scope::Packages(_) => None,
		};

		Ok((
			PackagePlan {
				name: package.name.clone(),
				planned: shard.map_or(candidates.len(), |shard| shard.share_of(candidates.len())),
				candidates: candidates.len(),
				left_out: left_out.len(),
				skipped,
			},
			arguments,
		))
	}

	fn test(&self, package: &str, arguments: &[String]) -> Result<(), String> {
		let mut command = Command::new("cargo");
		command
			.current_dir(self.root)
			.arg("mutants")
			.args(arguments)
			.arg("--output")
			.arg(self.output.join(package))
			// Nobody steps through a mutant, and debug information is half of
			// the time it takes to link one.
			.env("CARGO_PROFILE_DEV_DEBUG", "0")
			.env("CARGO_PROFILE_TEST_DEBUG", "0");

		if self.options.in_place {
			command.arg("--in-place");
		}

		if let Some(jobs) = self.options.jobs {
			command.arg(format!("--jobs={jobs}"));
		}

		fs::create_dir_all(self.output.join(package))
			.map_err(|error| format!("{}: {error}", self.output.display()))?;
		let status = command
			.status()
			.map_err(|error| format!("cargo mutants: {error}"))?;

		match status.code() {
			// All caught, some missed, some timed out, and tests that failed
			// before any change: the report tells these apart.
			Some(0 | 2 | 3 | 4) => Ok(()),
			_ => Err(format!("cargo mutants stopped in {package}: {status}")),
		}
	}

	fn write_plan(&self, plan: &Plan) -> Result<(), String> {
		let path = self.output.join(PLAN);
		let json = serde_json::to_string_pretty(plan).map_err(|error| error.to_string())?;

		fs::write(&path, json).map_err(|error| format!("{}: {error}", path.display()))
	}
}

/// Packages whose tests take too long to repeat for every mutant of a pull
/// request, from `slow_packages.txt`.
fn slow_package(name: &str) -> Option<String> {
	include_str!("../slow_packages.txt")
		.lines()
		.filter(|line| !line.starts_with('#'))
		.filter_map(|line| line.split_once(':'))
		.find(|(package, _)| *package == name)
		.map(|(_, reason)| reason.trim().to_owned())
}

/// `cargo mutants` prints nothing at all when a diff touches no code that it
/// could change.
fn parse_list(json: &str) -> Result<Vec<Mutant>, String> {
	if json.trim().is_empty() {
		return Ok(Vec::new());
	}

	serde_json::from_str(json).map_err(|error| format!("cargo mutants --list: {error}"))
}

/// One pattern per file that matches the names of these mutants, which start
/// with `path/to/file.rs:line:column:`.
fn exclusions(mutants: &[&Mutant]) -> Vec<String> {
	let mut lines: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();

	for mutant in mutants {
		lines
			.entry(&mutant.file)
			.or_default()
			.insert(mutant.span.start.line);
	}

	lines
		.into_iter()
		.map(|(file, lines)| {
			let lines: Vec<_> = lines.iter().map(ToString::to_string).collect();

			format!("^{}:({}):", escape(file), lines.join("|"))
		})
		.collect()
}

/// Escapes a path for a regular expression. Route files are named like
/// `[org].rs` and `(console)`.
fn escape(path: &str) -> String {
	let mut escaped = String::with_capacity(path.len());

	for character in path.chars() {
		if !(character.is_alphanumeric() || matches!(character, '/' | '_' | '-')) {
			escaped.push('\\');
		}

		escaped.push(character);
	}

	escaped
}

/// The merge base with `base`, so that work merged since the branch started
/// doesn't count as the branch's.
fn merge_base(root: &Path, base: &str) -> Result<String, String> {
	Ok(capture(root, "git", &["merge-base", base, "HEAD"])?
		.trim()
		.to_owned())
}

/// Writes the branch's changes to `output`, uncommitted ones included. A new
/// file counts once git knows about it.
fn write_diff(root: &Path, base: &str, output: &Path) -> Result<PathBuf, String> {
	let base = merge_base(root, base)?;
	let diff = capture(
		root,
		"git",
		&[
			"-c",
			"core.quotePath=false",
			"diff",
			"--no-color",
			"--no-ext-diff",
			"--no-textconv",
			"--src-prefix=a/",
			"--dst-prefix=b/",
			&base,
			"--",
			"*.rs",
		],
	)?;
	let path = output.join(DIFF);
	fs::write(&path, diff).map_err(|error| format!("{}: {error}", path.display()))?;

	Ok(path)
}

/// The Rust files that the branch changes or adds.
fn changed_files(root: &Path, base: &str) -> Result<Vec<PathBuf>, String> {
	let base = merge_base(root, base)?;
	let names = capture(
		root,
		"git",
		&[
			"-c",
			"core.quotePath=false",
			"diff",
			"--name-only",
			"--no-ext-diff",
			"--diff-filter=d",
			&base,
			"--",
			"*.rs",
		],
	)?;

	Ok(names.lines().map(PathBuf::from).collect())
}

/// The packages that own these files: each file's closest package directory.
/// Only `crates/` counts, which is what ships.
fn changed_packages(root: &Path, packages: &[Package], files: &[PathBuf]) -> BTreeSet<String> {
	files
		.iter()
		.filter(|file| file.starts_with("crates"))
		.filter_map(|file| {
			let file = root.join(file);
			packages
				.iter()
				.filter(|package| file.starts_with(package.directory()))
				.max_by_key(|package| package.directory().components().count())
		})
		.map(|package| package.name.clone())
		.collect()
}

fn describe(plan: &PackagePlan) -> String {
	let PackagePlan {
		name,
		planned,
		candidates,
		left_out,
		skipped,
	} = plan;
	let mut line = match skipped {
		Some(reason) => format!("{name}: none of {candidates} mutants, because {reason}"),
		None if planned == candidates => format!("{name}: {planned} mutants"),
		None => format!("{name}: {planned} of {candidates} mutants"),
	};

	if *left_out > 0 {
		let _ = write!(line, " (and {left_out} that this machine can't test)");
	}

	line
}

/// Runs a program and returns what it prints. Its messages go to the terminal.
fn capture(directory: &Path, program: &str, arguments: &[&str]) -> Result<String, String> {
	let output = Command::new(program)
		.args(arguments)
		.current_dir(directory)
		.stderr(Stdio::inherit())
		.output()
		.map_err(|error| format!("{program}: {error}"))?;

	if !output.status.success() {
		return Err(format!(
			"`{program} {}` failed: {}",
			arguments.first().copied().unwrap_or_default(),
			output.status
		));
	}

	String::from_utf8(output.stdout).map_err(|error| format!("{program}: {error}"))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn mutant(file: &str, line: usize) -> Mutant {
		Mutant {
			name: format!("{file}:{line}:3: replace + with -"),
			file: file.to_owned(),
			span: Span {
				start: Position { line },
			},
		}
	}

	#[test]
	fn a_shard_is_a_part_of_a_whole() {
		assert_eq!("1/4".parse(), Ok(Shard { index: 1, count: 4 }));

		for wrong in ["4/4", "0/0", "1", "a/b", "-1/2"] {
			assert!(wrong.parse::<Shard>().is_err(), "{wrong}");
		}
	}

	#[test]
	fn shards_add_up_to_every_mutant() {
		for total in [0, 1, 7, 8, 9] {
			let shares: Vec<_> = (0..4)
				.map(|index| Shard { index, count: 4 }.share_of(total))
				.collect();

			assert_eq!(shares.iter().sum::<usize>(), total, "{total}: {shares:?}");
		}
	}

	#[test]
	fn a_limit_is_never_exceeded() {
		assert_eq!(Shard::within(10, 10), None);

		for total in [11, 19, 20, 21, 999] {
			let sample = Shard::within(10, total).unwrap();
			let share = sample.share_of(total);

			assert!((1..=10).contains(&share), "{share} of {total}");
		}
	}

	#[test]
	fn left_out_mutants_become_one_pattern_per_file() {
		let mutants = [
			mutant("crates/a/src/lib.rs", 12),
			mutant("crates/a/src/lib.rs", 3),
			mutant("crates/a/src/lib.rs", 12),
			mutant("crates/b/src/(console)/[org].rs", 1),
		];

		assert_eq!(
			exclusions(&mutants.iter().collect::<Vec<_>>()),
			[
				r"^crates/a/src/lib\.rs:(3|12):",
				r"^crates/b/src/\(console\)/\[org\]\.rs:(1):",
			]
		);
	}

	#[test]
	fn a_file_belongs_to_the_closest_package() {
		let package = |name: &str, directory: &str| Package {
			name: name.to_owned(),
			manifest_path: Path::new("/work").join(directory).join("Cargo.toml"),
			targets: Vec::new(),
		};
		let packages = [
			package("outer", "crates/outer"),
			package("fixture", "crates/outer/tests/fixture"),
			package("example", "examples/example"),
		];
		let files = [
			PathBuf::from("crates/outer/tests/fixture/src/lib.rs"),
			PathBuf::from("examples/example/src/main.rs"),
		];

		assert_eq!(
			changed_packages(Path::new("/work"), &packages, &files),
			BTreeSet::from(["fixture".to_owned()])
		);
	}

	#[test]
	fn a_list_can_be_empty() {
		assert_eq!(parse_list(""), Ok(Vec::new()));
		assert_eq!(parse_list("[]\n"), Ok(Vec::new()));
		assert!(parse_list("no").is_err());
	}

	#[test]
	fn slow_packages_say_why() {
		assert_eq!(
			slow_package("leptoskit_cli").as_deref(),
			Some("its tests build whole apps")
		);
		assert_eq!(slow_package("leptoskit_yoga"), None);
	}

	#[test]
	fn a_plan_says_what_it_leaves_out() {
		let plan = PackagePlan {
			name: "leptoskit_windows".into(),
			planned: 20,
			candidates: 22,
			left_out: 2202,
			skipped: None,
		};

		assert_eq!(
			describe(&plan),
			"leptoskit_windows: 20 of 22 mutants (and 2202 that this machine can't test)"
		);
		assert_eq!(
			describe(&PackagePlan {
				skipped: Some("it is slow".into()),
				left_out: 0,
				..plan
			}),
			"leptoskit_windows: none of 22 mutants, because it is slow"
		);
	}
}
