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

fn host() -> Value {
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
	})
}

/// Milliseconds at a percentile of sorted samples, by the nearest rank.
fn rank(sorted: &[f64], percent: usize) -> f64 {
	sorted[(sorted.len() * percent).div_ceil(100).max(1) - 1]
}

/// Evaluates `parent` once, then times `edited` from fresh copies of that store.
pub fn edit(parent: &Path, edited: &Path, warmups: usize, repetitions: usize) -> Result<Value> {
	if repetitions == 0 {
		return Err(Failure::new(
			Code::Usage,
			"`--repetitions` must be at least 1",
			"leave it out for the default of 30",
		));
	}

	let scratch = tempfile::tempdir()
		.map_err(|error| Failure::io("create", Path::new("a scratch folder"), &error))?;
	let snapshot = scratch.path().join("parent");
	let (before, _) = evaluate(parent, &snapshot)?;
	let mut samples = Vec::with_capacity(repetitions);
	let mut peak_kib = 0;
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
			peak_kib = peak_kib.max(reply["process"]["peakRssKiB"].as_u64().unwrap_or(0));
			encoders = encoders.max(reply["process"]["encoderProcesses"].as_u64().unwrap_or(0));
		}

		last = reply;
	}

	samples.sort_by(f64::total_cmp);
	Ok(json!({
		"timed": "a fresh process from start to exit: read the edited recipe, verify inputs, \
			rebuild what changed, reload and check every file, publish the revision",
		"warmups": warmups,
		"repetitions": repetitions,
		"failures": 0,
		"medianMs": f64::midpoint(rank(&samples, 50), samples[samples.len() / 2]),
		"p95Ms": rank(&samples, 95),
		"minMs": samples[0],
		"maxMs": samples[samples.len() - 1],
		"peakRssKiB": peak_kib,
		"encoderProcesses": encoders,
		"rebuilt": last["rebuilt"],
		"reused": last["reused"],
		"from": before["revision"],
		"to": last["revision"],
		"host": host(),
	}))
}
