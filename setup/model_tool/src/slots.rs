//! Cross-process concurrency control using kernel-managed file locks.
//!
//! Each `stone` invocation claims one primary slot out of `cores` before
//! loading `libktx` or allocating texture buffers, keeping active workers and
//! peak memory bounded when 32 or 128 jobs launch simultaneously. Any
//! remaining free slots are claimed transiently as helper threads only when no
//! sibling process is queued for a primary slot.

use std::{
	env,
	fs::{self, File, OpenOptions},
	path::{Path, PathBuf},
	process, thread,
	time::Duration,
};

const MAX_SLOTS: usize = 16;
const WAIT_POLL_MS: u64 = 1;

fn slot_dir() -> PathBuf {
	env::temp_dir().join("leptoskit-model-tool-slots")
}

fn open_lock_file(path: &Path) -> Option<File> {
	OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(path)
		.ok()
}

pub struct SlotPool {
	dir: PathBuf,
	cores: usize,
	primary_idx: usize,
	primary: Option<File>,
}

pub struct HelperSlots {
	guards: Vec<File>,
}

impl HelperSlots {
	pub fn total_threads(&self) -> usize {
		1 + self.guards.len()
	}
}

impl SlotPool {
	/// Acquires one primary execution slot, queuing behind `head.lock` if all
	/// `cores` slots are held by sibling processes.
	pub fn acquire_primary() -> Self {
		let cores = thread::available_parallelism()
			.map_or(1, usize::from)
			.clamp(1, MAX_SLOTS);
		let dir = slot_dir();

		if cores <= 1 || fs::create_dir_all(&dir).is_err() {
			return Self {
				dir,
				cores: 1,
				primary_idx: 0,
				primary: None,
			};
		}

		let start = (process::id() as usize) % cores;

		if let Some((idx, file)) = try_claim_any(&dir, cores, start) {
			return Self {
				dir,
				cores,
				primary_idx: idx,
				primary: Some(file),
			};
		}

		let waiters = open_lock_file(&dir.join("waiters.lock"));
		let _waiter_mark = waiters.filter(|file| file.lock_shared().is_ok());

		let Some(head) = open_lock_file(&dir.join("head.lock")) else {
			return Self {
				dir,
				cores,
				primary_idx: start,
				primary: None,
			};
		};

		if head.lock().is_err() {
			return Self {
				dir,
				cores,
				primary_idx: start,
				primary: None,
			};
		}

		let mut probe_start = start;

		loop {
			if let Some((idx, file)) = try_claim_any(&dir, cores, probe_start) {
				drop(head);

				return Self {
					dir,
					cores,
					primary_idx: idx,
					primary: Some(file),
				};
			}

			probe_start = (probe_start + 1) % cores;
			thread::sleep(Duration::from_millis(WAIT_POLL_MS));
		}
	}

	/// Claims currently idle slots as helper threads unless another process is
	/// queued for a primary slot.
	pub fn acquire_helpers(&self, max_helpers: usize) -> HelperSlots {
		if self.cores <= 1 || max_helpers == 0 || self.primary.is_none() || has_waiters(&self.dir) {
			return HelperSlots { guards: Vec::new() };
		}

		let cap = max_helpers.min(self.cores - 1);
		let mut guards = Vec::with_capacity(cap);

		for step in 1..self.cores {
			if guards.len() >= cap {
				break;
			}

			let idx = (self.primary_idx + step) % self.cores;
			let path = self.dir.join(format!("slot.{idx}.lock"));

			if let Some(file) = open_lock_file(&path)
				&& file.try_lock().is_ok()
			{
				guards.push(file);
			}
		}

		HelperSlots { guards }
	}
}

fn has_waiters(dir: &Path) -> bool {
	let Some(file) = open_lock_file(&dir.join("waiters.lock")) else {
		return false;
	};

	file.try_lock().is_err()
}

fn try_claim_any(dir: &Path, cores: usize, start: usize) -> Option<(usize, File)> {
	for step in 0..cores {
		let idx = (start + step) % cores;
		let path = dir.join(format!("slot.{idx}.lock"));

		if let Some(file) = open_lock_file(&path)
			&& file.try_lock().is_ok()
		{
			return Some((idx, file));
		}
	}

	None
}
