//! On-demand video. Only the platform tools handle frame data.

use std::fs;
use std::io::Read as _;
use std::io::Seek as _;
use std::io::SeekFrom;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use super::Error;
use super::MAX_RECORD_SECONDS;
use super::Target;
use super::TargetKind;
use super::tools;

pub(super) fn validate(target: &Target, seconds: u64) -> Result<(), Error> {
	if !(1..=MAX_RECORD_SECONDS).contains(&seconds) {
		return Err(Error::Configuration(format!(
			"device_record needs 1 to {MAX_RECORD_SECONDS} seconds"
		)));
	}

	if target.remote.is_some() {
		return Err(Error::Configuration(
			"device_record does not support remote devices".to_owned(),
		));
	}

	if !matches!(target.kind, TargetKind::Android | TargetKind::IosSimulator) {
		return Err(Error::Configuration(
			"recording needs a local Android device or iOS simulator".to_owned(),
		));
	}

	let id = target.device.as_deref().unwrap_or_default();

	if id.is_empty()
		|| id.starts_with('-')
		|| id.chars().any(char::is_whitespace)
		|| (target.kind == TargetKind::IosSimulator
			&& (id.eq_ignore_ascii_case("all") || id.eq_ignore_ascii_case("booted")))
	{
		return Err(Error::Configuration(
			"recording needs an explicit device serial or simulator UDID".to_owned(),
		));
	}

	Ok(())
}

/// Only publish a path after the recorder has closed a complete movie.
pub(super) fn capture(
	target: &Target,
	directory: &Path,
	index: usize,
	seconds: u64,
) -> Result<PathBuf, Error> {
	let id = target
		.device
		.as_deref()
		.ok_or_else(|| Error::Configuration("missing device id".to_owned()))?;

	let extension = if target.kind == TargetKind::Android {
		"mp4"
	} else {
		"mov"
	};

	let path = directory.join(format!("{index:02}-recording.{extension}"));
	let output = std::path::absolute(&path)?;
	let timeout = Duration::from_secs(target.command_seconds);

	let result = match target.kind {
		TargetKind::Android => android(id, &output, index, seconds, timeout),
		TargetKind::IosSimulator => simulator(id, &output, Duration::from_secs(seconds), target),
		_ => unreachable!("validated recording target"),
	};

	if let Err(error) = result.and_then(|()| check_movie(&path)) {
		match fs::remove_file(&path) {
			Ok(()) => {}
			Err(cleanup) if cleanup.kind() == std::io::ErrorKind::NotFound => {}
			Err(cleanup) => {
				return Err(record_error(format!(
					"{error}, removing partial clip failed: {cleanup}"
				)));
			}
		}

		return Err(error);
	}

	Ok(path)
}

fn record_error(detail: impl Into<String>) -> Error {
	Error::Tool {
		name: "device recording".to_owned(),
		detail: detail.into(),
	}
}

fn android(
	id: &str,
	path: &Path,
	index: usize,
	seconds: u64,
	timeout: Duration,
) -> Result<(), Error> {
	if super::apksim::instance(None, id, timeout)?.is_some() {
		return Err(super::apksim::unsupported("video recording is unavailable"));
	}

	// The run directory name contains only a timestamp, PID and per-process
	// counter. Never interpolate user-provided paths into an adb shell command.
	let run = path
		.parent()
		.and_then(Path::file_name)
		.and_then(|name| name.to_str())
		.ok_or_else(|| record_error("missing run id"))?;
	let device_path = format!("/data/local/tmp/leptoskit-{run}-{index}.mp4");
	let mut start = tools::adb(id);
	start.args([
		"shell",
		"screenrecord",
		"--time-limit",
		&seconds.to_string(),
		&device_path,
	]);
	let result = tools::run_checked(
		None,
		"adb",
		&mut start,
		Duration::from_secs(seconds) + timeout,
	)
	.and_then(|_| {
		let mut pull = tools::adb(id);
		pull.args(["pull", &device_path]).arg(path);
		tools::run_checked(None, "adb", &mut pull, timeout).map(|_| ())
	});
	let mut remove = tools::adb(id);
	remove.args(["shell", "rm", "-f", &device_path]);

	if let Err(cleanup) = tools::run_checked(None, "adb", &mut remove, timeout) {
		let primary = result
			.err()
			.map(|error| format!("{error}. "))
			.unwrap_or_default();

		return Err(record_error(format!(
			"{primary}could not remove {device_path}: {cleanup}"
		)));
	}

	result
}

#[cfg(not(unix))]
fn simulator(_: &str, _: &Path, _: Duration, _: &Target) -> Result<(), Error> {
	Err(Error::Configuration(
		"iOS recording needs a Mac with Xcode".to_owned(),
	))
}

/// simctl has no duration flag. Bound startup and finalization separately
/// because neither interval is part of the requested recording.
#[cfg(unix)]
fn simulator(id: &str, path: &Path, duration: Duration, target: &Target) -> Result<(), Error> {
	use rustix::process::Pid;
	use rustix::process::Signal;
	use rustix::process::kill_process_group;
	use std::process::Stdio;
	use std::sync::mpsc;

	let mut command = tools::simctl();
	command
		.args(["io", id, "recordVideo", "--codec=h264"])
		.arg(path)
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::piped());
	tools::isolate_command(&mut command);
	let mut child = command
		.spawn()
		.map_err(|error| record_error(format!("starting simctl: {error}")))?;
	let stderr = child.stderr.take().expect("piped simctl stderr");
	let (sender, started) = mpsc::channel();
	std::thread::spawn(move || {
		let mut reader = std::io::BufReader::new(stderr);
		let _ = sender.send(wait_for_start(&mut reader));
		// Keep draining after readiness. Waiting for EOF here on the caller's
		// thread would hang if another process inherited the pipe.
		let _ = std::io::copy(&mut reader, &mut std::io::sink());
	});

	let startup = Duration::from_secs(target.startup_seconds.min(60));
	let grace = Duration::from_secs(target.command_seconds);
	let result = (|| {
		started
			.recv_timeout(startup)
			.map_err(|_| Error::Timeout("waiting for simctl Recording started".to_owned()))??;

		if let Some(status) = wait_for_exit(&mut child, duration)? {
			return Err(record_error(format!("simctl stopped early ({status})")));
		}

		// SIGINT asks simctl to flush the movie index before exiting.
		kill_process_group(Pid::from_child(&child), Signal::INT).map_err(std::io::Error::from)?;

		match wait_for_exit(&mut child, grace)? {
			Some(status) if status.success() => Ok(()),
			Some(status) => Err(record_error(format!("simctl exited with {status}"))),
			None => Err(Error::Timeout("finalizing simctl video".to_owned())),
		}
	})();

	if result.is_err() && child.try_wait()?.is_none() {
		tools::terminate_child(&mut child)?;

		if wait_for_exit(&mut child, Duration::from_secs(2))?.is_none() {
			return Err(Error::Timeout("stopping simctl".to_owned()));
		}
	}

	result
}

#[cfg(unix)]
fn wait_for_start(reader: &mut impl std::io::BufRead) -> Result<(), Error> {
	const MAX_DIAGNOSTIC_BYTES: u64 = 16 * 1024;
	let mut prefix = Vec::new();

	// The status text may span writes and may not end in a newline.
	for byte in reader.take(MAX_DIAGNOSTIC_BYTES).bytes() {
		prefix.push(byte?);

		if prefix.ends_with(b"Recording started") {
			return Ok(());
		}
	}

	Err(record_error(format!(
		"simctl did not start recording: {}",
		String::from_utf8_lossy(&prefix).trim()
	)))
}

#[cfg(unix)]
fn wait_for_exit(
	child: &mut std::process::Child,
	timeout: Duration,
) -> Result<Option<std::process::ExitStatus>, Error> {
	let start = std::time::Instant::now();

	loop {
		let status = child.try_wait()?;
		let remaining = timeout.saturating_sub(start.elapsed());

		if status.is_some() || remaining.is_zero() {
			return Ok(status);
		}

		std::thread::sleep(remaining.min(Duration::from_millis(20)));
	}
}

/// MOV and MP4 both need media data and a finalized movie index. Inspect
/// only top-level box headers, seeking over the potentially large payload.
fn check_movie(path: &Path) -> Result<(), Error> {
	const HEADER: u64 = 8;
	const EXTENDED_HEADER: u64 = 16;
	let mut file = fs::File::open(path)?;
	let length = file.metadata()?.len();
	let mut offset = 0;
	let mut media = false;
	let mut index = false;

	while offset < length {
		let mut header = [0; 8];
		file.read_exact(&mut header)?;
		let size = u32::from_be_bytes(header[..4].try_into().expect("four size bytes"));

		let (size, header_size) = match size {
			0 => (length - offset, HEADER),
			1 => {
				let mut extended = [0; 8];
				file.read_exact(&mut extended)?;
				(u64::from_be_bytes(extended), EXTENDED_HEADER)
			}
			size => (u64::from(size), HEADER),
		};

		if size < header_size || size > length - offset {
			return Err(record_error("invalid or truncated movie"));
		}

		media |= &header[4..] == b"mdat" && size > header_size;
		index |= &header[4..] == b"moov" && size > header_size;
		offset += size;
		file.seek(SeekFrom::Start(offset))?;
	}

	if media && index {
		Ok(())
	} else {
		Err(record_error("movie is missing media data or its index"))
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::super::Document;
	use super::super::Step;

	#[test]
	fn recording_checks_the_device_and_duration_before_the_first_step() {
		let mut document = Document::from_json(json!({
			"target": {"kind":"android", "device":"emulator-5592"},
			"steps": [{"action":"wait", "milliseconds":1}, {"action":"device_record"}]
		}))
		.unwrap();
		document.validate().unwrap();
		assert!(matches!(
			document.steps[1],
			Step::DeviceRecord { seconds: 10 }
		));
		assert_eq!(document.steps[1].action_name(), "device_record");

		for seconds in [0, 1, 180, 181] {
			document.steps[1] = Step::DeviceRecord { seconds };
			assert_eq!(document.validate().is_ok(), matches!(seconds, 1 | 180));
		}

		document.steps[1] = Step::DeviceRecord { seconds: 1 };

		for target in [
			json!({"kind":"android"}),
			json!({"kind":"android", "device":"phone", "remote":"lab"}),
			json!({"kind":"ios_simulator", "device":"booted"}),
			json!({"kind":"ios_simulator", "device":"SIM", "remote":"lab"}),
			json!({"kind":"ios_device", "device":"PHONE"}),
			json!({"kind":"macos"}),
			json!({"kind":"web", "url":"https://example.com"}),
		] {
			document.target = serde_json::from_value(target).unwrap();
			assert!(document.validate().is_err(), "{:?}", document.target.kind);
		}
	}
}
