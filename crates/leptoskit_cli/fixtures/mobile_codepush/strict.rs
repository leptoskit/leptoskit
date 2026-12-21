//! Interactive fixture for the generated hosts. Only stdin can change the registry.

use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use axum::Router;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use axum::middleware;
use axum::middleware::Next;
use axum::response::IntoResponse;
use axum::response::Response;
use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::TrustedKeys;
use leptoskit_codepush::codepush_router;
use leptoskit_codepush::installed::InstalledBundles;
use leptoskit_codepush::installed::MAX_BUNDLE_BYTES;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_codepush::rollout::Requirement;
use leptoskit_codepush::rollout::Rollout;
use leptoskit_codepush::rollout::Status;
use leptoskit_codepush::rollout::Track;
use semver::Version;

use super::APP;
use super::Args;
use super::CHANNEL;
use super::Platform;
use super::path;
use super::run;
use super::write_config;
use super::write_counter;

#[cfg(test)]
#[path = "strict_tests.rs"]
mod tests;

const COMMANDS: &str = "pause | resume | withdraw | broken | rollback | mismatch | partial | invalid | offline | online | quit";
const BUILD: u64 = 1;

fn configure_track(app: &Path, config: &mut toml::Value) -> Result<()> {
	config
		.get_mut("codepush")
		.and_then(toml::Value::as_table_mut)
		.context("missing scaffold codepush table")?
		.insert(
			"native_track".into(),
			toml::toml! { distribution = "internal" }.into(),
		);
	fs::write(
		app.join("build.json"),
		serde_json::to_vec(&serde_json::json!({"build": BUILD}))?,
	)?;
	Ok(())
}

fn prepare_counter(
	app: &Path,
	config: &mut toml::Value,
	version: &str,
	step: u32,
	trap: bool,
	protected_work: bool,
) -> Result<()> {
	write_config(app, config, version)?;
	let path = app.join(format!("{APP}_app/Cargo.toml"));
	let mut manifest: toml::Value = toml::from_str(&fs::read_to_string(&path)?)?;
	manifest
		.get_mut("package")
		.and_then(toml::Value::as_table_mut)
		.context("missing guest package")?
		.insert("version".into(), version.into());
	fs::write(path, toml::to_string_pretty(&manifest)?)?;

	if protected_work && version == "1.0.0" {
		fs::write(
			app.join(format!("{APP}_app/src/lib.rs")),
			include_str!("protected_work.rs"),
		)?;

		return Ok(());
	}

	write_counter(app, &format!("Counter {version}"), step, trap)
}

pub(super) fn serve(
	args: &Args,
	cli: &Path,
	output: &Path,
	mut config: toml::Value,
	signer: ReleaseSigningKey,
	listener: tokio::net::TcpListener,
) -> Result<()> {
	let address = listener.local_addr()?;

	let (platform, target) = match args.platform {
		Platform::Ios => ("ios", "ios-simulator"),
		Platform::Android => {
			ensure!(
				matches!(args.android_target.as_str(), "android" | "android-x86_64"),
				"expected an Android emulator target"
			);
			("android", args.android_target.as_str())
		}
	};

	let app = output.join("app");
	configure_track(&app, &mut config)?;
	for (version, step, trap) in [
		("1.0.0", 1, false),
		("1.0.1", 10, false),
		("1.0.2", 10, true),
		("2.2.0", 100, false),
	] {
		prepare_counter(&app, &mut config, version, step, trap, args.protected_work)?;
		run(
			Command::new(cli).current_dir(&app).args([
				"native",
				"bundle",
				"--target",
				target,
				"--out",
				path(&output.join(version))?,
			]),
			&output.join(format!("02-bundle-{version}.log")),
		)?;
	}

	let package = config["native"]["package_id"]
		.as_str()
		.context("missing package")?
		.to_owned();
	let mut build = |version: &str| -> Result<UpdateConfiguration> {
		prepare_counter(&app, &mut config, version, 1, false, args.protected_work)?;
		// --build-number requires --release, which forbids loopback HTTP.
		// Debug builds stamp 1 on both platforms. Check the emitted pin below.
		run(
			Command::new(cli)
				.current_dir(&app)
				.args(["native", "build", target]),
			&output.join(format!("03-build-{version}.log")),
		)?;
		let folder = output.join(format!("native-{version}"));
		fs::create_dir(&folder)?;
		let mobile = app.join(".leptoskit").join(platform).join("mobile");
		let pin = fs::read(mobile.join("codepush.json"))?;
		let host: UpdateConfiguration = serde_json::from_slice(&pin)?;
		let track = host.track.as_ref().context("missing strict native track")?;
		ensure!(
			host.app == APP
				&& host.enabled
				&& host.allow_http
				&& host.server == format!("http://{address}")
				&& host.public_keys == [signer.public_key().to_hex()]
				&& track.package_id == package
				&& track.distribution == "internal"
				&& track.logical_channel == CHANNEL
				&& track.native_version == Version::parse(version)?
				&& track.native_build == BUILD
				&& host
					.runtime
					.host
					.as_ref()
					.is_some_and(|h| h.platform == platform),
			"unexpected generated identity for native {version}"
		);
		// Check the real embedded container against its generated pin before serving.
		let check = tempfile::tempdir()?;
		InstalledBundles::open(
			check.path(),
			&fs::read(mobile.join("app.lkb"))?,
			host.clone(),
		)?;
		fs::write(folder.join("codepush.json"), pin)?;

		let product = match args.platform {
			Platform::Ios => ".leptoskit/ios/build/Build/Products/Debug-iphonesimulator/App.app",
			Platform::Android => "android/app/build/outputs/apk/debug/app-debug.apk",
		};

		let artifact = folder.join(Path::new(product).file_name().context("product name")?);
		fs::rename(app.join(product), &artifact)?;
		println!(
			"native {version}+1 package={package} channel={} artifact={}",
			host.channel,
			artifact.display()
		);
		Ok(host)
	};

	let old = build("1.0.0")?;
	let new = build("2.0.0")?;
	let (mut registry, router) = Registry::start(output, signer, old, &new)?;
	let server = tokio::spawn(async move { axum::serve(listener, router).await });
	println!("Registry http://{address} ready. Install the retained builds manually.");

	if args.protected_work {
		println!("Protected work: begin and settle on 1.0.0 while paused. Then enter resume.");
	}

	if matches!(args.platform, Platform::Android) {
		println!(
			"adb -s {} reverse tcp:{} tcp:{}",
			args.device,
			address.port(),
			address.port()
		);
	}

	println!("Enter one command per line. Policy commands affect native 1 only.\n{COMMANDS}");

	for line in io::stdin().lines() {
		let line = line?;
		let command = line.trim();

		if command == "quit" {
			break;
		}

		if let Err(error) = registry.command(command) {
			eprintln!("Command failed: {error:#}\n{COMMANDS}");
		}
	}

	server.abort();
	Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fault {
	#[default]
	Online,
	Offline,
	Mismatch,
	Partial,
	Invalid,
}

struct Registry {
	root: PathBuf,
	store: ReleaseStore,
	signer: ReleaseSigningKey,
	old: UpdateConfiguration,
	revision: u64,
	fault: Arc<RwLock<Fault>>,
}

impl Registry {
	fn start(
		output: &Path,
		signer: ReleaseSigningKey,
		old: UpdateConfiguration,
		new: &UpdateConfiguration,
	) -> Result<(Self, Router)> {
		ensure!(old.channel != new.channel, "native identities must differ");
		let mut registry = Self {
			root: output.to_owned(),
			store: ReleaseStore::open(output.join("releases"))?,
			signer,
			old,
			revision: 0,
			fault: Arc::default(),
		};
		registry.ingest(new, "2.2.0", "2.2.0")?;
		registry.sign(new, Status::Running, 1)?;
		registry.ingest(&registry.old, "1.0.1", "1.0.1")?;
		registry.command("pause")?;
		let state = (
			registry.fault.clone(),
			registry.old.channel.clone(),
			new.channel.clone(),
		);
		// Apply faults before routing so a mismatched index uses the other channel's path parameters.
		let router = Router::new()
			.fallback_service(codepush_router(registry.store.clone()))
			.layer(middleware::from_fn_with_state(state, respond));
		Ok((registry, router))
	}

	fn ingest(&self, host: &UpdateConfiguration, version: &str, source: &str) -> Result<()> {
		let guest = self.root.join(source);
		let track = host.track.as_ref().context("missing track")?;
		track.verify_pin(host)?;
		let version = Version::parse(version)?;
		track.verify_version(&version)?;
		host.verify_guest(&serde_json::from_slice(&fs::read(
			guest.join("runtime.json"),
		)?)?)?;
		self.store.ingest_directory(
			&self.signer,
			APP,
			&host.channel,
			&version,
			BUILD,
			&guest,
			false,
		)?;
		Ok(())
	}

	fn sign(&self, host: &UpdateConfiguration, status: Status, revision: u64) -> Result<()> {
		let keys = TrustedKeys::from_hex(&host.public_keys)?;
		let track = Track {
			app: APP,
			channel: &host.channel,
			keys: &keys,
		};
		let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
		let policy = Rollout {
			revision,
			expires_unix: now + 86_400,
			basis_points: 10_000,
			status,
			requirement: Requirement::Optional,
		};
		let manifest = self.store.set_rollout(track, &self.signer, policy, now)?;
		println!(
			"signed v2 channel={} guest={}+{} revision={revision} status={status:?} hash={}",
			manifest.channel,
			manifest.version,
			manifest.build,
			manifest.bundle_hash()
		);
		Ok(())
	}

	fn command(&mut self, command: &str) -> Result<()> {
		let fault = match command {
			"online" => Fault::Online,
			"offline" => Fault::Offline,
			"mismatch" => Fault::Mismatch,
			"partial" => Fault::Partial,
			"invalid" => Fault::Invalid,
			_ => {
				let status = match command {
					"pause" => Status::Paused,
					"withdraw" => Status::Withdrawn,
					"resume" => Status::Running,
					"broken" => {
						self.ingest(&self.old, "1.0.2", "1.0.2")?;
						Status::Running
					}
					"rollback" => {
						self.ingest(&self.old, "1.0.3", "1.0.0")?;
						Status::Running
					}
					_ => anyhow::bail!("unknown registry command"),
				};

				self.sign(&self.old, status, self.revision + 1)?;
				self.revision += 1;
				return Ok(());
			}
		};
		*self.fault.write().expect("fixture fault lock") = fault;
		println!("transport={fault:?}");
		Ok(())
	}
}

// Keep signed files immutable. Only the response on the wire is changed.
async fn respond(
	State((fault, old, new)): State<(Arc<RwLock<Fault>>, String, String)>,
	mut request: Request,
	next: Next,
) -> Response {
	let fault = *fault.read().expect("fixture fault lock");
	let path = request.uri().path().to_owned();

	let response = match fault {
		Fault::Offline => StatusCode::SERVICE_UNAVAILABLE.into_response(),

		Fault::Mismatch if path == format!("/{APP}/{old}/index.json") => {
			*request.uri_mut() = format!("/{APP}/{new}/index.json")
				.parse()
				.expect("generated URI");
			next.run(request).await
		}

		Fault::Partial | Fault::Invalid if path.contains("/deltas/") => {
			StatusCode::NOT_FOUND.into_response()
		}

		Fault::Partial | Fault::Invalid if path.ends_with("/release.lkb") => {
			let response = next.run(request).await;
			if !response.status().is_success() {
				return response;
			}

			let Ok(body) = to_bytes(response.into_body(), MAX_BUNDLE_BYTES as usize).await else {
				return StatusCode::INTERNAL_SERVER_ERROR.into_response();
			};
			let mut bytes = body.to_vec();
			if fault == Fault::Partial {
				bytes.truncate(bytes.len() / 2);
			} else if let Some(last) = bytes.last_mut() {
				*last ^= 1;
			}

			println!(
				"fault={fault:?} sent={} original={}",
				bytes.len(),
				body.len()
			);
			bytes.into_response()
		}

		_ => next.run(request).await,
	};

	println!("registry {path} -> {} ({fault:?})", response.status());
	response
}
