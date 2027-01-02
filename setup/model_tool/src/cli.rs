//! The recipe commands. Each prints one JSON object and exits 0, or 1 on a failure.
use crate::{
	bake, bench, cloth,
	codec::Choice,
	describe::{self, Example},
	evaluate,
	failure::{Code, Failure, Result, envelope},
	picture,
	query::{self, Query, Shot},
	repro, serve,
	session::Session,
	store::Store,
};
use serde_json::{Value, json};
use std::{
	collections::{BTreeMap, BTreeSet},
	io::{self, BufRead, Write},
	path::Path,
	process::ExitCode,
	str::FromStr,
};

const COMMANDS: [&str; 9] = [
	"describe",
	"check",
	"run",
	"query",
	"bake",
	"cloth",
	"bench",
	"reproducibility",
	SERVE,
];
const SERVE: &str = "serve";
const USAGE: &str = "describe [TOPIC] | check RECIPE [--encoder direct|libktx] | run RECIPE --out FOLDER \
	[--parent REVISION] [--encoder direct|libktx] | query FOLDER status|summary|budget|measure PART|changes [--from REVISION]|section \
	PART --axis x|y|z --at-mm N|picture PART --camera FILE [--clay]|silhouette PART --camera \
	FILE|difference PART --camera FILE [--from REVISION] [--threshold N] [--clay]|turntable PART \
	--camera FILE --views N [--clay] [--revision REVISION] | query coverage [--file PNG] [--size N] \
	[--mode naive|preserved|compare] [--cutoff F] [--min-mip N] [--max-drift-pp F] | bake --out FOLDER \
	[--fixture patch|task-k|card | --high FILE --low FILE] [--size N] [--ao-rays N] [--ao-radius-m F] \
	[--cage-m F] [--padding-px N] [--cutoff F] [--ktx2] | cloth [--out FOLDER] [--fixture seated|penetrating|self-crossing] \
	[--frames N] [--substeps N] [--gap-mm F] [--self-gap-mm F] [--clearance-mm F] | bench PARENT EDITED \
	[--encoder direct|libktx] [--warmups N] [--repetitions N] | bench FOLDER PART --camera FILE [--clay] \
	[--revision REVISION] [--warmups N] [--repetitions N] | bench visibility|fit|bake|cloth [--warmups N] \
	[--repetitions N] [--ktx2] | reproducibility [--wasm FILE] | serve";
// Options that stand alone. Every other `--name` takes the word after it.
const SWITCHES: [&str; 2] = ["clay", "ktx2"];

/// Words in order, the values of the `--name value` options among them, and the
/// switches that were given.
struct Words {
	plain: Vec<String>,
	options: BTreeMap<String, String>,
	switches: BTreeSet<String>,
}

fn usage(message: impl Into<String>) -> Failure {
	Failure::new(Code::Usage, message, format!("use: {USAGE}"))
}

impl Words {
	fn parse(args: &[String]) -> Result<Self> {
		let mut words = Self {
			plain: Vec::new(),
			options: BTreeMap::new(),
			switches: BTreeSet::new(),
		};
		let mut args = args.iter();

		while let Some(arg) = args.next() {
			let Some(name) = arg.strip_prefix("--") else {
				words.plain.push(arg.clone());
				continue;
			};

			if SWITCHES.contains(&name) {
				words.switches.insert(name.to_owned());
				continue;
			}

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

	fn encoder(&mut self) -> Result<Choice> {
		Ok(self.option("encoder")?.unwrap_or_default())
	}

	fn turns(&mut self, warmups: usize, repetitions: usize) -> Result<bench::Turns> {
		Ok(bench::Turns {
			warmups: self.option("warmups")?.unwrap_or(warmups),
			repetitions: self.option("repetitions")?.unwrap_or(repetitions),
		})
	}

	fn switch(&mut self, name: &str) -> bool {
		self.switches.remove(name)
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

		match self.options.keys().chain(&self.switches).next() {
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

// A question that a camera answers. All of them name a part and a camera.
fn drawn(kind: &str, words: &mut Words) -> Result<Query> {
	let camera: String = words.required("camera")?;
	let shot = Shot {
		part: words.word(3, "the file or node to draw")?.to_owned(),
		camera: camera.into(),
		// Clay changes no outline, so a silhouette does not take it.
		clay: kind != "silhouette" && words.switch("clay"),
	};

	Ok(match kind {
		"picture" => Query::Picture(shot),
		"silhouette" => Query::Silhouette(shot),
		"difference" => Query::Difference {
			shot,
			from: words.option("from")?,
			threshold: words.option("threshold")?.unwrap_or(picture::THRESHOLD),
		},
		_ => Query::Turntable {
			shot,
			views: words.required("views")?,
		},
	})
}

fn query_coverage(mut words: Words) -> Result<Value> {
	let file: Option<String> = words.option("file")?;
	let size: usize = words
		.option("size")?
		.unwrap_or(bake::host::DEFAULT_CARD_SIZE);
	let mode: String = words.option("mode")?.unwrap_or_else(|| {
		if file.is_some() {
			"preserved".to_owned()
		} else {
			"compare".to_owned()
		}
	});
	let cutoff: f32 = words
		.option("cutoff")?
		.unwrap_or(bake::host::DEFAULT_CUTOFF);
	let min_mip_side: usize = words
		.option("min-mip")?
		.unwrap_or(bake::alpha::DEFAULT_MIN_MIP_SIDE);
	let max_drift_pp: f64 = words
		.option("max-drift-pp")?
		.unwrap_or(bake::alpha::DEFAULT_MAX_DRIFT_PP);
	words.done(2)?;
	bake::host::command_query_coverage(&bake::host::CoverageRequest {
		file: file.as_deref().map(Path::new),
		size,
		mode: &mode,
		cutoff,
		min_mip_side,
		max_drift_pp,
	})
}

fn run_bake(mut words: Words) -> Result<Value> {
	let out: String = words.required("out")?;
	let fixture: Option<String> = words.option("fixture")?;
	let high: Option<String> = words.option("high")?;
	let low: Option<String> = words.option("low")?;

	let default_size = match fixture.as_deref() {
		Some("task-k") => bake::host::DEFAULT_TASK_K_SIZE,
		Some("card") => bake::host::DEFAULT_CARD_SIZE,
		_ => bake::host::DEFAULT_PATCH_SIZE,
	};

	let size: usize = words.option("size")?.unwrap_or(default_size);
	let cage_m: f32 = words.option("cage-m")?.unwrap_or(bake::DEFAULT_CAGE_M);
	let max_ray_m: f32 = words.option("max-ray-m")?.unwrap_or(2. * cage_m);
	let ao_rays: usize = words.option("ao-rays")?.unwrap_or(bake::DEFAULT_AO_RAYS);
	let ao_radius_m: f32 = words
		.option("ao-radius-m")?
		.unwrap_or(bake::DEFAULT_AO_RADIUS_M);
	let padding_px: usize = words
		.option("padding-px")?
		.unwrap_or(bake::DEFAULT_PADDING_PX);
	let cutoff: f32 = words
		.option("cutoff")?
		.unwrap_or(bake::host::DEFAULT_CUTOFF);
	let ktx2 = words.switch("ktx2");

	words.done(1)?;
	let config = bake::BakeConfig {
		size: [size, size],
		cage_m,
		max_ray_m,
		ao_rays,
		ao_radius_m,
		ao_bias_m: bake::DEFAULT_AO_BIAS_M,
		padding_px,
	};
	bake::host::command_bake(&bake::host::BakeRequest {
		out: Path::new(&out),
		fixture: fixture.as_deref(),
		high: high.as_deref().map(Path::new),
		low: low.as_deref().map(Path::new),
		config,
		cutoff,
		ktx2,
	})
}

fn parse_cloth_config(words: &mut Words) -> Result<cloth::ClothPipelineConfig> {
	let mut config = cloth::ClothPipelineConfig::default();

	if let Some(frames) = words.option("frames")? {
		config.settle.frames = frames;
	}

	if let Some(substeps) = words.option("substeps")? {
		config.settle.substeps = substeps;
	}

	if let Some(gap_mm) = words.option("gap-mm")? {
		config.settle.gap_mm = gap_mm;
	}

	if let Some(self_gap_mm) = words.option("self-gap-mm")? {
		config.settle.self_gap_mm = self_gap_mm;
	}

	if let Some(clearance_mm) = words.option("clearance-mm")? {
		config.resample.clearance_mm = clearance_mm;
	}

	Ok(config)
}

fn run_cloth(mut words: Words) -> Result<Value> {
	let out: Option<String> = words.option("out")?;
	let fixture: String = words
		.option("fixture")?
		.unwrap_or_else(|| "seated".to_owned());
	let config = parse_cloth_config(&mut words)?;
	words.done(1)?;
	cloth::host::command_cloth(&cloth::host::ClothRequest {
		out: out.as_deref().map(Path::new),
		fixture: &fixture,
		config,
	})
}

fn ask(mut words: Words, session: &mut Session) -> Result<Value> {
	if words.plain.get(1).map(String::as_str) == Some("coverage")
		&& !Path::new("coverage").join("store.json").exists()
	{
		return query_coverage(words);
	}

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
		"picture" | "silhouette" | "difference" | "turntable" => (drawn(&kind, &mut words)?, 4),
		other => return Err(usage(format!("there is no query `{other}`"))),
	};

	words.done(taken)?;
	query::answer(
		&Store::open(Path::new(&folder))?,
		revision.as_deref(),
		&question,
		session,
	)
}

// Times an edit from one recipe to another or, when a camera is named, a picture. The one
// word `visibility` times rays and the one word `fit` a fit, which need neither.
fn time(mut words: Words, examples: &[Example]) -> Result<Value> {
	let alone = (words.plain.len() == 2).then(|| words.plain[1].clone());

	match alone.as_deref() {
		Some("visibility") => {
			let turns = words.turns(1, bench::SKIES)?;
			words.done(2)?;
			return bench::sky(turns);
		}
		Some("fit") => {
			let turns = words.turns(bench::WARMUPS, bench::REPETITIONS)?;
			words.done(2)?;
			let example = examples.iter().find(|example| example.fits);
			let example = example.ok_or_else(|| usage("this tool has no recipe that fits"))?;
			return bench::fitting(example.recipe, turns);
		}
		Some("bake") => {
			let turns = words.turns(bench::WARMUPS, bake::task_k::BAKE_REPETITIONS)?;
			let size: usize = words
				.option("size")?
				.unwrap_or(bake::host::DEFAULT_TASK_K_SIZE);
			let ao_rays: usize = words.option("ao-rays")?.unwrap_or(bake::DEFAULT_AO_RAYS);
			let ktx2 = words.switch("ktx2");
			words.done(2)?;
			return bake::task_k::bench_bake(turns, size, ao_rays, ktx2);
		}
		Some("cloth") => {
			let turns = words.turns(bench::WARMUPS, cloth::task_j::CLOTH_REPETITIONS)?;
			let config = parse_cloth_config(&mut words)?;
			words.done(2)?;
			return cloth::task_j::bench_cloth(turns, &config);
		}
		_ => {}
	}

	let first = words
		.word(1, "a recipe, or the folder of an evaluation")?
		.to_owned();
	let second = words.word(2, "the edited recipe, or a part")?.to_owned();
	let turns = words.turns(bench::WARMUPS, bench::REPETITIONS)?;
	let camera: Option<String> = words.option("camera")?;

	let Some(camera) = camera else {
		let choice = words.encoder()?;
		words.done(3)?;

		return bench::edit(Path::new(&first), Path::new(&second), choice, turns);
	};

	let revision: Option<String> = words.option("revision")?;
	let shot = Shot {
		part: second,
		camera: camera.into(),
		clay: words.switch("clay"),
	};
	words.done(3)?;
	bench::picture(
		&Store::open(Path::new(&first))?,
		revision.as_deref(),
		&shot,
		turns,
	)
}

fn dispatch(
	mut words: Words,
	examples: &[Example],
	fixed: &[&str],
	session: &mut Session,
) -> Result<Value> {
	match words.word(0, "a command")? {
		"describe" => {
			let topic = words.plain.get(1).cloned();
			words.done(1 + usize::from(topic.is_some()))?;
			describe::answer(topic.as_deref(), examples)
		}
		"check" => {
			let recipe = words.word(1, "a recipe file")?.to_owned();
			let choice = words.encoder()?;
			words.done(2)?;
			evaluate::check(Path::new(&recipe), choice)
		}
		"run" => {
			let recipe = words.word(1, "a recipe file")?.to_owned();
			let out: String = words.required("out")?;
			let parent: Option<String> = words.option("parent")?;
			let choice = words.encoder()?;
			words.done(2)?;
			evaluate::run(
				Path::new(&recipe),
				Path::new(&out),
				parent.as_deref(),
				choice,
			)
		}
		"query" => ask(words, session),
		"bake" => run_bake(words),
		"cloth" => run_cloth(words),
		"bench" => time(words, examples),
		"reproducibility" => {
			let wasm: Option<String> = words.option("wasm")?;
			words.done(1)?;
			repro::host::command(wasm.as_deref().map(Path::new))
		}
		SERVE => Err(usage("`serve` takes no other word; it reads its requests")),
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

	let mut session = Session::default();
	let words = Words::parse(args);
	Some(words.and_then(|words| dispatch(words, examples, fixed, &mut session)))
}

/// Replies to requests until there are no more. What one of them opened or drew is there
/// for the next.
pub fn serve(
	requests: &mut impl BufRead,
	replies: &mut impl Write,
	examples: &[Example],
) -> io::Result<()> {
	let mut session = Session::default();
	serve::serve(requests, replies, |args| {
		dispatch(Words::parse(args)?, examples, &[], &mut session)
	})
}

/// Runs a recipe command and prints its one reply, or its replies if it is `serve`.
pub fn run(args: &[String], examples: &[Example], fixed: &[&str]) -> Option<ExitCode> {
	if args == [SERVE] {
		let served = serve(&mut io::stdin().lock(), &mut io::stdout().lock(), examples);
		// Whoever reads the replies is gone, or nothing more can be read.
		return Some(served.map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS));
	}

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
