//! Assets shared by the desktop runner and its packaged executable.

use std::path::PathBuf;

use leptoskit::native::NativeBackend;
use leptoskit::wasm::WasmHost;

pub type AppResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Reads the packaged guest, falling back to the workspace development build.
pub fn guest(platform: &str) -> AppResult<Vec<u8>> {
	let packaged = packaged("app.wasm")?;

	match std::fs::read(&packaged) {
		Ok(wasm) => return Ok(wasm),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(error) => {
			return Err(format!("could not read {}: {error}", packaged.display()).into());
		}
	}

	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("..")
		.join(".leptoskit")
		.join(platform)
		.join("assets/app.wasm");

	std::fs::read(&path)
		.map_err(|error| format!("could not read {}: {error}", path.display()).into())
}

/// Starts `wasm` on `backend`. A release build packages the guest compiled
/// to machine code beside it, which runs faster than the interpreter; a
/// build without it, or one this machine cannot run, runs `wasm`.
pub fn host<B: NativeBackend>(backend: B, wasm: &[u8]) -> AppResult<WasmHost<B>> {
	let compiled = if packaged("app.wasm")?.is_file() {
		std::fs::read(packaged("app.cwasm")?).ok()
	} else {
		None
	};

	// SAFETY: `leptoskit build` writes app.cwasm from the app.wasm beside
	// it, in the same step, and removes it from builds that have none.
	#[allow(unsafe_code, reason = "the machine code is the app's own build")]
	let host = unsafe { WasmHost::packaged(backend, wasm, compiled.as_deref()) }?;

	Ok(host)
}

/// Where the packaged executable keeps `name`.
fn packaged(name: &str) -> AppResult<PathBuf> {
	let executable = std::env::current_exe()?;

	Ok(executable
		.parent()
		.ok_or("the executable has no parent directory")?
		.join("assets")
		.join(name))
}

#[cfg(feature = "codepush")]
#[allow(dead_code)]
pub mod codepush {
	use std::path::PathBuf;
	use std::sync::Arc;
	use std::sync::Mutex;
	use std::sync::mpsc;

	use leptoskit::codepush::installed::InstalledBundles;
	use leptoskit::codepush::installed::LaunchBundle;
	use leptoskit::codepush::installed::UpdateConfiguration;

	use super::AppResult;
	use super::packaged;

	/// A verified CodePush release ready to swap into the running desktop window
	/// without restarting the application.
	pub struct InAppUpdate {
		pub wasm: Vec<u8>,
		pub receipt: String,
		pub version: String,
		pub build: u64,
	}

	/// Desktop CodePush session: launches the verified release at boot, cleans
	/// up superseded releases after confirmation, and polls in the background
	/// for seamless in-app guest refreshes.
	pub struct Session {
		bundles: Arc<Mutex<InstalledBundles>>,
		initial_receipt: String,
		in_app_activation: bool,
	}

	impl Session {
		/// Opens the desktop CodePush store if `assets/codepush.json` and
		/// `assets/app.lkb` are packaged alongside this runner.
		pub fn open(platform: &str, app_id: &str) -> AppResult<Option<(Self, Vec<u8>)>> {
			let Some((config_bytes, embedded_bytes)) = read_codepush_assets(platform)? else {
				return Ok(None);
			};

			let config = UpdateConfiguration::from_json(&config_bytes)?;
			if !config.enabled {
				return Ok(None);
			}
			let in_app_activation = config.effective_activation()
				== leptoskit::codepush::installed::ActivationMode::InApp;

			let store_dir = codepush_store_dir(app_id)?;
			std::fs::create_dir_all(&store_dir)?;
			let mut bundles = InstalledBundles::open(&store_dir, &embedded_bytes, config)?;
			let launched: LaunchBundle = bundles.launch()?;
			let wasm = launched.wasm;
			let initial_receipt = launched.metadata.receipt;

			Ok(Some((
				Self {
					bundles: Arc::new(Mutex::new(bundles)),
					initial_receipt,
					in_app_activation,
				},
				wasm,
			)))
		}

		/// Confirms the initial launch after the first frame succeeds and
		/// automatically prunes superseded CodePush releases from disk.
		pub fn confirm_initial(&self) {
			self.confirm_and_cleanup(&self.initial_receipt, "confirm");
		}

		/// Rejects the initial launch receipt and returns the verified fallback
		/// guest so the app recovers automatically on startup failure.
		pub fn reject_initial_and_fallback(&self) -> AppResult<Vec<u8>> {
			let mut bundles = self
				.bundles
				.lock()
				.map_err(|_| "codepush session lock poisoned")?;
			let _ = bundles.reject(&self.initial_receipt);
			let fallback = bundles.launch()?;
			let _ = bundles.confirm(&fallback.metadata.receipt);

			Ok(fallback.wasm)
		}

		/// Confirms an in-app hot-refreshed guest and cleans up superseded
		/// versions on disk.
		pub fn confirm_update(&self, receipt: &str) {
			self.confirm_and_cleanup(receipt, "confirm update");
		}

		/// Rejects a failed in-app guest hot-swap so future launches stay on
		/// the working release.
		pub fn reject_update(&self, receipt: &str) {
			if let Ok(mut bundles) = self.bundles.lock() {
				let _ = bundles.reject(receipt);
			}
		}

		/// Runs a background CodePush sync and emits any verified in-app update
		/// to the UI loop for zero-restart swapping.
		pub fn spawn_background_sync(&self) -> mpsc::Receiver<InAppUpdate> {
			let (tx, rx) = mpsc::channel();
			let bundles = Arc::clone(&self.bundles);
			let in_app = self.in_app_activation;
			let _ = std::thread::Builder::new()
				.name("leptoskit-codepush".into())
				.spawn(move || run_background_sync(&bundles, in_app, &tx));

			rx
		}

		fn confirm_and_cleanup(&self, receipt: &str, action: &str) {
			let Ok(mut bundles) = self.bundles.lock() else {
				return;
			};

			if let Err(error) = bundles.confirm(receipt) {
				eprintln!("leptoskit codepush: {action} failed: {error}");
				return;
			}

			log_cleanup_result(bundles.cleanup());
		}
	}

	fn log_cleanup_result(
		result: Result<
			leptoskit::codepush::installed::CleanupReport,
			leptoskit::codepush::CodePushError,
		>,
	) {
		match result {
			Ok(report) if report.bytes_reclaimed > 0 => {
				eprintln!(
					"leptoskit codepush: cleaned up {} old release(s), freed {} bytes",
					report.removed_releases, report.bytes_reclaimed
				);
			}
			Err(error) => eprintln!("leptoskit codepush: cleanup failed: {error}"),
			Ok(_) => {}
		}
	}

	fn run_background_sync(
		bundles: &Arc<Mutex<InstalledBundles>>,
		in_app: bool,
		tx: &mpsc::Sender<InAppUpdate>,
	) {
		let Ok(mut guard) = bundles.lock() else {
			return;
		};

		let report = match guard.sync() {
			Ok(report) => report,
			Err(error) => {
				eprintln!("leptoskit codepush: background sync failed: {error}");
				return;
			}
		};

		eprintln!(
			"leptoskit codepush: {:?} ({} build {})",
			report.status, report.version, report.build
		);

		if !in_app || report.status != leptoskit::codepush::installed::UpdateStatus::Staged {
			return;
		}

		match guard.launch_staged_in_app() {
			Ok(Some(staged)) => {
				let _ = tx.send(InAppUpdate {
					wasm: staged.wasm,
					receipt: staged.metadata.receipt,
					version: staged.metadata.version.to_string(),
					build: staged.metadata.build,
				});
			}
			Ok(None) => {}
			Err(error) => {
				eprintln!("leptoskit codepush: staged activation failed: {error}");
			}
		}
	}

	fn read_codepush_assets(platform: &str) -> AppResult<Option<(Vec<u8>, Vec<u8>)>> {
		let packaged_config = packaged("codepush.json")?;
		let packaged_bundle = packaged("app.lkb")?;
		if packaged_config.is_file() && packaged_bundle.is_file() {
			return Ok(Some((
				std::fs::read(&packaged_config)?,
				std::fs::read(&packaged_bundle)?,
			)));
		}

		let dev_assets = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
			.join("..")
			.join(".leptoskit")
			.join(platform)
			.join("assets");
		let dev_config = dev_assets.join("codepush.json");
		let dev_bundle = dev_assets.join("app.lkb");
		if dev_config.is_file() && dev_bundle.is_file() {
			return Ok(Some((
				std::fs::read(&dev_config)?,
				std::fs::read(&dev_bundle)?,
			)));
		}

		Ok(None)
	}

	fn codepush_store_dir(app_id: &str) -> AppResult<PathBuf> {
		let safe_id: String = app_id
			.chars()
			.map(|ch| {
				if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
					ch
				} else {
					'_'
				}
			})
			.collect();
		let safe_id = if safe_id.is_empty() {
			"leptoskit".to_owned()
		} else {
			safe_id
		};

		#[cfg(target_os = "windows")]
		{
			let base = std::env::var_os("LOCALAPPDATA")
				.or_else(|| std::env::var_os("APPDATA"))
				.map(PathBuf::from)
				.unwrap_or_else(std::env::temp_dir);
			return Ok(base.join(&safe_id).join("codepush"));
		}

		#[cfg(not(target_os = "windows"))]
		{
			let base = std::env::var_os("XDG_DATA_HOME")
				.filter(|v| !v.is_empty())
				.map(PathBuf::from)
				.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
				.unwrap_or_else(std::env::temp_dir);
			Ok(base.join(&safe_id).join("codepush"))
		}
	}
}
