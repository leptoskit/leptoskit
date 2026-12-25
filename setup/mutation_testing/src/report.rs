//! Turning the results of one or more runs into a report.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::run::Mutant;
use crate::run::PLAN;
use crate::run::Plan;

/// How many mutants the report names for one package. The results keep them
/// all.
const NAMED: usize = 50;

/// Where the report's links to the source go: `https://github.com/<owner>/
/// <repository>/blob/<revision>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source(pub String);

/// What the tests made of the mutants of every package.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
	packages: BTreeMap<String, PackageResult>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct PackageResult {
	planned: usize,
	candidates: usize,
	left_out: usize,
	skipped: Option<String>,
	caught: usize,
	missed: Vec<Mutant>,
	timeout: usize,
	unviable: usize,
	/// The package's tests failed before anything was changed.
	baseline_failed: bool,
}

impl PackageResult {
	fn finished(&self) -> usize {
		self.caught + self.missed.len() + self.timeout + self.unviable
	}

	/// The share of mutants that the tests noticed. A test that hangs is one
	/// that noticed, and a mutant that doesn't compile says nothing.
	fn score(&self) -> Option<usize> {
		let noticed = self.caught + self.timeout;

		(noticed * 100).checked_div(noticed + self.missed.len())
	}
}

/// The `outcomes.json` that cargo-mutants rewrites after each mutant.
#[derive(Debug, Deserialize)]
struct Outcomes {
	outcomes: Vec<Outcome>,
}

#[derive(Debug, Deserialize)]
struct Outcome {
	scenario: Scenario,
	summary: Summary,
}

#[derive(Debug, Deserialize)]
enum Scenario {
	Baseline,
	Mutant(Mutant),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum Summary {
	Success,
	CaughtMutant,
	MissedMutant,
	Unviable,
	Failure,
	Timeout,
}

impl Report {
	/// Adds the plan and the results that one run left in `directory`. Shards
	/// of a package add up.
	pub fn add(&mut self, directory: &Path) -> Result<(), String> {
		let plan: Plan = read_json(&directory.join(PLAN))?;

		for package in plan.packages {
			let outcomes = directory
				.join(&package.name)
				.join("mutants.out")
				.join("outcomes.json");
			let result = self.packages.entry(package.name).or_default();
			result.planned += package.planned;
			result.candidates = result.candidates.max(package.candidates);
			result.left_out = result.left_out.max(package.left_out);
			result.skipped = package.skipped;

			if outcomes.is_file() {
				result.add(read_json(&outcomes)?);
			}
		}

		Ok(())
	}

	/// Whether every mutant was tested and noticed.
	pub fn is_clean(&self) -> bool {
		self.packages.values().all(|package| {
			package.skipped.is_some()
				|| (!package.baseline_failed
					&& package.missed.is_empty()
					&& package.finished() == package.planned)
		})
	}

	pub fn markdown(&self, source: Option<&Source>) -> String {
		let mut text = String::from("## Mutation testing\n\n");
		let planned: usize = self.packages.values().map(|package| package.planned).sum();

		if planned == 0
			&& self
				.packages
				.values()
				.all(|package| package.skipped.is_none())
		{
			text.push_str("No code to test: nothing changed that this machine builds.\n");

			return text;
		}

		self.write_summary(&mut text);
		self.write_table(&mut text);
		self.write_notes(&mut text);

		for (name, package) in &self.packages {
			write_missed(&mut text, name, package, source);
		}

		text
	}

	fn write_summary(&self, text: &mut String) {
		let missed: usize = self
			.packages
			.values()
			.map(|package| package.missed.len())
			.sum();
		let finished: usize = self.packages.values().map(PackageResult::finished).sum();
		let summary = match missed {
			0 if finished == 0 => "Nothing was tested.".to_owned(),
			0 => "The tests noticed every change that was tried.".to_owned(),
			1 => "**1 change to the code went unnoticed by the tests.**".to_owned(),
			_ => format!("**{missed} changes to the code went unnoticed by the tests.**"),
		};
		let _ = writeln!(text, "{summary}\n");
	}

	fn write_table(&self, text: &mut String) {
		text.push_str(
			"| Package | Noticed | Unnoticed | Hung | Didn't compile | Tested | Score |\n\
			 | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n",
		);

		for (name, package) in &self.packages {
			if package.skipped.is_some() {
				continue;
			}

			let score = package
				.score()
				.map_or_else(|| "–".to_owned(), |score| format!("{score}%"));
			let _ = writeln!(
				text,
				"| `{name}` | {} | {} | {} | {} | {} of {} | {score} |",
				package.caught,
				package.missed.len(),
				package.timeout,
				package.unviable,
				package.finished(),
				package.candidates,
			);
		}

		text.push('\n');
	}

	/// What the numbers leave out.
	fn write_notes(&self, text: &mut String) {
		let mut notes = Vec::new();

		for (name, package) in &self.packages {
			if let Some(reason) = &package.skipped {
				notes.push(format!(
					"`{name}` wasn't tested, because {reason}. Try it with `devenv shell -- test:mutants package {name} --limit 20`."
				));

				continue;
			}

			if package.baseline_failed {
				notes.push(format!(
					"`{name}` wasn't tested, because its tests fail before anything is changed."
				));
			} else if package.finished() < package.planned {
				notes.push(format!(
					"`{name}` stopped after {} of the {} mutants it was going to test.",
					package.finished(),
					package.planned
				));
			}

			if package.left_out > 0 {
				notes.push(format!(
					"`{name}` has {} more in tests or in code that this machine doesn't build, so they weren't tried.",
					package.left_out
				));
			}
		}

		for note in &notes {
			let _ = writeln!(text, "- {note}");
		}

		if !notes.is_empty() {
			text.push('\n');
		}
	}
}

impl PackageResult {
	fn add(&mut self, outcomes: Outcomes) {
		for outcome in outcomes.outcomes {
			match (outcome.scenario, outcome.summary) {
				(Scenario::Baseline, summary) => {
					self.baseline_failed |= summary != Summary::Success;
				}
				(Scenario::Mutant(_), Summary::CaughtMutant) => self.caught += 1,
				(Scenario::Mutant(mutant), Summary::MissedMutant) => self.missed.push(mutant),
				(Scenario::Mutant(_), Summary::Timeout) => self.timeout += 1,
				(Scenario::Mutant(_), _) => self.unviable += 1,
			}
		}
	}
}

fn write_missed(text: &mut String, name: &str, package: &PackageResult, source: Option<&Source>) {
	if package.missed.is_empty() {
		return;
	}

	let _ = writeln!(
		text,
		"<details><summary>Unnoticed in <code>{name}</code></summary>\n"
	);

	for mutant in package.missed.iter().take(NAMED) {
		let line = mutant.span.start.line;
		let place = format!("`{}:{line}`", mutant.file);
		let place = source.map_or_else(
			|| place.clone(),
			|Source(source)| format!("[{place}]({source}/{}#L{line})", link_path(&mutant.file)),
		);
		let _ = writeln!(text, "- {place} {}", code(change(&mutant.name)));
	}

	if let Some(more) = package
		.missed
		.len()
		.checked_sub(NAMED)
		.filter(|more| *more > 0)
	{
		let _ = writeln!(text, "- and {more} more, in the run's results");
	}

	text.push_str("\n</details>\n\n");
}

/// The change without its place: a name is `file:line:column: change`.
fn change(name: &str) -> &str {
	name.splitn(4, ':').nth(3).unwrap_or(name).trim()
}

/// Code that may hold a backtick of its own.
fn code(text: &str) -> String {
	if text.contains('`') {
		format!("`` {text} ``")
	} else {
		format!("`{text}`")
	}
}

/// Route files have brackets in their names, which end a Markdown link.
fn link_path(path: &str) -> String {
	path.replace('(', "%28")
		.replace(')', "%29")
		.replace('[', "%5B")
		.replace(']', "%5D")
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
	let json = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;

	serde_json::from_str(&json).map_err(|error| format!("{}: {error}", path.display()))
}
