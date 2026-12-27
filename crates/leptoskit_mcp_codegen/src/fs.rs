//! Safe disk writing and `--check` CI drift verification for generated plugins.

use std::path::Path;
use std::path::PathBuf;

use crate::types::CodegenError;
use crate::types::FileScope;
use crate::types::GeneratedFile;

/// Summary returned after writing generated plugin files to disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteReport {
	/// Files created or updated on disk.
	pub written: Vec<PathBuf>,
	/// Files already matching byte-for-byte (left untouched).
	pub unchanged: Vec<PathBuf>,
}

/// Summary returned by [`check_generated`] when verifying files against disk
/// without mutating anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriftReport {
	/// Expected files that do not exist on disk yet.
	pub missing: Vec<PathBuf>,
	/// Existing files whose on-disk bytes differ from freshly generated output.
	pub drifted: Vec<PathBuf>,
	/// Files matching byte-for-byte.
	pub in_sync: Vec<PathBuf>,
}

impl DriftReport {
	/// Returns `true` when every generated file exists on disk and matches
	/// byte-for-byte.
	#[must_use]
	pub fn is_clean(&self) -> bool {
		self.missing.is_empty() && self.drifted.is_empty()
	}
}

/// Resolves the destination path for a [`GeneratedFile`] relative to
/// `project_root` and `bundle_dir`.
#[must_use]
pub fn resolve_output_path(
	project_root: &Path,
	bundle_dir: &Path,
	file: &GeneratedFile,
) -> PathBuf {
	match file.scope {
		FileScope::Bundle => bundle_dir.join(&file.path),
		FileScope::RepoRoot => project_root.join(&file.path),
	}
}

/// Writes `files` to disk, creating parent directories as needed and skipping
/// rewrites when on-disk contents already match byte-for-byte.
///
/// # Errors
///
/// Returns [`CodegenError::Io`] on any filesystem error.
pub fn write_generated(
	project_root: &Path,
	bundle_dir: &Path,
	files: &[GeneratedFile],
) -> Result<WriteReport, CodegenError> {
	let mut report = WriteReport::default();

	for file in files {
		let target = resolve_output_path(project_root, bundle_dir, file);

		if let Ok(existing) = std::fs::read(&target)
			&& existing == file.contents
		{
			report.unchanged.push(target);
			continue;
		}

		if let Some(parent) = target.parent() {
			std::fs::create_dir_all(parent).map_err(|source| CodegenError::Io {
				path: parent.to_path_buf(),
				source,
			})?;
		}

		std::fs::write(&target, &file.contents).map_err(|source| CodegenError::Io {
			path: target.clone(),
			source,
		})?;

		report.written.push(target);
	}

	Ok(report)
}

/// Verifies that every generated file exists on disk and matches byte-for-byte
/// without modifying the filesystem.
///
/// # Errors
///
/// Returns [`CodegenError::Io`] if reading an existing file fails for a reason
/// other than `NotFound`.
pub fn check_generated(
	project_root: &Path,
	bundle_dir: &Path,
	files: &[GeneratedFile],
) -> Result<DriftReport, CodegenError> {
	let mut report = DriftReport::default();

	for file in files {
		let target = resolve_output_path(project_root, bundle_dir, file);

		match std::fs::read(&target) {
			Ok(existing) if existing == file.contents => report.in_sync.push(target),
			Ok(_) => report.drifted.push(target),

			Err(err) if err.kind() == std::io::ErrorKind::NotFound => report.missing.push(target),
			Err(source) => {
				return Err(CodegenError::Io {
					path: target,
					source,
				});
			}
		}
	}

	Ok(report)
}
