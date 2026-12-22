//! Ending what a build left running.
//!
//! A build's own process group ends with it, but a step of it can start a
//! process in a session of its own, which outlives the group. Where
//! `BuildKit` can't give each step a PID namespace, that process would still
//! run beside the next build, which may be another organisation's. The
//! worker adopts such orphans, and ends every process under it once a build
//! is over: a build worker runs one job at a time, so none is another job's.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::time::Duration;

use rustix::process::Pid;
use rustix::process::Signal;
use rustix::process::WaitOptions;

/// How many times the process table is read before what is left is given up
/// on: a process that keeps forking is ended in a few.
const ROUNDS: usize = 100;

/// How long a killed process has to go before the table is read again.
const PAUSE: Duration = Duration::from_millis(20);

/// Makes this process the parent of whatever its children leave behind.
/// Only Linux can; elsewhere an orphan goes to the system's first process.
///
/// # Errors
///
/// When the kernel refuses.
#[cfg_attr(
	not(target_os = "linux"),
	expect(
		clippy::unnecessary_wraps,
		reason = "only Linux has something to refuse"
	)
)]
pub(crate) fn adopt() -> std::io::Result<()> {
	#[cfg(target_os = "linux")]
	rustix::process::set_child_subreaper(Some(rustix::process::getpid()))?;

	Ok(())
}

/// Kills every process under this one, and waits for them to go. Returns how
/// many were running, and whether any still is.
pub(crate) async fn end() -> (usize, bool) {
	let mut ended = BTreeSet::new();

	for _ in 0..ROUNDS {
		let running = running_under(std::process::id());

		if running.is_empty() {
			return (ended.len(), false);
		}

		for pid in running {
			if let Some(id) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
				let _ = rustix::process::kill_process(id, Signal::KILL);
				ended.insert(pid);
			}
		}

		tokio::time::sleep(PAUSE).await;
	}

	(ended.len(), true)
}

/// The processes under `ancestor` that still run. Those that have ended and
/// are `ancestor`'s own are reaped on the way.
fn running_under(ancestor: u32) -> Vec<u32> {
	let mut children: BTreeMap<u32, Vec<(u32, bool)>> = BTreeMap::new();

	for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
		let Some(pid) = entry
			.file_name()
			.to_str()
			.and_then(|name| name.parse::<u32>().ok())
		else {
			continue;
		};
		let Some((ended, parent)) = std::fs::read_to_string(entry.path().join("stat"))
			.ok()
			.as_deref()
			.and_then(parse_stat)
		else {
			continue;
		};
		children.entry(parent).or_default().push((pid, ended));
	}

	let mut running = Vec::new();
	let mut parents = vec![ancestor];

	while let Some(parent) = parents.pop() {
		for &(pid, ended) in children.get(&parent).into_iter().flatten() {
			parents.push(pid);

			if !ended {
				running.push(pid);
			} else if parent == ancestor
				&& let Some(id) = i32::try_from(pid).ok().and_then(Pid::from_raw)
			{
				let _ = rustix::process::waitpid(Some(id), WaitOptions::NOHANG);
			}
		}
	}

	running
}

/// Whether a process has ended, and its parent, from its `/proc/<pid>/stat`.
/// Its name is in brackets and may hold any character, brackets too.
fn parse_stat(stat: &str) -> Option<(bool, u32)> {
	let (_, after) = stat.rsplit_once(')')?;
	let mut fields = after.split_ascii_whitespace();
	let state = fields.next()?;
	let parent = fields.next()?.parse().ok()?;

	Some((matches!(state, "Z" | "X"), parent))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_process_name_cannot_hide_its_state_or_parent() {
		assert_eq!(parse_stat("7 (sleep) S 3 7 7 0"), Some((false, 3)));
		assert_eq!(parse_stat("7 (a) S 1 (b) Z 3 7"), Some((true, 3)));
		assert_eq!(parse_stat("7 (cut"), None);
	}

	/// In a process of its own, since it ends every child it finds: another
	/// test's too.
	#[cfg(target_os = "linux")]
	#[test]
	fn a_process_that_left_its_builds_session_is_ended() {
		const CHILD: &str = "LEPTOSKIT_TEST_LEFTOVERS";

		if std::env::var_os(CHILD).is_none() {
			let status = std::process::Command::new(std::env::current_exe().unwrap())
				.args([
					"--exact",
					"leftovers::tests::a_process_that_left_its_builds_session_is_ended",
				])
				.env(CHILD, "1")
				.status()
				.unwrap();
			assert!(status.success());

			return;
		}

		adopt().unwrap();
		let build = std::process::Command::new("sh")
			.args(["-c", "setsid sleep 600 >/dev/null 2>&1 & sleep 0.2"])
			.status()
			.unwrap();
		assert!(build.success());
		assert_eq!(running_under(std::process::id()).len(), 1);

		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_time()
			.build()
			.unwrap();
		assert_eq!(runtime.block_on(end()), (1, false));
		assert!(running_under(std::process::id()).is_empty());
	}
}
