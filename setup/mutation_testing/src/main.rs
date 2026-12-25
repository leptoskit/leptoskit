//! `mutation_testing`: changes the code a little at a time and says which
//! changes no test notices.
//!
//! Exits 0 when the run finished, 1 with `--strict` when a change went
//! unnoticed or untested, and 2 when the run itself failed.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::ExitCode;

use mutation_testing::report::Report;
use mutation_testing::report::Source;
use mutation_testing::run;
use mutation_testing::run::Options;
use mutation_testing::run::Scope;

const USAGE: &str = "\
usage: mutation_testing changed [--base <rev>] [options]
       mutation_testing package <name>... [options]
       mutation_testing report <directory>... [--markdown <file>] [--strict]

  changed   test the Rust code under crates/ that differs from the merge base
            with <rev> (default origin/main), uncommitted changes included
  package   test all the code of these packages
  report    write one report for finished runs, such as the shards of one

options:
  --limit <n>        test at most <n> mutants of each package, spread over it
  --shard <k/n>      test part <k> of <n>, counting from 0
  --jobs <n>         test <n> mutants at once, each in its own copy
  --list             only say how many mutants there are
  --in-place         change this checkout instead of a copy (for CI)
  --output <dir>     where the results go (default target/mutants)
  --markdown <file>  append the report to <file>, such as $GITHUB_STEP_SUMMARY
  --strict           exit 1 when a change went unnoticed or untested
";

enum Task {
	Run(Options),
	Report(Vec<PathBuf>),
}

struct Arguments {
	task: Task,
	markdown: Option<PathBuf>,
	strict: bool,
}

impl Arguments {
	/// Reads every option for every command, because the ones that a command
	/// has no use for do no harm. The two that would be ignored, `--base` and
	/// one of `--limit` and `--shard`, are errors.
	fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
		let command = args.next().ok_or("a command is required")?;
		let mut names = Vec::new();
		let mut base = None;
		let mut markdown = None;
		let mut strict = false;
		let mut options = Options {
			scope: Scope::Packages(Vec::new()),
			limit: None,
			shard: None,
			jobs: None,
			in_place: false,
			list: false,
			output: PathBuf::from("target/mutants"),
		};

		while let Some(argument) = args.next() {
			let mut value = || {
				args.next()
					.ok_or_else(|| format!("{argument} needs a value"))
			};

			match argument.as_str() {
				"--base" => base = Some(value()?),
				"--limit" => options.limit = Some(count(&argument, &value()?)?),
				"--shard" => options.shard = Some(value()?.parse()?),
				"--jobs" => options.jobs = Some(count(&argument, &value()?)?),
				"--list" => options.list = true,
				"--in-place" => options.in_place = true,
				"--output" => options.output = PathBuf::from(value()?),
				"--markdown" => markdown = Some(PathBuf::from(value()?)),
				"--strict" => strict = true,
				flag if flag.starts_with('-') => {
					return Err(format!("unknown argument `{flag}`"));
				}
				_ => names.push(argument),
			}
		}

		if options.limit.is_some() && options.shard.is_some() {
			return Err("--limit and --shard both pick a part of the mutants: use one".into());
		}

		Ok(Self {
			task: task(&command, names, base, options)?,
			markdown,
			strict,
		})
	}
}

/// What `command` does with the names and options after it.
fn task(
	command: &str,
	names: Vec<String>,
	base: Option<String>,
	mut options: Options,
) -> Result<Task, String> {
	if base.is_some() && command != "changed" {
		return Err("--base only goes with `changed`".into());
	}

	match (command, names.first()) {
		("changed", None) => {
			options.scope = Scope::Changed {
				base: base.unwrap_or_else(|| "origin/main".to_owned()),
			};
			Ok(Task::Run(options))
		}
		("changed", Some(name)) => Err(format!("`changed` takes no names, but got `{name}`")),
		("package" | "report", None) => Err(format!("`{command}` needs a name")),
		("package", Some(_)) => {
			options.scope = Scope::Packages(names);
			Ok(Task::Run(options))
		}
		("report", Some(_)) => Ok(Task::Report(names.into_iter().map(PathBuf::from).collect())),
		(other, _) => Err(format!("unknown command `{other}`")),
	}
}

/// A number of things, of which there has to be one at least.
fn count(flag: &str, text: &str) -> Result<usize, String> {
	text.parse()
		.ok()
		.filter(|count| *count > 0)
		.ok_or_else(|| format!("{flag} needs a number above 0, not `{text}`"))
}

fn main() -> ExitCode {
	let arguments = match Arguments::parse(std::env::args().skip(1)) {
		Ok(arguments) => arguments,
		Err(error) => {
			eprintln!("mutation_testing: {error}\n\n{USAGE}");

			return ExitCode::from(2);
		}
	};

	match execute(&arguments) {
		Ok(true) => ExitCode::SUCCESS,
		Ok(false) => ExitCode::FAILURE,
		Err(error) => {
			eprintln!("mutation_testing: {error}");
			ExitCode::from(2)
		}
	}
}

/// Whether the run passes.
fn execute(arguments: &Arguments) -> Result<bool, String> {
	let mut report = Report::default();

	match &arguments.task {
		Task::Run(options) => {
			let root = repository_root()?;
			run::run(&root, options)?;

			if options.list {
				return Ok(true);
			}

			report.add(&root.join(&options.output))?;
		}
		Task::Report(directories) => {
			for directory in directories {
				report.add(directory)?;
			}
		}
	}

	let markdown = report.markdown(source_on_github().as_ref());
	println!("\n{markdown}");

	if let Some(path) = &arguments.markdown {
		append(path, &markdown)?;
	}

	Ok(!arguments.strict || report.is_clean())
}

fn repository_root() -> Result<PathBuf, String> {
	let output = Command::new("git")
		.args(["rev-parse", "--show-toplevel"])
		.output()
		.map_err(|error| format!("git: {error}"))?;

	if !output.status.success() {
		return Err("this isn't a git checkout".into());
	}

	Ok(PathBuf::from(
		String::from_utf8_lossy(&output.stdout).trim(),
	))
}

/// Where the source is on GitHub, inside a workflow run.
fn source_on_github() -> Option<Source> {
	let variable = |name| std::env::var(name).ok().filter(|value| !value.is_empty());

	Some(Source(format!(
		"{}/{}/blob/{}",
		variable("GITHUB_SERVER_URL")?,
		variable("GITHUB_REPOSITORY")?,
		variable("GITHUB_SHA")?
	)))
}

fn append(path: &Path, text: &str) -> Result<(), String> {
	OpenOptions::new()
		.create(true)
		.append(true)
		.open(path)
		.and_then(|mut file| file.write_all(text.as_bytes()))
		.map_err(|error| format!("{}: {error}", path.display()))
}
