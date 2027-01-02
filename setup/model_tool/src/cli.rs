//! The recipe commands. Each prints one JSON object and exits 0, or 1 on a failure.
use crate::{
	bench,
	describe::{self, Example},
	evaluate,
	failure::{Code, Failure, Result, envelope},
	query::{self, Query},
	store::Store,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, process::ExitCode, str::FromStr};

const COMMANDS: [&str; 5] = ["describe", "check", "run", "query", "bench"];
const USAGE: &str = "describe [OPERATION] | check RECIPE | run RECIPE --out FOLDER [--parent \
	REVISION] | query FOLDER status|summary|budget|measure PART|changes [--from REVISION]|section \
	PART --axis x|y|z --at-mm N [--revision REVISION] | bench PARENT EDITED [--warmups N] \
	[--repetitions N]";

/// Words in order, and the values of the `--name value` options among them.
struct Words {
	plain: Vec<String>,
	options: BTreeMap<String, String>,
}

fn usage(message: impl Into<String>) -> Failure {
	Failure::new(Code::Usage, message, format!("use: {USAGE}"))
}

impl Words {
	fn parse(args: &[String]) -> Result<Self> {
		let mut words = Self {
			plain: Vec::new(),
			options: BTreeMap::new(),
		};
		let mut args = args.iter();

		while let Some(arg) = args.next() {
			let Some(name) = arg.strip_prefix("--") else {
				words.plain.push(arg.clone());
				continue;
			};
			let value = args
				.next()
				.ok_or_else(|| usage(format!("`--{name}` needs a value")))?;

			if words
				.options
				.insert(name.to_owned(), value.clone())
				.is_some()
			{
				return Err(usage(format!("`--{name}` is given twice")));
			}
		}

		Ok(words)
	}

	fn option<T: FromStr>(&mut self, name: &str) -> Result<Option<T>> {
		let Some(text) = self.options.remove(name) else {
			return Ok(None);
		};
		let value = text
			.parse()
			.map_err(|_| usage(format!("`--{name} {text}` is not a valid value")))?;
		Ok(Some(value))
	}

	fn required<T: FromStr>(&mut self, name: &str) -> Result<T> {
		self.option(name)?
			.ok_or_else(|| usage(format!("`--{name}` is required here")))
	}

	// Anything left over is a typo. Acting on half a command would hide it.
	fn done(self, taken: usize) -> Result<()> {
		if let Some(extra) = self.plain.get(taken) {
			return Err(usage(format!("unexpected `{extra}`")));
		}

		match self.options.keys().next() {
			Some(name) => Err(usage(format!("`--{name}` does not apply here"))),
			None => Ok(()),
		}
	}

	fn word(&self, index: usize, what: &str) -> Result<&str> {
		self.plain
			.get(index)
			.map(String::as_str)
			.ok_or_else(|| usage(format!("missing {what}")))
	}
}

fn ask(mut words: Words) -> Result<Value> {
	let folder = words.word(1, "the folder of an evaluation")?.to_owned();
	let revision: Option<String> = words.option("revision")?;
	let kind = words.word(2, "what to ask")?.to_owned();
	let (question, taken) = match kind.as_str() {
		"status" => (Query::Status, 3),
		"summary" => (Query::Summary, 3),
		"budget" => (Query::Budget, 3),
		"measure" => {
			let part = words.word(3, "the node or file to measure")?.to_owned();
			(Query::Measure { part }, 4)
		}
		"changes" => {
			let from = words.option("from")?;
			(Query::Changes { from }, 3)
		}
		"section" => {
			let part = words.word(3, "the node or file to cut")?.to_owned();
			let axis: String = words.required("axis")?;
			let axis = ["x", "y", "z"]
				.iter()
				.position(|name| *name == axis)
				.ok_or_else(|| usage("`--axis` is x, y or z"))?;
			let at_mm: f64 = words.required("at-mm")?;

			if !at_mm.is_finite() {
				return Err(usage("`--at-mm` must be a finite number of millimetres"));
			}

			(Query::Section { part, axis, at_mm }, 4)
		}
		other => return Err(usage(format!("there is no query `{other}`"))),
	};
	words.done(taken)?;
	query::answer(
		&Store::open(Path::new(&folder))?,
		revision.as_deref(),
		&question,
	)
}

fn dispatch(mut words: Words, examples: &[Example], fixed: &[&str]) -> Result<Value> {
	match words.word(0, "a command")? {
		"describe" => {
			let topic = words.plain.get(1).cloned();
			words.done(1 + usize::from(topic.is_some()))?;
			describe::answer(topic.as_deref(), examples)
		}
		"check" => {
			let recipe = words.word(1, "a recipe file")?.to_owned();
			words.done(2)?;
			evaluate::check(Path::new(&recipe))
		}
		"run" => {
			let recipe = words.word(1, "a recipe file")?.to_owned();
			let out: String = words.required("out")?;
			let parent: Option<String> = words.option("parent")?;
			words.done(2)?;
			evaluate::run(Path::new(&recipe), Path::new(&out), parent.as_deref())
		}
		"query" => ask(words),
		"bench" => {
			let parent = words.word(1, "the recipe to start from")?.to_owned();
			let edited = words.word(2, "the edited recipe")?.to_owned();
			let warmups = words.option("warmups")?.unwrap_or(bench::WARMUPS);
			let repetitions = words.option("repetitions")?.unwrap_or(bench::REPETITIONS);
			words.done(3)?;
			let turns = bench::Turns {
				warmups,
				repetitions,
			};
			bench::edit(Path::new(&parent), Path::new(&edited), turns)
		}
		other => {
			let known: Vec<_> = COMMANDS.iter().chain(fixed).collect();
			Err(usage(format!("there is no command `{other}`")).allowed(json!(known)))
		}
	}
}

/// What a recipe command answers. `None` when the first word is one of the `fixed`
/// commands, which the caller runs itself. Anything else, a mistyped command or none
/// at all, is answered here, so that every mistake gets a reply an agent can read.
pub fn reply(args: &[String], examples: &[Example], fixed: &[&str]) -> Option<Result<Value>> {
	if args
		.first()
		.is_some_and(|word| fixed.contains(&word.as_str()))
	{
		return None;
	}

	Some(Words::parse(args).and_then(|words| dispatch(words, examples, fixed)))
}

/// Runs a recipe command and prints its one reply.
pub fn run(args: &[String], examples: &[Example], fixed: &[&str]) -> Option<ExitCode> {
	let pretty = args.iter().any(|arg| arg == "--pretty");
	let args: Vec<_> = args
		.iter()
		.filter(|arg| *arg != "--pretty")
		.cloned()
		.collect();
	let outcome = reply(&args, examples, fixed)?;
	let reply = envelope(&outcome);

	if pretty {
		println!("{reply:#}");
	} else {
		println!("{reply}");
	}

	Some(if outcome.is_ok() {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	})
}
