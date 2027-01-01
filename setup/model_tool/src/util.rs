//! Lightweight error and staging directory utilities so `leptoskit_model_tool`
//! needs neither `anyhow` nor `tempfile` in its dependency graph.

use std::{
	fmt, fs, io,
	path::{Path, PathBuf},
	process,
	sync::atomic::{AtomicU64, Ordering},
};

const MAX_STAGE_ATTEMPTS: usize = 1024;

pub struct Error(String);

impl fmt::Debug for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for Error {}

impl From<String> for Error {
	fn from(s: String) -> Self {
		Self(s)
	}
}

impl From<&str> for Error {
	fn from(s: &str) -> Self {
		Self(s.to_owned())
	}
}

impl From<io::Error> for Error {
	fn from(err: io::Error) -> Self {
		Self(err.to_string())
	}
}

impl From<std::num::ParseIntError> for Error {
	fn from(err: std::num::ParseIntError) -> Self {
		Self(err.to_string())
	}
}

impl From<std::array::TryFromSliceError> for Error {
	fn from(err: std::array::TryFromSliceError) -> Self {
		Self(err.to_string())
	}
}

impl From<serde_json::Error> for Error {
	fn from(err: serde_json::Error) -> Self {
		Self(err.to_string())
	}
}

impl From<leptoskit_3d::LoadError> for Error {
	fn from(err: leptoskit_3d::LoadError) -> Self {
		Self(err.to_string())
	}
}

impl From<leptoskit_3d::Ktx2Error> for Error {
	fn from(err: leptoskit_3d::Ktx2Error) -> Self {
		Self(err.to_string())
	}
}

#[cfg(feature = "preview")]
impl From<leptoskit_3d::Error> for Error {
	fn from(err: leptoskit_3d::Error) -> Self {
		Self(err.to_string())
	}
}

#[cfg(feature = "preview")]
impl From<png::EncodingError> for Error {
	fn from(err: png::EncodingError) -> Self {
		Self(err.to_string())
	}
}

impl From<bevy_mikktspace::GenerateTangentSpaceError> for Error {
	fn from(err: bevy_mikktspace::GenerateTangentSpaceError) -> Self {
		Self(err.to_string())
	}
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn err(msg: impl Into<String>) -> Error {
	Error(msg.into())
}

pub trait ContextExt<T> {
	fn context(self, msg: &str) -> Result<T>;
}

impl<T, E: fmt::Display> ContextExt<T> for std::result::Result<T, E> {
	fn context(self, msg: &str) -> Result<T> {
		self.map_err(|e| Error(format!("{msg}: {e}")))
	}
}

impl<T> ContextExt<T> for Option<T> {
	fn context(self, msg: &str) -> Result<T> {
		self.ok_or_else(|| Error(msg.to_owned()))
	}
}

macro_rules! ensure {
	($cond:expr, $($arg:tt)+) => {
		if !$cond {
			return Err($crate::util::err(format!($($arg)+)));
		}
	};
}

macro_rules! bail {
	($($arg:tt)+) => {
		return Err($crate::util::err(format!($($arg)+)))
	};
}

pub(crate) use {bail, ensure};

/// RAII temporary staging directory created atomically inside a chosen parent.
pub struct StageDir {
	path: PathBuf,
	active: bool,
}

fn try_create_stage(candidate: &Path) -> Result<bool> {
	match fs::create_dir(candidate) {
		Ok(()) => Ok(true),
		Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
		Err(err) => Err(err.into()),
	}
}

impl StageDir {
	pub fn new_in(parent: &Path) -> Result<Self> {
		static SEQ: AtomicU64 = AtomicU64::new(0);
		let pid = process::id();

		for _ in 0..MAX_STAGE_ATTEMPTS {
			let seq = SEQ.fetch_add(1, Ordering::Relaxed);
			let candidate = parent.join(format!(".lk-model-{pid}-{seq}"));

			if try_create_stage(&candidate)? {
				return Ok(Self {
					path: candidate,
					active: true,
				});
			}
		}

		bail!(
			"failed to allocate unique staging directory in {}",
			parent.display()
		)
	}

	pub fn path(&self) -> &Path {
		&self.path
	}

	pub fn rename_to(mut self, dest: &Path) -> Result<()> {
		fs::rename(&self.path, dest)?;
		self.active = false;

		Ok(())
	}
}

impl Drop for StageDir {
	fn drop(&mut self) {
		if self.active {
			let _ = fs::remove_dir_all(&self.path);
		}
	}
}
