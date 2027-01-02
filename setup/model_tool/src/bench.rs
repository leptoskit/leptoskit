//! Times one edit the way an agent pays for it: a fresh process evaluates the edited
//! recipe into a store that holds the parent revision and its cache. Each turn starts
//! from a fresh copy of that store, so the edited result is never already there.
use crate::failure::{Code, Failure, Result};
use serde_json::{Value, json};
use std::{
	env, fs,
	path::Path,
	process::Command,
	time::{Duration, Instant},
};

pub const WARMUPS: usize = 3;
pub const REPETITIONS: usize = 30;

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
fn evaluate(recipe: &Path, store: &Path) -> Result<(Value, Duration)> {
	let tool =
		env::current_exe().map_err(|error| Failure::io("find", Path::new("self"), &error))?;
	let start = Instant::now();
	let output = Command::new(&tool)
		.arg("run")
		.arg(recipe)
		.arg("--out")
		.arg(store)
		.output()
		.map_err(|error| Failure::io("start", &tool, &error))?;
	let elapsed = start.elapsed();
	let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();

	if !output.status.success() || reply["ok"] != json!(true) {
		return Err(Failure::new(
			Code::CheckFailed,
			format!(
				"evaluating {} failed, so there is nothing to time",
				recipe.display()
			),
			"make `run` succeed on both recipes first; `measured` holds the child's reply",
		)
		.measured(reply));
	}

	Ok((reply, elapsed))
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
pub fn edit(parent: &Path, edited: &Path, turns: Turns) -> Result<Value> {
	turns.check()?;
	let Turns {
		warmups,
		repetitions,
	} = turns;
	let load = load_average();
	let scratch = tempfile::tempdir()
		.map_err(|error| Failure::io("create", Path::new("a scratch folder"), &error))?;
	let snapshot = scratch.path().join("parent");
	let (before, _) = evaluate(parent, &snapshot)?;
	let mut samples = Vec::with_capacity(repetitions);
	let mut peak_kib = None;
	let mut encoders = 0;
	let mut last = Value::Null;

	for turn in 0..warmups + repetitions {
		let store = scratch.path().join(format!("turn-{turn}"));
		copy(&snapshot, &store).map_err(|error| Failure::io("copy to", &store, &error))?;
		let (reply, elapsed) = evaluate(edited, &store)?;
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
	report["encoderProcesses"] = json!(encoders);
	report["rebuilt"] = last["rebuilt"].clone();
	report["reused"] = last["reused"].clone();
	report["from"] = before["revision"].clone();
	report["to"] = last["revision"].clone();
	Ok(report)
}

fn summary(turns: Turns, mut samples: Vec<f64>, load_before: Option<[f64; 3]>) -> Value {
	samples.sort_by(f64::total_cmp);
	json!({
		"warmups": turns.warmups,
		"repetitions": turns.repetitions,
		"failures": 0,
		"medianMs": f64::midpoint(rank(&samples, 50), samples[samples.len() / 2]),
		"p95Ms": rank(&samples, 95),
		"minMs": samples[0],
		"maxMs": samples[samples.len() - 1],
		"host": host(load_before),
	})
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
