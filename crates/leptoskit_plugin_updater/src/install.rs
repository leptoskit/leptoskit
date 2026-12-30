//! Platform atomic binary/bundle installation, safe archive extraction, OS
//! signature enforcement, rollback on swap failure, and process relaunch.

use std::fs;
use std::io::Read;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use flate2::read::GzDecoder;

use crate::Error;
use crate::feed::ArtifactFormat;
use crate::feed::TargetPlatformId;
use crate::signing::DefaultOsSignatureVerifier;
use crate::signing::OsSignatureVerifier;
use crate::signing::PlatformSigningPolicy;
use crate::staging::VersionStore;

/// Environment variable passed to the relaunched process so it knows which
/// version it upgraded from and can confirm + clean up old versions immediately.
pub const UPDATED_FROM_ENV: &str = "LEPTOSKIT_UPDATED_FROM";

/// Maximum decompressed bytes extracted from a single release archive (1 GiB).
const MAX_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;
/// Maximum number of entries in a release archive (prevents tar bombs).
const MAX_ARCHIVE_ENTRIES: usize = 32_768;

/// Input describing a verified staged artifact ready to replace the running app.
#[derive(Debug, Clone)]
pub struct InstallRequest {
	/// Target desktop architecture.
	pub target: TargetPlatformId,
	/// Currently running version (recorded in backups & `LEPTOSKIT_UPDATED_FROM`).
	pub current_version: String,
	/// Target version being installed.
	pub target_version: String,
	/// Packaging format of `artifact_path`.
	pub format: ArtifactFormat,
	/// Path to the verified downloaded/patched artifact on disk.
	pub artifact_path: PathBuf,
	/// Live installed executable or `.app` bundle to replace.
	pub install_target: PathBuf,
	/// Signing policy to enforce with [`OsSignatureVerifier`].
	pub signing_policy: PlatformSigningPolicy,
	/// Whether to spawn the updated application immediately after swapping.
	pub relaunch: bool,
	/// Arguments to forward when relaunching the app.
	pub relaunch_args: Vec<String>,
}

/// Outcome returned after an atomic install swap completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
	/// Live path that now holds the new version.
	pub installed_path: PathBuf,
	/// Backup directory created for the previous version, if any.
	pub backup_dir: Option<PathBuf>,
	/// Whether a relaunched process was spawned.
	pub relaunched: bool,
}

/// Platform-specific installer that verifies OS signatures, atomically swaps
/// the installed application, records rollback backups, and relaunches.
pub trait PlatformInstaller: Send + Sync {
	/// Performs the atomic replacement for `request`, updating `store`.
	///
	/// # Errors
	///
	/// Returns [`Error::Native`] if extraction, OS signature verification, or
	/// atomic swap fails (restoring the previous version on swap failure).
	fn install(
		&self,
		request: &InstallRequest,
		store: &mut VersionStore,
	) -> Result<InstallOutcome, Error>;
}

/// Default production installer supporting macOS `.app` bundles, Windows
/// `.exe`/`.msi`/`.msix`, and Linux executables / `.AppImage` / `.tar.gz`.
pub struct DefaultPlatformInstaller {
	os_verifier: Box<dyn OsSignatureVerifier>,
}

impl std::fmt::Debug for DefaultPlatformInstaller {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("DefaultPlatformInstaller")
			.finish_non_exhaustive()
	}
}

impl Default for DefaultPlatformInstaller {
	fn default() -> Self {
		Self {
			os_verifier: Box::new(DefaultOsSignatureVerifier::default()),
		}
	}
}

impl DefaultPlatformInstaller {
	/// Creates an installer with a custom [`OsSignatureVerifier`] (for pinning
	/// an Apple Team ID, Windows Authenticode publisher, or testing).
	#[must_use]
	pub fn with_os_verifier(os_verifier: impl OsSignatureVerifier + 'static) -> Self {
		Self {
			os_verifier: Box::new(os_verifier),
		}
	}
}

impl PlatformInstaller for DefaultPlatformInstaller {
	fn install(
		&self,
		request: &InstallRequest,
		store: &mut VersionStore,
	) -> Result<InstallOutcome, Error> {
		let stage_dir = store.staging_dir_for(&request.target_version);

		if stage_dir.exists() {
			let _ = fs::remove_dir_all(&stage_dir);
		}

		fs::create_dir_all(&stage_dir)
			.map_err(|error| Error::Native(format!("create staging dir: {error}")))?;

		// 1. Extract or stage the candidate payload.
		let candidate_path = prepare_candidate(request, &stage_dir)?;

		// 2. Verify OS-native code signature (macOS codesign / Windows Authenticode)
		//    BEFORE mutating the live installation.
		self.os_verifier.verify_native_binary(
			&candidate_path,
			request.target,
			request.signing_policy,
		)?;

		// 3. Perform platform-appropriate atomic backup & replacement.
		let backup_dir = store.backup_dir_for(&request.current_version);

		if backup_dir.exists() {
			let _ = fs::remove_dir_all(&backup_dir);
		}

		fs::create_dir_all(&backup_dir)
			.map_err(|error| Error::Native(format!("create backup dir: {error}")))?;

		let installed_path = match request.target {
			TargetPlatformId::MacosAarch64
			| TargetPlatformId::MacosX86_64
			| TargetPlatformId::MacosUniversal => {
				swap_macos_bundle(&candidate_path, &request.install_target, &backup_dir)?
			}
			TargetPlatformId::WindowsX86_64 | TargetPlatformId::WindowsAarch64 => {
				swap_windows_binary(request, &candidate_path, &backup_dir)?
			}
			TargetPlatformId::LinuxX86_64 | TargetPlatformId::LinuxAarch64 => {
				swap_linux_binary(&candidate_path, &request.install_target, &backup_dir)?
			}
		};

		// 4. Record durable trial & backup metadata before relaunching.
		store.record_swap_started(
			&request.current_version,
			&request.target_version,
			Some(&backup_dir),
		)?;

		// 5. Spawn the updated executable when requested.
		let relaunched = if request.relaunch {
			spawn_relaunch(
				request.target,
				&installed_path,
				&request.current_version,
				&request.relaunch_args,
			)?;
			true
		} else {
			false
		};

		Ok(InstallOutcome {
			installed_path,
			backup_dir: Some(backup_dir),
			relaunched,
		})
	}
}

/// Resolves the live application path for the currently running executable
/// (returning the enclosing `.app` bundle on macOS, or `current_exe()` on
/// Linux and Windows).
///
/// # Errors
///
/// Returns [`Error::Native`] if the running executable path cannot be queried.
pub fn current_install_target() -> Result<PathBuf, Error> {
	let exe = std::env::current_exe()
		.map_err(|error| Error::Native(format!("resolve current executable: {error}")))?;

	#[cfg(target_os = "macos")]
	{
		// Walk up from `App.app/Contents/MacOS/App` to `App.app`.
		for ancestor in exe.ancestors() {
			if ancestor
				.extension()
				.and_then(|ext| ext.to_str())
				.is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
			{
				return Ok(ancestor.to_path_buf());
			}
		}
	}

	Ok(exe)
}

fn prepare_candidate(request: &InstallRequest, stage_dir: &Path) -> Result<PathBuf, Error> {
	match request.format {
		ArtifactFormat::TarGz => {
			extract_tar_gz_safe(&request.artifact_path, stage_dir)?;
			find_staged_payload(stage_dir, request.target, &request.install_target)
		}
		ArtifactFormat::Zip => {
			// On macOS, use `ditto -x -k` which preserves Mach-O signatures,
			// resource forks, and symlinks cleanly.
			#[cfg(target_os = "macos")]
			{
				let status = Command::new("ditto")
					.args(["-x", "-k"])
					.arg(&request.artifact_path)
					.arg(stage_dir)
					.status()
					.map_err(|error| Error::Native(format!("invoke ditto: {error}")))?;

				if !status.success() {
					return Err(Error::Native("ditto archive extraction failed".into()));
				}

				find_staged_payload(stage_dir, request.target, &request.install_target)
			}
			#[cfg(not(target_os = "macos"))]
			{
				Err(Error::Native(
					"zip extraction is only built-in on macOS; use tar.gz or standalone binaries \
					 on Linux/Windows"
						.into(),
				))
			}
		}
		ArtifactFormat::Binary
		| ArtifactFormat::Exe
		| ArtifactFormat::AppImage
		| ArtifactFormat::Msi
		| ArtifactFormat::Msix
		| ArtifactFormat::Dmg
		| ArtifactFormat::Deb
		| ArtifactFormat::Rpm => {
			let filename = request
				.artifact_path
				.file_name()
				.ok_or_else(|| Error::Native("artifact path has no filename".into()))?;
			let staged = stage_dir.join(filename);
			fs::copy(&request.artifact_path, &staged)
				.map_err(|error| Error::Native(format!("stage artifact: {error}")))?;
			set_executable_if_unix(&staged)?;
			Ok(staged)
		}
	}
}

/// Extracts a `.tar.gz` archive safely into `dest`, rejecting path traversal
/// (`..`), absolute paths, symlinks escaping `dest`, and archive bombs.
///
/// # Errors
///
/// Returns [`Error::Native`] if the archive is corrupt or unsafe.
pub fn extract_tar_gz_safe(archive_path: &Path, dest: &Path) -> Result<(), Error> {
	let file = fs::File::open(archive_path)
		.map_err(|error| Error::Native(format!("open archive: {error}")))?;
	let decoder = GzDecoder::new(file);
	let mut archive = tar::Archive::new(decoder);

	fs::create_dir_all(dest)
		.map_err(|error| Error::Native(format!("create extract dir: {error}")))?;
	let canonical_dest = fs::canonicalize(dest)
		.map_err(|error| Error::Native(format!("canonicalize extract dir: {error}")))?;

	let entries = archive
		.entries()
		.map_err(|error| Error::Native(format!("read tar entries: {error}")))?;

	let mut total_bytes = 0u64;
	let mut count = 0usize;

	for entry in entries {
		count += 1;

		if count > MAX_ARCHIVE_ENTRIES {
			return Err(Error::Native("archive exceeds maximum entry limit".into()));
		}

		let mut entry =
			entry.map_err(|error| Error::Native(format!("corrupt tar entry: {error}")))?;
		let rel = entry
			.path()
			.map_err(|error| Error::Native(format!("invalid tar path: {error}")))?
			.into_owned();

		if rel.is_absolute()
			|| rel.components().any(|c| {
				matches!(
					c,
					Component::ParentDir | Component::RootDir | Component::Prefix(_)
				)
			}) {
			return Err(Error::Native(format!(
				"archive entry escapes destination: {}",
				rel.display()
			)));
		}

		let entry_type = entry.header().entry_type();

		if entry_type.is_hard_link() {
			return Err(Error::Native(
				"archive hard links are rejected for safety".into(),
			));
		}

		if entry_type.is_symlink() {
			let link_target = entry
				.link_name()
				.map_err(|error| Error::Native(format!("read symlink target: {error}")))?
				.ok_or_else(|| Error::Native("symlink missing target".into()))?;

			if link_target.is_absolute()
				|| link_target
					.components()
					.any(|c| matches!(c, Component::ParentDir))
			{
				// Allow relative symlinks inside macOS `.app` frameworks only if
				// they stay within `dest`.
				let parent = dest
					.join(&rel)
					.parent()
					.map_or_else(|| dest.to_path_buf(), Path::to_path_buf);

				let resolved = normalize_lexical(&parent.join(&*link_target));

				if !resolved.starts_with(&canonical_dest) && !resolved.starts_with(dest) {
					return Err(Error::Native(format!(
						"archive symlink escapes destination: {} -> {}",
						rel.display(),
						link_target.display()
					)));
				}
			}
		}

		let entry_size = entry.size();
		total_bytes = total_bytes.saturating_add(entry_size);

		if total_bytes > MAX_ARCHIVE_BYTES {
			return Err(Error::Native(
				"archive exceeds maximum decompressed size limit".into(),
			));
		}

		let target_path = dest.join(&rel);

		if let Some(parent) = target_path.parent() {
			fs::create_dir_all(parent)
				.map_err(|error| Error::Native(format!("create parent dir: {error}")))?;
		}

		if entry_type.is_dir() {
			fs::create_dir_all(&target_path)
				.map_err(|error| Error::Native(format!("create tar dir: {error}")))?;
		} else if entry_type.is_file() {
			let mut out = fs::File::create(&target_path)
				.map_err(|error| Error::Native(format!("create extracted file: {error}")))?;
			let mut limited = entry.by_ref().take(entry_size.saturating_add(1));
			let copied = std::io::copy(&mut limited, &mut out)
				.map_err(|error| Error::Native(format!("extract file bytes: {error}")))?;

			if copied > entry_size {
				return Err(Error::Native("tar entry exceeded declared size".into()));
			}

			#[cfg(unix)]
			{
				use std::os::unix::fs::PermissionsExt;

				if let Ok(mode) = entry.header().mode() {
					let _ =
						fs::set_permissions(&target_path, fs::Permissions::from_mode(mode & 0o777));
				}
			}
		} else if entry_type.is_symlink() {
			#[cfg(unix)]
			if let Ok(Some(target)) = entry.link_name() {
				let _ = std::os::unix::fs::symlink(target, &target_path);
			}
		}
	}

	Ok(())
}

fn find_staged_payload(
	stage_dir: &Path,
	target: TargetPlatformId,
	install_target: &Path,
) -> Result<PathBuf, Error> {
	let is_macos = matches!(
		target,
		TargetPlatformId::MacosAarch64
			| TargetPlatformId::MacosX86_64
			| TargetPlatformId::MacosUniversal
	);

	// Prefer matching filename first.
	if let Some(expected_name) = install_target.file_name() {
		let direct = stage_dir.join(expected_name);

		if direct.exists() {
			return Ok(direct);
		}
	}

	if let Ok(entries) = fs::read_dir(stage_dir) {
		let mut first_file = None;

		for entry in entries.flatten() {
			let path = entry.path();

			if is_macos
				&& path
					.extension()
					.and_then(|e| e.to_str())
					.is_some_and(|e| e.eq_ignore_ascii_case("app"))
			{
				return Ok(path);
			}

			if path.is_file() && first_file.is_none() {
				first_file = Some(path);
			}
		}

		if let Some(file) = first_file {
			set_executable_if_unix(&file)?;

			return Ok(file);
		}
	}

	Err(Error::Native(format!(
		"no installable payload found in staged directory {}",
		stage_dir.display()
	)))
}

fn swap_macos_bundle(
	candidate: &Path,
	live_bundle: &Path,
	backup_dir: &Path,
) -> Result<PathBuf, Error> {
	// Strip Gatekeeper quarantine xattr on macOS so verified updates launch smoothly.
	#[cfg(target_os = "macos")]
	{
		let _ = Command::new("xattr")
			.args(["-dr", "com.apple.quarantine"])
			.arg(candidate)
			.status();
	}

	let backup_target = backup_dir.join(
		live_bundle
			.file_name()
			.unwrap_or_else(|| std::ffi::OsStr::new("App.app")),
	);
	let live_parent = live_bundle
		.parent()
		.ok_or_else(|| Error::Native("macOS bundle path has no parent directory".into()))?;
	let staged_sibling = live_parent.join(format!(".leptoskit-update-{}.tmp", std::process::id()));

	if staged_sibling.exists() {
		let _ = remove_any(&staged_sibling);
	}

	copy_recursive(candidate, &staged_sibling)?;

	let had_live = live_bundle.exists();

	if had_live {
		move_or_copy(live_bundle, &backup_target)?;
	}

	if let Err(error) = fs::rename(&staged_sibling, live_bundle) {
		// Roll back live bundle immediately on swap failure.
		if had_live && backup_target.exists() {
			let _ = move_or_copy(&backup_target, live_bundle);
		}

		let _ = remove_any(&staged_sibling);
		return Err(Error::Native(format!(
			"atomic macOS bundle swap failed: {error}"
		)));
	}

	Ok(live_bundle.to_path_buf())
}

fn swap_windows_binary(
	request: &InstallRequest,
	candidate: &Path,
	backup_dir: &Path,
) -> Result<PathBuf, Error> {
	if matches!(request.format, ArtifactFormat::Msi | ArtifactFormat::Msix) {
		// Installer packages are launched silently rather than binary-swapped.
		#[cfg(target_os = "windows")]
		{
			if request.format == ArtifactFormat::Msi {
				Command::new("msiexec")
					.args(["/i"])
					.arg(candidate)
					.args(["/passive", "/norestart"])
					.spawn()
					.map_err(|error| Error::Native(format!("launch msiexec: {error}")))?;
			}
		}

		return Ok(request.install_target.clone());
	}

	let live = &request.install_target;
	let backup_copy = backup_dir.join(
		live.file_name()
			.unwrap_or_else(|| std::ffi::OsStr::new("app.exe")),
	);

	if live.is_file() {
		fs::copy(live, &backup_copy)
			.map_err(|error| Error::Native(format!("backup Windows executable: {error}")))?;
	}

	// Windows forbids overwriting a running `.exe` in place, but ALLOWS
	// renaming it aside to `<exe>.<ver>.old` and moving the new `.exe` into
	// place. `VersionStore::cleanup()` deletes `.old` on next launch.
	let side_old = live.with_file_name(format!(
		"{}.{}.old",
		live.file_name()
			.and_then(|s| s.to_str())
			.unwrap_or("app.exe"),
		crate::staging::sanitize_segment(&request.current_version)
	));

	if side_old.exists() {
		let _ = fs::remove_file(&side_old);
	}

	let moved_aside = if live.exists() {
		fs::rename(live, &side_old)
			.map_err(|error| Error::Native(format!("rename running Windows exe aside: {error}")))?;
		true
	} else {
		false
	};

	if let Err(error) = move_or_copy(candidate, live) {
		if moved_aside && side_old.exists() {
			let _ = fs::rename(&side_old, live);
		}
		return Err(Error::Native(format!(
			"install replacement Windows executable: {error}"
		)));
	}

	Ok(live.clone())
}

fn swap_linux_binary(
	candidate: &Path,
	live_binary: &Path,
	backup_dir: &Path,
) -> Result<PathBuf, Error> {
	let live_parent = live_binary
		.parent()
		.ok_or_else(|| Error::Native("Linux executable path has no parent directory".into()))?;
	fs::create_dir_all(live_parent)
		.map_err(|error| Error::Native(format!("create target parent dir: {error}")))?;

	// 1. Copy previous binary into versioned backup store.
	if live_binary.is_file() {
		let backup_target = backup_dir.join(
			live_binary
				.file_name()
				.unwrap_or_else(|| std::ffi::OsStr::new("app")),
		);
		fs::copy(live_binary, &backup_target)
			.map_err(|error| Error::Native(format!("backup Linux binary: {error}")))?;
	}

	// 2. Stage new executable on the SAME filesystem as `live_binary`, fsync,
	//    chmod +x, and perform POSIX atomic `rename()`.
	let sibling = live_parent.join(format!(
		".{}.leptoskit-new.{}",
		live_binary
			.file_name()
			.and_then(|s| s.to_str())
			.unwrap_or("app"),
		std::process::id()
	));
	fs::copy(candidate, &sibling)
		.map_err(|error| Error::Native(format!("stage sibling binary: {error}")))?;

	if let Ok(file) = fs::File::open(&sibling) {
		let _ = file.sync_all();
	}

	set_executable_if_unix(&sibling)?;

	if let Err(error) = fs::rename(&sibling, live_binary) {
		let _ = fs::remove_file(&sibling);
		return Err(Error::Native(format!(
			"atomic Linux binary swap failed: {error}"
		)));
	}

	Ok(live_binary.to_path_buf())
}

fn is_macos_app_bundle(path: &Path) -> bool {
	path.extension()
		.and_then(|ext| ext.to_str())
		.is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

fn relaunch_macos_bundle(
	installed_path: &Path,
	previous_version: &str,
	args: &[String],
) -> Result<(), Error> {
	let mut cmd = Command::new("open");
	cmd.arg("-n")
		.arg("--env")
		.arg(format!("{UPDATED_FROM_ENV}={previous_version}"))
		.arg(installed_path)
		.env(UPDATED_FROM_ENV, previous_version);

	if !args.is_empty() {
		cmd.arg("--args").args(args);
	}

	cmd.spawn()
		.map_err(|error| Error::Native(format!("relaunch macOS app: {error}")))?;
	Ok(())
}

fn spawn_relaunch(
	target: TargetPlatformId,
	installed_path: &Path,
	previous_version: &str,
	args: &[String],
) -> Result<(), Error> {
	let is_macos = matches!(
		target,
		TargetPlatformId::MacosAarch64
			| TargetPlatformId::MacosX86_64
			| TargetPlatformId::MacosUniversal
	);

	if is_macos && is_macos_app_bundle(installed_path) {
		return relaunch_macos_bundle(installed_path, previous_version, args);
	}

	Command::new(installed_path)
		.args(args)
		.env(UPDATED_FROM_ENV, previous_version)
		.spawn()
		.map_err(|error| Error::Native(format!("relaunch updated binary: {error}")))?;
	Ok(())
}

#[cfg_attr(
	not(unix),
	allow(
		clippy::unnecessary_wraps,
		reason = "only Unix has a mode to set, and setting it can fail"
	)
)]
fn set_executable_if_unix(path: &Path) -> Result<(), Error> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;

		if let Ok(meta) = fs::metadata(path) {
			let mut perms = meta.permissions();
			perms.set_mode(perms.mode() | 0o755);
			fs::set_permissions(path, perms)
				.map_err(|error| Error::Native(format!("chmod +x {}: {error}", path.display())))?;
		}
	}
	#[cfg(not(unix))]
	let _ = path;

	Ok(())
}

fn move_or_copy(src: &Path, dst: &Path) -> Result<(), Error> {
	if fs::rename(src, dst).is_ok() {
		return Ok(());
	}

	copy_recursive(src, dst)?;
	remove_any(src)
}

fn copy_recursive(src: &Path, dst: &Path) -> Result<(), Error> {
	let meta = fs::symlink_metadata(src)
		.map_err(|error| Error::Native(format!("stat {}: {error}", src.display())))?;

	if meta.file_type().is_symlink() {
		#[cfg(unix)]
		{
			let target = fs::read_link(src)
				.map_err(|error| Error::Native(format!("read_link {}: {error}", src.display())))?;
			std::os::unix::fs::symlink(target, dst)
				.map_err(|error| Error::Native(format!("symlink {}: {error}", dst.display())))?;
		}

		return Ok(());
	}

	if meta.is_dir() {
		fs::create_dir_all(dst)
			.map_err(|error| Error::Native(format!("mkdir {}: {error}", dst.display())))?;

		for entry in fs::read_dir(src)
			.map_err(|error| Error::Native(format!("read_dir {}: {error}", src.display())))?
		{
			let entry = entry.map_err(|error| Error::Native(format!("read_dir entry: {error}")))?;
			copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
		}

		return Ok(());
	}

	if let Some(parent) = dst.parent() {
		fs::create_dir_all(parent)
			.map_err(|error| Error::Native(format!("mkdir parent: {error}")))?;
	}

	fs::copy(src, dst).map_err(|error| {
		Error::Native(format!(
			"copy {} -> {}: {error}",
			src.display(),
			dst.display()
		))
	})?;
	#[cfg(unix)]
	{
		let _ = fs::set_permissions(dst, meta.permissions());
	}
	Ok(())
}

fn remove_any(path: &Path) -> Result<(), Error> {
	let Ok(meta) = fs::symlink_metadata(path) else {
		return Ok(());
	};
	let res = if meta.is_dir() && !meta.file_type().is_symlink() {
		fs::remove_dir_all(path)
	} else {
		fs::remove_file(path)
	};

	res.map_err(|error| Error::Native(format!("remove {}: {error}", path.display())))
}

fn normalize_lexical(path: &Path) -> PathBuf {
	let mut out = PathBuf::new();

	for comp in path.components() {
		match comp {
			Component::CurDir => {}
			Component::ParentDir => {
				out.pop();
			}
			other => out.push(other),
		}
	}

	out
}
