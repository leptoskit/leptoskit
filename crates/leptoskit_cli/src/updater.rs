//! `leptoskit updater` (`lk updater`): key generation, signed native desktop
//! releases with automatic `LKD2` binary deltas, LeptosKit Cloud publishing,
//! self-hosted update server (`updater_router`), live feed inspection, rollout
//! controls, and old-version cleanup.

use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use leptoskit_cloud::archive::Digest;
use leptoskit_cloud::updates;
use leptoskit_config::LeptoskitConfig;
use leptoskit_plugin_updater::ArtifactFormat;
use leptoskit_plugin_updater::HttpFeedClient;
use leptoskit_plugin_updater::NativeReleaseStore;
use leptoskit_plugin_updater::PublishArtifactInput;
use leptoskit_plugin_updater::PublishReleaseOptions;
use leptoskit_plugin_updater::RetentionPolicy;
use leptoskit_plugin_updater::SigningPolicy;
use leptoskit_plugin_updater::TargetPlatformId;
use leptoskit_plugin_updater::UpdateChannel;
use leptoskit_plugin_updater::UpdateSource;
use leptoskit_plugin_updater::UpdaterSigningKey;
use leptoskit_plugin_updater::signing::Ed25519Verifier;
use leptoskit_plugin_updater::signing::SignedReleaseManifest;
use leptoskit_plugin_updater::updater_router;

use crate::cli::UpdaterCommand;
use crate::cloud;

/// Default port for `lk updater serve`, distinct from `serve.port` (3000) and
/// `codepush serve` (4100).
pub const DEFAULT_UPDATER_PORT: u16 = 4200;

/// Environment variable consulted when `--signing-key` is omitted.
pub const UPDATER_SIGNING_KEY_ENV: &str = "LEPTOSKIT_UPDATER_SIGNING_KEY";

/// Executes an `lk updater` subcommand.
pub fn run(command: UpdaterCommand) -> Result<()> {
	match command {
		UpdaterCommand::Keygen { out } => keygen(&out),
		UpdaterCommand::Release {
			version,
			channel,
			target,
			artifact,
			store,
			public_url,
			cloud: use_cloud,
			org,
			project,
			environment,
			url,
			notes,
			mandatory,
			minimum_version,
			rollout,
			signing_key,
			os_signed,
			allow_unsigned,
		} => release(ReleaseArgs {
			version,
			channel,
			target,
			artifact,
			store,
			public_url,
			use_cloud,
			org,
			project,
			environment,
			url,
			notes,
			mandatory,
			minimum_version,
			rollout,
			signing_key,
			os_signed,
			allow_unsigned,
		}),
		UpdaterCommand::Publish {
			store,
			channel,
			version,
			org,
			project,
			environment,
			url,
		} => publish(
			&store,
			&channel,
			version.as_deref(),
			url.as_deref(),
			org.as_deref(),
			project.as_deref(),
			environment.as_deref(),
		),
		UpdaterCommand::Serve {
			store,
			address,
			port,
		} => serve(&store, &address, port),
		UpdaterCommand::Check {
			server,
			channel,
			target,
			version,
			public_key,
			allow_http,
		} => check(
			server.as_deref(),
			&channel,
			target.as_deref(),
			version.as_deref(),
			public_key.as_deref(),
			allow_http,
		),
		UpdaterCommand::Prune {
			store,
			channel,
			keep_previous,
			cloud: use_cloud,
			org,
			project,
			environment,
			url,
		} => prune(
			&store,
			&channel,
			keep_previous,
			use_cloud,
			url.as_deref(),
			org.as_deref(),
			project.as_deref(),
			environment.as_deref(),
		),
		UpdaterCommand::Rollout {
			release_id,
			percent,
			active,
			org,
			project,
			environment,
			url,
		} => rollout_cloud(
			&release_id,
			percent,
			active,
			url.as_deref(),
			org.as_deref(),
			project.as_deref(),
			environment.as_deref(),
		),
		UpdaterCommand::Retention {
			codepush_keep,
			native_keep,
			org,
			project,
			environment,
			url,
		} => retention_cloud(
			codepush_keep,
			native_keep,
			url.as_deref(),
			org.as_deref(),
			project.as_deref(),
			environment.as_deref(),
		),
	}
}

fn keygen(out: &str) -> Result<()> {
	let key = UpdaterSigningKey::generate()
		.map_err(|error| anyhow::anyhow!("could not generate updater signing key: {error}"))?;
	let mut file = create_private_key(Path::new(out))
		.with_context(|| format!("could not create {out}; an existing key is never overwritten"))?;
	file.write_all(format!("{}\n", key.secret_hex()).as_bytes())
		.and_then(|()| file.sync_all())
		.with_context(|| format!("could not write {out}"))?;
	println!(
		"wrote a native auto-updater signing key to {out}; keep it secret and out of version \
		 control"
	);
	println!(
		"\ntrust it in leptoskit.toml:\n\n[updater]\nenabled = true\npublic_keys = [\"{}\"]",
		key.public_key_hex()
	);
	Ok(())
}

#[cfg(unix)]
fn create_private_key(path: &Path) -> Result<std::fs::File> {
	use std::os::unix::fs::OpenOptionsExt;

	Ok(std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.mode(0o600)
		.open(path)?)
}

#[cfg(not(unix))]
fn create_private_key(path: &Path) -> Result<std::fs::File> {
	Ok(std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(path)?)
}

fn load_signing_key(path: Option<&str>) -> Result<Option<UpdaterSigningKey>> {
	let encoded = match path {
		Some(path) => Some(
			std::fs::read_to_string(path)
				.with_context(|| format!("could not read updater signing key {path}"))?,
		),
		None => std::env::var(UPDATER_SIGNING_KEY_ENV).ok(),
	};

	match encoded {
		Some(hex) => Ok(Some(UpdaterSigningKey::from_hex(&hex).map_err(
			|error| anyhow::anyhow!("invalid updater signing key: {error}"),
		)?)),
		None => Ok(None),
	}
}

#[allow(clippy::struct_excessive_bools)]
struct ReleaseArgs {
	version: Option<String>,
	channel: String,
	target: Option<String>,
	artifact: String,
	store: String,
	public_url: Option<String>,
	use_cloud: bool,
	org: Option<String>,
	project: Option<String>,
	environment: Option<String>,
	url: Option<String>,
	notes: Option<String>,
	mandatory: bool,
	minimum_version: Option<String>,
	rollout: u8,
	signing_key: Option<String>,
	os_signed: bool,
	allow_unsigned: bool,
}

fn default_project_root() -> PathBuf {
	LeptoskitConfig::load().ok().map_or_else(
		|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
		|(_, root)| root,
	)
}

fn release(args: ReleaseArgs) -> Result<()> {
	let project_config = LeptoskitConfig::load().ok();
	let root = project_config.as_ref().map_or_else(
		|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
		|(_, root)| root.clone(),
	);
	let version = args
		.version
		.or_else(|| {
			project_config
				.as_ref()
				.map(|(c, _)| c.app.version.to_string())
		})
		.context("pass --version <SEMVER> or run inside a leptoskit project")?;
	let channel = UpdateChannel::parse(&args.channel)
		.map_err(|error| anyhow::anyhow!("invalid channel `{}`: {error}", args.channel))?;

	let target = match &args.target {
		Some(name) => TargetPlatformId::parse(name)
			.map_err(|error| anyhow::anyhow!("unknown target `{name}`: {error}"))?,
		None => TargetPlatformId::current()
			.context("cannot infer desktop target on this host; pass --target")?,
	};

	let artifact_path = PathBuf::from(&args.artifact);
	anyhow::ensure!(
		artifact_path.is_file(),
		"artifact `{}` does not exist",
		artifact_path.display()
	);

	let public_base_url = if let Some(explicit) = args.public_url {
		explicit
	} else if args.use_cloud {
		let target_cloud = cloud::resolve_update_target(
			args.url.as_deref(),
			args.org.as_deref(),
			args.project.as_deref(),
			args.environment.as_deref(),
		)?;
		updates::native_updates_base_url(
			&target_cloud.origin,
			&target_cloud.organization,
			&target_cloud.project,
			&target_cloud.environment,
		)
	} else if let Some((config, _)) = &project_config
		&& !config.updater.server.trim().is_empty()
	{
		config.updater.server.clone()
	} else {
		format!("http://127.0.0.1:{DEFAULT_UPDATER_PORT}")
	};

	let key = load_signing_key(args.signing_key.as_deref())?;
	let mut signing_policy = SigningPolicy::default();

	if args.allow_unsigned {
		signing_policy = SigningPolicy {
			macos: leptoskit_plugin_updater::PlatformSigningPolicy::Optional,
			windows: leptoskit_plugin_updater::PlatformSigningPolicy::Optional,
			linux: leptoskit_plugin_updater::PlatformSigningPolicy::Optional,
		};
	}

	if signing_policy.requires_signature(target) && key.is_none() {
		anyhow::bail!(
			"target `{}` requires a signed release (macOS and Windows updates must be signed by \
			 default); pass --signing-key <PATH> or set {UPDATER_SIGNING_KEY_ENV}, or generate a \
			 key with `leptoskit updater keygen --out updater.key`",
			target.as_str()
		);
	}

	let store_dir = if Path::new(&args.store).is_absolute() {
		PathBuf::from(&args.store)
	} else {
		root.join(&args.store)
	};

	let store = NativeReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("open updater release store: {error}"))?;

	let filename = artifact_path
		.file_name()
		.and_then(|name| name.to_str())
		.context("artifact filename must be valid UTF-8")?;
	let format = ArtifactFormat::infer_from_name(filename);
	let input = PublishArtifactInput {
		target,
		file_path: artifact_path,
		format: Some(format),
		os_signed: args.os_signed,
	};
	let allow_http = public_base_url.starts_with("http://");
	let options = PublishReleaseOptions {
		version,
		channel: channel.clone(),
		notes: args.notes,
		mandatory: args.mandatory,
		minimum_version: args.minimum_version,
		rollout_percent: Some(args.rollout),
		public_base_url: public_base_url.clone(),
		allow_http,
		generate_deltas: true,
		signing_policy,
	};

	let published = store
		.publish(&options, &[input], key.as_ref())
		.map_err(|error| anyhow::anyhow!("publish release into local store: {error}"))?;
	let art = published
		.manifest
		.artifacts
		.get(&target)
		.context("published artifact missing")?;
	let delta_summary = if art.deltas.is_empty() {
		"full artifact".to_owned()
	} else {
		let delta_kb = art.deltas[0].size_bytes as f64 / 1024.0;
		format!("{} LKD2 delta ({delta_kb:.1} KiB)", art.deltas.len())
	};

	println!(
		"released native update {} on {} for {} ({:.1} KiB, {delta_summary}, signed: {})",
		published.manifest.version,
		channel.as_str(),
		target.as_str(),
		art.size_bytes as f64 / 1024.0,
		published.signature.is_some()
	);
	println!("store: {}", store_dir.display());

	println!("feed base URL: {public_base_url}");
	Ok(())
}

fn publish(
	store: &str,
	channel: &str,
	version: Option<&str>,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	let target_cloud = cloud::resolve_update_target(url, org, project, environment)?;
	let root = default_project_root();
	let store_dir = if Path::new(store).is_absolute() {
		PathBuf::from(store)
	} else {
		root.join(store)
	};

	let channel_parsed = UpdateChannel::parse(channel)
		.map_err(|error| anyhow::anyhow!("invalid channel `{channel}`: {error}"))?;
	let channel_dir = store_dir.join(channel_parsed.as_str());

	let manifest_path = match version {
		Some(ver) => channel_dir.join("releases").join(ver).join("manifest.json"),
		None => channel_dir.join("manifest.json"),
	};

	let manifest_json = std::fs::read_to_string(&manifest_path)
		.with_context(|| format!("could not read {}", manifest_path.display()))?;
	let signed: SignedReleaseManifest =
		serde_json::from_str(&manifest_json).context("invalid release manifest.json")?;
	let release_ver = signed.manifest.version.clone();
	let release_dir = channel_dir.join("releases").join(&release_ver);

	let mut object_inputs = Vec::new();

	for (target, artifact) in &signed.manifest.artifacts {
		let target_str = target.as_str();
		let filename = artifact
			.filename
			.clone()
			.or_else(|| artifact.url.rsplit('/').next().map(str::to_owned))
			.context("artifact filename missing")?;
		let disk_path = release_dir
			.join("artifacts")
			.join(target_str)
			.join(&filename);
		let bytes = std::fs::read(&disk_path)
			.with_context(|| format!("read artifact {}", disk_path.display()))?;
		let upload_id = upload_update_object(
			&target_cloud,
			updates::UpdateUploadKind::NativeArtifact,
			&bytes,
		)?;
		object_inputs.push(updates::NativeReleaseObjectInput {
			kind: updates::NativeObjectKind::Artifact,
			target: target_str.to_owned(),
			filename,
			upload_id,
		});

		for delta in &artifact.deltas {
			let delta_filename = delta
				.url
				.rsplit('/')
				.next()
				.map(str::to_owned)
				.context("delta filename missing")?;
			let delta_path = release_dir
				.join("deltas")
				.join(target_str)
				.join(&delta_filename);
			let delta_bytes = std::fs::read(&delta_path)
				.with_context(|| format!("read binary delta {}", delta_path.display()))?;
			let delta_upload_id = upload_update_object(
				&target_cloud,
				updates::UpdateUploadKind::NativeDelta,
				&delta_bytes,
			)?;
			object_inputs.push(updates::NativeReleaseObjectInput {
				kind: updates::NativeObjectKind::Delta,
				target: target_str.to_owned(),
				filename: delta_filename,
				upload_id: delta_upload_id,
			});
		}
	}

	let summary = target_cloud
		.client
		.publish_native_release(updates::PublishNativeRelease {
			organization: target_cloud.organization,
			project: target_cloud.project,
			environment: target_cloud.environment,
			channel: channel_parsed.as_str().to_owned(),
			manifest_json,
			objects: object_inputs,
		})?;
	println!(
		"published native update {} on {} to LeptosKit Cloud (targets: {}, rollout: {}%, signed: \
		 {})",
		summary.version,
		summary.channel,
		summary.targets.join(", "),
		summary.rollout_percent,
		summary.signed
	);
	println!("feed URL:     {}", summary.feed_url);
	println!("manifest URL: {}", summary.manifest_url);
	Ok(())
}

fn upload_update_object(
	target: &cloud::CloudUpdateTarget,
	kind: updates::UpdateUploadKind,
	bytes: &[u8],
) -> Result<uuid::Uuid> {
	let digest = Digest::of(bytes);
	let began = target
		.client
		.begin_update_upload(updates::BeginUpdateUpload {
			organization: target.organization.clone(),
			project: target.project.clone(),
			environment: target.environment.clone(),
			kind,
			digest,
			size: bytes.len() as u64,
		})?;
	cloud::upload_update_ticket(&began.ticket, bytes, &target.client)?;
	Ok(began.upload_id)
}

fn serve(store: &str, address: &str, port: u16) -> Result<()> {
	let root = default_project_root();
	let store_dir = if Path::new(store).is_absolute() {
		PathBuf::from(store)
	} else {
		root.join(store)
	};

	let public_url = format!("http://{address}:{port}");
	let release_store = NativeReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("open updater release store: {error}"))?;
	let router = updater_router(release_store);

	let addr: SocketAddr = format!("{address}:{port}")
		.parse()
		.with_context(|| format!("invalid bind address `{address}:{port}`"))?;
	println!(
		"serving native desktop auto-updates from {} on {public_url}",
		store_dir.display()
	);
	let runtime = tokio::runtime::Runtime::new().context("start async runtime")?;
	runtime.block_on(async move {
		let listener = tokio::net::TcpListener::bind(addr).await?;
		axum::serve(listener, router).await?;
		Ok(())
	})
}

fn check(
	server: Option<&str>,
	channel: &str,
	target: Option<&str>,
	version: Option<&str>,
	public_key: Option<&str>,
	allow_http: bool,
) -> Result<()> {
	let project_config = LeptoskitConfig::load().ok();
	let server_url = server
		.map(str::to_owned)
		.or_else(|| {
			project_config.as_ref().and_then(|(c, _)| {
				if c.updater.server.trim().is_empty() {
					None
				} else {
					Some(c.updater.server.clone())
				}
			})
		})
		.context("pass --server <URL> or configure [updater].server in leptoskit.toml")?;
	let current_version = version
		.map(str::to_owned)
		.or_else(|| {
			project_config
				.as_ref()
				.map(|(c, _)| c.app.version.to_string())
		})
		.unwrap_or_else(|| "0.1.0".to_owned());

	let target_id = match target {
		Some(name) => TargetPlatformId::parse(name)
			.map_err(|error| anyhow::anyhow!("unknown target `{name}`: {error}"))?,
		None => {
			TargetPlatformId::current().context("cannot infer desktop target; pass --target")?
		}
	};

	let channel_parsed = UpdateChannel::parse(channel)
		.map_err(|error| anyhow::anyhow!("invalid channel `{channel}`: {error}"))?;

	let keys: Vec<String> = match public_key {
		Some(key) => vec![key.to_owned()],
		None => project_config
			.as_ref()
			.map(|(c, _)| c.updater.public_keys.clone())
			.unwrap_or_default(),
	};

	let verifier = Ed25519Verifier::from_hex_keys(&keys)
		.map_err(|error| anyhow::anyhow!("invalid public key: {error}"))?;
	let signing_policy = SigningPolicy::default();
	let client = HttpFeedClient::new(UpdateSource::Custom { url: server_url }, allow_http);
	let Some(signed) = client
		.fetch_signed_manifest(
			&channel_parsed,
			target_id,
			Some(&current_version),
			&verifier,
			signing_policy.for_target(target_id),
		)
		.map_err(|error| anyhow::anyhow!("fetch update manifest: {error}"))?
	else {
		println!(
			"{} is up to date on {} (installed {})",
			target_id.as_str(),
			channel_parsed.as_str(),
			current_version
		);

		return Ok(());
	};
	let manifest = signed.manifest;
	let Some(artifact) = manifest.artifacts.get(&target_id) else {
		println!(
			"channel {} latest is {}, but no artifact is published for {}",
			channel_parsed.as_str(),
			manifest.version,
			target_id.as_str()
		);

		return Ok(());
	};
	let current = semver::Version::parse(&current_version)?;
	let latest = semver::Version::parse(&manifest.version)?;

	if latest > current {
		println!(
			"update available for {}: {} -> {} ({:.1} KiB, mandatory: {}, deltas: {})",
			target_id.as_str(),
			current_version,
			manifest.version,
			artifact.size_bytes as f64 / 1024.0,
			manifest.mandatory,
			artifact.deltas.len()
		);
	} else {
		println!(
			"{} is up to date on {} (installed {}, latest {})",
			target_id.as_str(),
			channel_parsed.as_str(),
			current_version,
			manifest.version
		);
	}

	Ok(())
}

#[allow(clippy::too_many_arguments)]
fn prune(
	store: &str,
	channel: &str,
	keep_previous: u32,
	use_cloud: bool,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	if use_cloud {
		let target_cloud = cloud::resolve_update_target(url, org, project, environment)?;
		let report = target_cloud
			.client
			.prune_native_releases(updates::PruneNativeReleases {
				organization: target_cloud.organization,
				project: target_cloud.project,
				environment: target_cloud.environment,
				channel: channel.to_owned(),
				keep_previous: Some(keep_previous),
			})?;
		println!(
			"pruned {} Cloud native releases on {} ({} objects removed, {:.1} KiB reclaimed)",
			report.removed_releases,
			channel,
			report.removed_objects,
			report.bytes_reclaimed as f64 / 1024.0
		);

		return Ok(());
	}

	let root = default_project_root();
	let store_dir = if Path::new(store).is_absolute() {
		PathBuf::from(store)
	} else {
		root.join(store)
	};

	let channel_parsed = UpdateChannel::parse(channel)
		.map_err(|error| anyhow::anyhow!("invalid channel `{channel}`: {error}"))?;
	let release_store = NativeReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("open updater release store: {error}"))?;
	let retention = RetentionPolicy {
		retain_previous_versions: usize::try_from(keep_previous).unwrap_or(1),
		..RetentionPolicy::default()
	};
	let report = release_store
		.prune(&channel_parsed, &retention)
		.map_err(|error| anyhow::anyhow!("prune updater release store: {error}"))?;
	println!(
		"pruned {} local native releases on {} ({:.1} KiB reclaimed)",
		report.removed_backups,
		channel_parsed.as_str(),
		report.freed_bytes as f64 / 1024.0
	);
	Ok(())
}

fn rollout_cloud(
	release_id: &str,
	percent: u8,
	active: Option<bool>,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	let id = uuid::Uuid::parse_str(release_id)
		.with_context(|| format!("invalid release UUID `{release_id}`"))?;
	let target_cloud = cloud::resolve_update_target(url, org, project, environment)?;
	let updated =
		target_cloud
			.client
			.set_native_release_rollout(updates::SetNativeReleaseRollout {
				organization: target_cloud.organization,
				project: target_cloud.project,
				environment: target_cloud.environment,
				release_id: id,
				rollout_percent: percent,
				active,
			})?;
	println!(
		"updated rollout for {} on {} to {}% (active: {})",
		updated.version, updated.channel, updated.rollout_percent, updated.active
	);
	Ok(())
}

fn retention_cloud(
	codepush_keep: Option<u32>,
	native_keep: Option<u32>,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	let target_cloud = cloud::resolve_update_target(url, org, project, environment)?;
	let summary = if codepush_keep.is_none() && native_keep.is_none() {
		target_cloud
			.client
			.update_retention(updates::UpdateRetention {
				organization: target_cloud.organization,
				project: target_cloud.project,
				environment: target_cloud.environment,
			})?
	} else {
		let current = target_cloud
			.client
			.update_retention(updates::UpdateRetention {
				organization: target_cloud.organization.clone(),
				project: target_cloud.project.clone(),
				environment: target_cloud.environment.clone(),
			})?;
		target_cloud
			.client
			.set_update_retention(updates::SetUpdateRetention {
				organization: target_cloud.organization,
				project: target_cloud.project,
				environment: target_cloud.environment,
				codepush_keep_previous: codepush_keep.unwrap_or(current.codepush_keep_previous),
				native_keep_previous: native_keep.unwrap_or(current.native_keep_previous),
			})?
	};

	println!(
		"Cloud update retention for {}: CodePush keeps {} previous releases, native auto-updater \
		 keeps {} previous releases",
		summary.environment, summary.codepush_keep_previous, summary.native_keep_previous
	);
	Ok(())
}

#[cfg(test)]
mod tests {
	use clap::Parser;

	use super::*;

	fn deterministic_bytes(len: usize, seed: u64) -> Vec<u8> {
		let mut state = seed;
		let mut out = vec![0u8; len];

		for chunk in out.chunks_mut(8) {
			state = state
				.wrapping_mul(6_364_136_223_846_793_005)
				.wrapping_add(1);
			let bytes = state.to_le_bytes();
			chunk.copy_from_slice(&bytes[..chunk.len()]);
		}

		out
	}

	#[test]
	fn keygen_release_signing_policy_delta_and_prune() {
		let temp = tempfile::tempdir().unwrap();
		let key_path = temp.path().join("updater.key");
		let store_path = temp.path().join("updater-releases");

		keygen(key_path.to_str().unwrap()).unwrap();
		assert!(key_path.is_file());
		// Refuses to overwrite existing key.
		assert!(keygen(key_path.to_str().unwrap()).is_err());

		let mut payload_v1 = deterministic_bytes(64 * 1024, 0x1111);
		let v1_path = temp.path().join("app-1.0.0.tar.gz");
		std::fs::write(&v1_path, &payload_v1).unwrap();

		// macOS requires a signature by default.
		let unsigned_macos = release(ReleaseArgs {
			version: Some("1.0.0".into()),
			channel: "stable".into(),
			target: Some("macos-aarch64".into()),
			artifact: v1_path.to_str().unwrap().into(),
			store: store_path.to_str().unwrap().into(),
			public_url: Some("https://updates.example.com".into()),
			use_cloud: false,
			org: None,
			project: None,
			environment: None,
			url: None,
			notes: None,
			mandatory: false,
			minimum_version: None,
			rollout: 100,
			signing_key: None,
			os_signed: false,
			allow_unsigned: false,
		});
		assert!(unsigned_macos.is_err());

		// Linux allows unsigned releases by default.
		let linux_bin = temp.path().join("app-linux.AppImage");
		std::fs::write(&linux_bin, &payload_v1).unwrap();
		release(ReleaseArgs {
			version: Some("1.0.0".into()),
			channel: "beta".into(),
			target: Some("linux-x86_64".into()),
			artifact: linux_bin.to_str().unwrap().into(),
			store: store_path.to_str().unwrap().into(),
			public_url: Some("https://updates.example.com".into()),
			use_cloud: false,
			org: None,
			project: None,
			environment: None,
			url: None,
			notes: Some("Linux unsigned beta".into()),
			mandatory: false,
			minimum_version: None,
			rollout: 100,
			signing_key: None,
			os_signed: false,
			allow_unsigned: false,
		})
		.unwrap();

		// Signed macOS 1.0.0 -> 1.1.0 -> 1.2.0 builds LKD2 deltas and prunes 1.0.0.
		for (ver, patch_byte) in [("1.0.0", 0u8), ("1.1.0", 1u8), ("1.2.0", 2u8)] {
			payload_v1[1024] = patch_byte;
			let art = temp.path().join(format!("app-{ver}.tar.gz"));
			std::fs::write(&art, &payload_v1).unwrap();
			release(ReleaseArgs {
				version: Some(ver.into()),
				channel: "stable".into(),
				target: Some("macos-aarch64".into()),
				artifact: art.to_str().unwrap().into(),
				store: store_path.to_str().unwrap().into(),
				public_url: Some("https://updates.example.com".into()),
				use_cloud: false,
				org: None,
				project: None,
				environment: None,
				url: None,
				notes: Some(format!("Release {ver}")),
				mandatory: ver == "1.2.0",
				minimum_version: None,
				rollout: 100,
				signing_key: Some(key_path.to_str().unwrap().into()),
				os_signed: true,
				allow_unsigned: false,
			})
			.unwrap();
		}

		let store = NativeReleaseStore::open(&store_path).unwrap();
		let latest = store
			.latest_manifest(&UpdateChannel::Stable)
			.unwrap()
			.unwrap();
		assert_eq!(latest.manifest.version, "1.2.0");
		assert!(latest.signature.is_some());
		let art = latest
			.manifest
			.artifacts
			.get(&TargetPlatformId::MacosAarch64)
			.unwrap();
		assert_eq!(art.deltas.len(), 1);
		assert!(art.deltas[0].size_bytes < 4096);

		// Keep only 1 previous version (1.2.0 active + 1.1.0 kept -> 1.0.0 removed).
		prune(
			store_path.to_str().unwrap(),
			"stable",
			1,
			false,
			None,
			None,
			None,
			None,
		)
		.unwrap();
		let remaining = store.list_releases(&UpdateChannel::Stable).unwrap();
		let versions: Vec<_> = remaining
			.iter()
			.map(|r| r.manifest.version.as_str())
			.collect();
		assert_eq!(versions, ["1.2.0", "1.1.0"]);
	}

	#[test]
	fn parses_updater_and_codepush_cloud_flags() {
		assert!(
			crate::cli::Cli::try_parse_from([
				"leptoskit",
				"updater",
				"release",
				"--version",
				"2.0.0",
				"--target",
				"macos-aarch64",
				"--artifact",
				"app.tar.gz",
				"--mandatory",
				"--cloud",
				"--org",
				"acme",
				"--project",
				"studio",
			])
			.is_ok()
		);

		assert!(
			crate::cli::Cli::try_parse_from([
				"leptoskit",
				"codepush",
				"publish",
				"--cloud",
				"--platform",
				"macos",
				"--org",
				"acme",
				"--project",
				"studio",
			])
			.is_ok()
		);

		assert!(
			crate::cli::Cli::try_parse_from([
				"leptoskit",
				"codepush",
				"prune",
				"--keep-previous",
				"2",
				"--platform",
				"linux",
			])
			.is_ok()
		);

		assert!(
			crate::cli::Cli::try_parse_from([
				"leptoskit",
				"updater",
				"retention",
				"--codepush-keep",
				"3",
				"--native-keep",
				"2",
			])
			.is_ok()
		);
	}
}
