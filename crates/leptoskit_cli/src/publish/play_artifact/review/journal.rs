//! The receipt records intent before each irreversible boundary. A crash
//! before commit requires manual inspection. Resume only reads from Play.

use std::fs;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;

use super::Args;
use super::Observation;
use super::TRACK;

#[derive(Deserialize, Serialize, PartialEq)]
struct Receipt {
	package: String,
	track: String,
	version: String,
	build: u64,
	sha256: String,
	edit: String,
	confirming: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	observed: Option<Observation>,
}

impl Receipt {
	fn new(args: &Args, edit: &str, confirming: bool) -> Self {
		Self {
			package: args.bundle_id.clone(),
			track: TRACK.into(),
			version: args.marketing_version.clone(),
			build: args.build_number,
			sha256: args.sha256.to_ascii_lowercase(),
			edit: edit.to_owned(),
			confirming,
			observed: None,
		}
	}
}

pub(super) struct Journal {
	directory: File,
	path: PathBuf,
}

impl Journal {
	pub(super) fn open(dir: &Path, args: &Args) -> Result<Self> {
		#[cfg(unix)]
		{
			use std::os::unix::fs::DirBuilderExt as _;
			fs::DirBuilder::new()
				.recursive(true)
				.mode(0o700)
				.create(dir)?;
		}
		private(dir, true)?;
		let directory = File::open(dir)?;
		directory
			.try_lock()
			.context("another Play submission is using this state directory")?;
		let path = dir.join(format!(
			"{}-{TRACK}-{}.json",
			args.bundle_id, args.build_number
		));
		Ok(Self { directory, path })
	}

	pub(super) fn require_new(&self) -> Result<()> {
		ensure!(
			!self.path.try_exists()?,
			"a Play submission was already attempted for this build. Use --resume"
		);
		Ok(())
	}

	pub(super) fn require_commit_attempt(&self, args: &Args) -> Result<String> {
		private(&self.path, false).context("no private submission record for --resume")?;
		let mut saved: Receipt = serde_json::from_slice(&fs::read(&self.path)?)
			.context("invalid Play submission record")?;
		// An observation is only an operator report. Discard it before checking
		// the original commit boundary and binding the edit to this artifact.
		saved.observed = None;
		ensure!(
			!saved.edit.is_empty() && saved == Receipt::new(args, &saved.edit, true),
			"submission incomplete or release identity changed. Inspect Play Console instead of retrying"
		);
		Ok(saved.edit)
	}

	pub(super) fn opening(&self, args: &Args) -> Result<()> {
		self.save(&Receipt::new(args, "", false))
	}

	pub(super) fn prepare(&self, args: &Args, edit: &str) -> Result<()> {
		ensure!(!edit.is_empty(), "empty Play edit ID");
		self.save(&Receipt::new(args, edit, false))
	}

	pub(super) fn confirming(&self, args: &Args, edit: &str) -> Result<()> {
		self.save(&Receipt::new(args, edit, true))
	}

	pub(super) fn record(&self, args: &Args, edit: &str, status: Observation) -> Result<()> {
		ensure!(!edit.is_empty(), "empty Play edit ID");
		let mut receipt = Receipt::new(args, edit, true);
		receipt.observed = Some(status);
		self.save(&receipt)
			.context("recording the Play production status")
	}

	fn save(&self, receipt: &Receipt) -> Result<()> {
		let mut temp =
			tempfile::NamedTempFile::new_in(self.path.parent().context("invalid state path")?)?;
		temp.write_all(&serde_json::to_vec(receipt)?)?;
		temp.as_file().sync_all()?;

		if receipt.edit.is_empty() {
			temp.persist_noclobber(&self.path)?;
		} else {
			temp.persist(&self.path)?;
		}

		self.directory.sync_all()?;
		Ok(())
	}
}

#[cfg(unix)]
fn private(path: &Path, directory: bool) -> Result<()> {
	use std::os::unix::fs::MetadataExt as _;
	let info = fs::symlink_metadata(path)?;
	ensure!(
		info.uid() == rustix::process::geteuid().as_raw()
			&& if directory {
				info.is_dir() && info.mode() & 0o777 == 0o700
			} else {
				info.is_file() && info.nlink() == 1 && info.mode() & 0o777 == 0o600
			},
		"Play state must be owner-only (0700 directory and 0600 file, no links)"
	);
	Ok(())
}

#[cfg(not(unix))]
fn private(_: &Path, _: bool) -> Result<()> {
	anyhow::bail!("managed review requires a Unix runner with owner-only storage")
}
