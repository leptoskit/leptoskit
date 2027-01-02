//! Times one edit the way an agent pays for it: a fresh process evaluates the edited
//! recipe into a store that holds the parent revision and its cache. Each turn starts
//! from a fresh copy of that store, so the edited result is never already there.
//!
//! A picture is timed twice: in a process that keeps the part loaded, which is what
//! the design's targets name, and in fresh processes, which is what a query costs.
use crate::{
	basis::Basis,
	bvh::Tree,
	camera::Camera,
	codec::Choice,
	digest,
	evaluate::{Revision, peak_rss_kib},
	failure::{Code, Failure, Result},
	fit,
	kernel::{self, Mesh},
	picture::{Resident, STEPS, Subject},
	query::Shot,
	recipe::{Op, Recipe, Shape, Solve},
	sitter::{FULL, Sitter},
	store::Store,
	warp,
};
use glam::{DVec3, Vec3};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
	env,
	f64::consts::PI,
	ffi::OsStr,
	fs,
	path::Path,
	process::Command,
	time::{Duration, Instant},
};

pub const WARMUPS: usize = 3;
pub const REPETITIONS: usize = 30;
/// Fresh processes that each draw a picture once. Each pays for its adapter and its
/// shaders again, so a few say what the many would.
const FRESH: usize = 5;

/// Turns of the visibility measurement, which take seconds and not milliseconds.
pub const SKIES: usize = 5;
/// The columns and rows of a closed surface of 200,000 triangles.
const LATTICE: [usize; 2] = [400, 251];
/// One point for each pixel of a picture 1,024 a side, and the rays from each.
const SAMPLES: usize = 1 << 20;
const RAYS: usize = 16;

/// The stages of one turn of the fit.
const STAGES: [&str; 4] = ["fit", "warp", "pack", "digest"];

/// How often a measurement runs: turns that are thrown away, then turns that count.
#[derive(Clone, Copy)]
pub struct Turns {
	pub warmups: usize,
	pub repetitions: usize,
}

impl Turns {
	fn check(self) -> Result<()> {
		if self.repetitions > 0 {
			return Ok(());
		}

		Err(Failure::new(
			Code::Usage,
			"`--repetitions` must be at least 1",
			"leave it out for the default of 30",
		))
	}
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
	fs::create_dir_all(to)?;

	for entry in fs::read_dir(from)? {
		let entry = entry?;
		let target = to.join(entry.file_name());

		if entry.file_type()?.is_dir() {
			copy(&entry.path(), &target)?;
		} else {
			fs::copy(entry.path(), target)?;
		}
	}

	Ok(())
}

// A child reports on standard output. A failure there is the child's own reply.
fn child(args: &[&OsStr], what: &str, next: &str) -> Result<(Value, Duration)> {
	let tool =
		env::current_exe().map_err(|error| Failure::io("find", Path::new("self"), &error))?;
	let start = Instant::now();
	let output = Command::new(&tool)
		.args(args)
		.output()
		.map_err(|error| Failure::io("start", &tool, &error))?;
	let elapsed = start.elapsed();
	let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();

	if !output.status.success() || reply["ok"] != json!(true) {
		return Err(Failure::new(
			Code::CheckFailed,
			format!("{what} failed, so there is nothing to time"),
			next,
		)
		.measured(reply));
	}

	Ok((reply, elapsed))
}

fn evaluate(recipe: &Path, store: &Path, choice: Choice) -> Result<(Value, Duration)> {
	child(
		&[
			"run".as_ref(),
			recipe.as_os_str(),
			"--out".as_ref(),
			store.as_os_str(),
			"--encoder".as_ref(),
			choice.name().as_ref(),
		],
		&format!("evaluating {}", recipe.display()),
		"make `run` succeed on both recipes first; `measured` holds the child's reply",
	)
}

/// How many tasks wanted a core, averaged over the last 1, 5 and 15 minutes. A time
/// means little without it: above the number of cores the host is oversubscribed, and
/// the same edit takes several times longer. None on a system that does not say.
pub fn load_average() -> Option<[f64; 3]> {
	let text = fs::read_to_string("/proc/loadavg").ok()?;
	let mut numbers = text.split_whitespace().map(str::parse);
	Some([
		numbers.next()?.ok()?,
		numbers.next()?.ok()?,
		numbers.next()?.ok()?,
	])
}

fn host(load_before: Option<[f64; 3]>) -> Value {
	let first = |file: &str, key: &str| {
		let text = fs::read_to_string(file).ok()?;
		let line = text.lines().find(|line| line.starts_with(key))?;
		Some(line.split_once(':')?.1.trim().to_owned())
	};
	json!({
		"processor": first("/proc/cpuinfo", "model name"),
		"logicalCores": std::thread::available_parallelism().map_or(0, usize::from),
		"memory": first("/proc/meminfo", "MemTotal"),
		"system": format!("{} {}", env::consts::OS, env::consts::ARCH),
		"profile": if cfg!(debug_assertions) { "debug" } else { "release" },
		"loadAverage": {"before": load_before, "after": load_average()},
	})
}

/// Milliseconds at a percentile of sorted samples, by the nearest rank.
fn rank(sorted: &[f64], percent: usize) -> f64 {
	sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

/// The most memory any child held, as far as the children could say. A system that
/// does not count it gives None, which a reply shows as null and never as zero.
fn heaviest(seen: Option<u64>, reply: &Value) -> Option<u64> {
	seen.max(reply["process"]["peakRssKiB"].as_u64())
}

/// Evaluates `parent` once, then times `edited` from fresh copies of that store.
pub fn edit(parent: &Path, edited: &Path, choice: Choice, turns: Turns) -> Result<Value> {
	turns.check()?;
	let Turns {
		warmups,
		repetitions,
	} = turns;
	let load = load_average();
	let scratch = tempfile::tempdir()
		.map_err(|error| Failure::io("create", Path::new("a scratch folder"), &error))?;
	let snapshot = scratch.path().join("parent");
	let (before, _) = evaluate(parent, &snapshot, choice)?;
	let mut samples = Vec::with_capacity(repetitions);
	let mut peak_kib = None;
	let mut encoders = 0;
	let mut last = Value::Null;

	for turn in 0..warmups + repetitions {
		let store = scratch.path().join(format!("turn-{turn}"));
		copy(&snapshot, &store).map_err(|error| Failure::io("copy to", &store, &error))?;
		let (reply, elapsed) = evaluate(edited, &store, choice)?;
		fs::remove_dir_all(&store).map_err(|error| Failure::io("remove", &store, &error))?;

		if reply["revision"] == before["revision"] || reply["rebuilt"] == json!([]) {
			return Err(Failure::new(
				Code::CheckFailed,
				"the edited recipe rebuilds nothing, so the timing would measure a cache hit",
				"change a value in EDITED that a step depends on",
			));
		}

		if turn >= warmups {
			samples.push(elapsed.as_secs_f64() * 1000.);
			peak_kib = heaviest(peak_kib, &reply);
			encoders = encoders.max(reply["process"]["encoderProcesses"].as_u64().unwrap_or(0));
		}

		last = reply;
	}

	let mut report = summary(turns, samples, load);
	report["timed"] = json!(
		"a fresh process from start to exit: read the edited recipe, verify inputs, rebuild what \
		 changed, reload and check every file, publish the revision"
	);
	report["peakRssKiB"] = json!(peak_kib);
	report["encoder"] = json!(choice.name());
	report["encoderProcesses"] = json!(encoders);
	report["rebuilt"] = last["rebuilt"].clone();
	report["reused"] = last["reused"].clone();
	report["from"] = before["revision"].clone();
	report["to"] = last["revision"].clone();
	Ok(report)
}

fn median(sorted: &[f64]) -> f64 {
	f64::midpoint(rank(sorted, 50), sorted[sorted.len() / 2])
}

fn summary(turns: Turns, mut samples: Vec<f64>, load_before: Option<[f64; 3]>) -> Value {
	samples.sort_by(f64::total_cmp);
	json!({
		"warmups": turns.warmups,
		"repetitions": turns.repetitions,
		"failures": 0,
		"medianMs": median(&samples),
		"p95Ms": rank(&samples, 95),
		"minMs": samples[0],
		"maxMs": samples[samples.len() - 1],
		"host": host(load_before),
	})
}

fn millis(time: Duration) -> f64 {
	time.as_secs_f64() * 1000.
}

/// The picture from processes that start with nothing, as `query` draws it.
fn fresh(store: &Store, revision: &str, shot: &Shot, runs: usize) -> Result<Value> {
	let mut args: Vec<&OsStr> = vec![
		"query".as_ref(),
		store.root().as_os_str(),
		"picture".as_ref(),
		shot.part.as_ref(),
		"--camera".as_ref(),
		shot.camera.as_os_str(),
		"--revision".as_ref(),
		revision.as_ref(),
	];

	if shot.clay {
		args.push("--clay".as_ref());
	}

	let mut samples = Vec::with_capacity(runs);

	for _ in 0..runs {
		let (_, elapsed) = child(
			&args,
			"drawing the picture in a fresh process",
			"make `query FOLDER picture` succeed first; `measured` holds the child's reply",
		)?;
		samples.push(millis(elapsed));
	}

	samples.sort_by(f64::total_cmp);
	Ok(json!({
		"timed": "a fresh process from start to exit: find an adapter, compile the shaders, \
			prove and load the files, draw the outline and the picture, write the PNG",
		"runs": runs,
		"medianMs": median(&samples),
		"minMs": samples[0],
		"maxMs": samples[samples.len() - 1],
	}))
}

/// Times a picture of a part that stays loaded in one process: each turn runs from
/// reading the camera file to the PNG on disk. Opening the GPU with the model, and
/// the first picture with its shader compilation, are reported apart, and so is the
/// same picture from fresh processes.
pub fn picture(store: &Store, revision: Option<&str>, shot: &Shot, turns: Turns) -> Result<Value> {
	turns.check()?;
	let load = load_average();
	let record: Revision = store.record(&store.resolve(revision)?)?;
	let camera = Camera::load(&shot.camera)?;
	let subject = Subject {
		store,
		record: &record,
		part: &shot.part,
		camera: &shot.camera,
		clay: shot.clay,
	};
	let start = Instant::now();
	let mut resident = Resident::open(&subject)?;
	let open_ms = millis(start.elapsed());
	let start = Instant::now();
	let (mut last, _) = resident.shoot()?;
	let first_ms = millis(start.elapsed());
	let mut samples = Vec::with_capacity(turns.repetitions);
	let mut steps: [Vec<f64>; STEPS.len()] = Default::default();

	for turn in 0..turns.warmups + turns.repetitions {
		let start = Instant::now();
		let (saved, spent) = resident.shoot()?;
		let elapsed = start.elapsed();
		last = saved;

		if turn >= turns.warmups {
			samples.push(millis(elapsed));

			for (step, time) in steps.iter_mut().zip(spent) {
				step.push(millis(time));
			}
		}
	}

	let steps: serde_json::Map<_, _> = STEPS
		.into_iter()
		.zip(steps)
		.map(|(name, mut times)| {
			times.sort_by(f64::total_cmp);
			(name.to_owned(), json!(median(&times)))
		})
		.collect();
	let mut report = summary(turns, samples, load);
	report["timed"] = json!(
		"one picture of a part that stays loaded: read the camera file, draw, read the pixels \
		 back, encode the PNG, take the digest of the pixels and write the file"
	);
	report["stepsMedianMs"] = Value::Object(steps);
	report["openMs"] = json!(open_ms);
	report["firstPictureMs"] = json!(first_ms);
	report["freshProcess"] = fresh(store, &record.id, shot, FRESH.min(turns.repetitions))?;
	report["peakRssKiB"] = json!(peak_rss_kib());
	report["revision"] = json!(record.id);
	report["part"] = json!(resident.part().file);
	report["triangles"] = json!(resident.part().measured.triangles);
	report["surface"] = json!(if shot.clay { "clay" } else { "game" });
	report["size"] = json!(camera.size);
	report["edges"] = json!(camera.edges);
	report["ground"] = json!(camera.ground);
	report["picture"] = last;
	report["renderer"] = resident.renderer();
	Ok(report)
}

// A ball with ridges both ways, so that most rays leave it and many meet it again.
fn ridged() -> Result<Mesh> {
	let [columns, rows] = LATTICE;
	let surface = |around: f64, up: f64| {
		let depth = 1. + 0.06 * libm::sin(17. * around) * libm::sin(60. * up);
		let (height, width) = (libm::cos(PI * up), libm::sin(PI * up));
		let point = DVec3::new(
			width * libm::cos(around),
			-height,
			-width * libm::sin(around),
		);
		(point * depth).as_vec3()
	};
	kernel::rings(columns, rows, surface).map_err(|error| {
		let message = format!("the surface to measure has a flaw: {error:#}");
		Failure::new(
			Code::InvalidGeometry,
			message,
			"report this mistake in the tool",
		)
	})
}

// A point on the surface and the way it faces. The points go through the faces in order,
// as the pixels of a baked picture do.
fn sample(mesh: &Mesh, index: usize) -> (Vec3, Vec3) {
	let face = &mesh.faces[index * mesh.faces.len() / SAMPLES];
	let share = |step: f64| (index as f64 * step).fract() as f32;
	let (mut b, mut c) = (share(0.754_877_666), share(0.569_840_291));

	if b + c > 1. {
		(b, c) = (1. - b, 1. - c);
	}

	let blend = |values: &[Vec3]| {
		let [first, second, third] = face.map(|corner| values[corner.point]);
		first * (1. - b - c) + second * b + third * c
	};
	(blend(&mesh.points), blend(&mesh.normals).normalize())
}

/// Times the rays of task K in the design: how much of the sky each of a million points
/// sees past 200,000 triangles. The rays there end after 20 cm. These go on until they meet
/// something or have passed everything, which is more work.
pub fn sky(turns: Turns) -> Result<Value> {
	turns.check()?;
	let load = load_average();
	let mesh = ridged()?;
	let triangles: Vec<_> = mesh
		.faces
		.iter()
		.map(|face| face.map(|corner| mesh.points[corner.point]))
		.collect();
	let directions = kernel::directions(RAYS);
	let (mut samples, mut building) = (Vec::new(), Vec::new());
	let mut seen = Vec::new();

	for turn in 0..turns.warmups + turns.repetitions {
		let start = Instant::now();
		let tree = Tree::new(&triangles);
		let built = start.elapsed();
		seen = (0..SAMPLES)
			.into_par_iter()
			.map(|index| {
				let (point, normal) = sample(&mesh, index);
				let origin = point + 0.001 * normal;
				kernel::open(&tree, origin, normal, &directions) as u8
			})
			.collect();

		if turn >= turns.warmups {
			samples.push(millis(start.elapsed()));
			building.push(millis(built));
		}
	}

	building.sort_by(f64::total_cmp);
	let open: u64 = seen.iter().map(|&open| u64::from(open)).sum();
	let rays = (SAMPLES * RAYS) as u64;
	let mut report = summary(turns, samples, load);
	let seconds = report["medianMs"].as_f64().unwrap_or_default() / 1000.;
	report["timed"] = json!(
		"build the tree over the triangles, then cast every ray until it meets one or has \
		 passed them all"
	);
	report["triangles"] = json!(triangles.len());
	report["rays"] = json!(rays);
	report["threads"] = json!(rayon::current_num_threads());
	report["treeMs"] = json!(median(&building));
	report["raysPerSecond"] = json!((rays as f64 / seconds).round());
	report["openShare"] = json!(open as f64 / rays as f64);
	// The same on any number of threads.
	report["sha256"] = json!(digest::sha256(&seen));
	report["peakRssKiB"] = json!(peak_rss_kib());
	Ok(report)
}

fn mistake(what: &str, why: impl std::fmt::Display) -> Failure {
	Failure::new(
		Code::CheckFailed,
		format!("{what}: {why}"),
		"report this mistake in the tool",
	)
}

// What one turn of `fitting` spent on each of `STAGES`, and the packed surface.
fn fit_once(
	(basis, sitter): (&Basis, &Sitter),
	solve: &Solve,
) -> Result<([Duration; STAGES.len()], warp::Warped, String)> {
	let mut laps = [Duration::ZERO; STAGES.len()];
	let warp = solve
		.warp
		.ok_or_else(|| mistake("the recipe", "it has no warp"))?;
	let mut start = Instant::now();
	let mut lap = |stage: usize| {
		laps[stage] = start.elapsed();
		start = Instant::now();
	};
	let solved = fit::solve(basis, &sitter.traces, solve.fit)?;
	lap(0);
	let (points, warped) = warp::apply(basis, &sitter.traces, solve.fit, warp, &solved)?;
	lap(1);
	let packed = basis
		.pack(&points)
		.map_err(|why| mistake("the surface does not pack", why))?;
	lap(2);
	let sum = digest::sha256(&packed.to_bytes());
	lap(3);
	Ok((laps, warped, sum))
}

/// Times task I in the design: a fit and a pinned warp of a made-up subject of 20,000 points
/// from three traced views, as the first fit and the first warp of `recipe` have them.
/// Nothing is read from or written to a disk while the clock runs.
pub fn fitting(recipe: &str, turns: Turns) -> Result<Value> {
	turns.check()?;
	let load = load_average();
	let recipe = Recipe::parse(recipe)?;
	let warp = recipe
		.steps
		.iter()
		.position(|step| matches!(step.op, Op::Warp(_)));
	let Some(Shape::Solved(solve)) = warp.map(|at| recipe.shape(at)).transpose()?.flatten() else {
		return Err(mistake("the recipe", "it has no warp"));
	};
	let sitter = Sitter::of(FULL).map_err(|error| mistake("the subject", error))?;
	let basis = Basis::read(&sitter.parts.to_bytes())
		.map_err(|fault| mistake("the basis", fault.message))?;
	let mut samples = Vec::with_capacity(turns.repetitions);
	let mut stages: [Vec<f64>; STAGES.len()] = Default::default();
	let mut last = None;

	for turn in 0..turns.warmups + turns.repetitions {
		let (laps, warped, sum) = fit_once((&basis, &sitter), &solve)?;

		if last.as_ref().is_some_and(|(_, earlier)| *earlier != sum) {
			return Err(mistake("two turns", "they gave different surfaces"));
		}

		last = Some((warped, sum));

		if turn >= turns.warmups {
			samples.push(millis(laps.iter().sum()));

			for (stage, lap) in stages.iter_mut().zip(laps) {
				stage.push(millis(lap));
			}
		}
	}

	let stages: serde_json::Map<_, _> = STAGES
		.into_iter()
		.zip(stages)
		.map(|(name, mut times)| {
			times.sort_by(f64::total_cmp);
			(name.to_owned(), json!(median(&times)))
		})
		.collect();
	let mut report = summary(turns, samples, load);
	report["timed"] = json!(
		"fit the shape and the cameras, warp the surface towards what is left, shade and pack it \
		 with its open sky, and take its digest. Reading the files and writing a revision are not \
		 in it"
	);
	report["stagesMedianMs"] = Value::Object(stages);
	report["points"] = json!(basis.points.len());
	report["triangles"] = json!(basis.faces.len());
	report["modes"] = json!(basis.modes.len());
	report["marks"] = json!(basis.marks.len());
	report["views"] = json!(sitter.traces.views.len());
	report["iterations"] = json!(solve.fit.iterations);
	report["threads"] = json!(rayon::current_num_threads());
	report["peakRssKiB"] = json!(peak_rss_kib());

	if let Some((warped, sum)) = last {
		report["found"] = json!(warped);
		// The same on any number of threads.
		report["sha256"] = json!(sum);
	}

	Ok(report)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn memory_that_no_child_counted_is_null_not_zero() {
		let silent = json!({"process": {"peakRssKiB": null}});
		let counted = json!({"process": {"peakRssKiB": 7040}});
		assert_eq!(json!(heaviest(None, &silent)), Value::Null);
		assert_eq!(heaviest(heaviest(None, &silent), &counted), Some(7040));
		assert_eq!(heaviest(Some(9000), &counted), Some(9000));
	}

	#[test]
	fn a_summary_says_how_busy_the_host_was() {
		let turns = Turns {
			warmups: 0,
			repetitions: 3,
		};
		let report = summary(turns, vec![3., 1., 2.], Some([0.5, 0.4, 0.3]));
		assert_eq!(report["medianMs"], 2.);
		assert_eq!(report["maxMs"], 3.);
		assert_eq!(
			report["host"]["loadAverage"]["before"],
			json!([0.5, 0.4, 0.3])
		);
		assert!(
			report["host"]["loadAverage"]
				.as_object()
				.is_some_and(|load| load.contains_key("after"))
		);
	}
}
