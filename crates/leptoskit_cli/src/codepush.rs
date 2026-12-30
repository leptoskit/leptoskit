//! `leptoskit codepush`: releases, publishes, pulls, and serves
//! over-the-air updates, and approves and attaches source approvals.

use std::io::Write;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use camino::Utf8PathBuf;
use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::installed::RuntimeContract;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use semver::Version;

use crate::cli::CodepushCommand;
use crate::native::config as native_config;
use crate::s3::S3Bucket;
use crate::s3::S3Location;

mod approvals;
mod rollout;
pub use rollout::RolloutArgs;
#[cfg(windows)]
mod private_key_windows;

#[cfg(windows)]
use private_key_windows::create as create_private_key;

/// The port `leptoskit codepush serve` uses without `--port`, distinct from
/// the app's `serve.port` so both can run side by side.
pub const DEFAULT_CODEPUSH_PORT: u16 = 4100;

/// The environment variable `leptoskit codepush release` reads the hex
/// signing key from when `--signing-key` is not given, for CI secrets.
pub const SIGNING_KEY_ENV: &str = "LEPTOSKIT_CODEPUSH_SIGNING_KEY";

/// The environment variable `leptoskit codepush approve` reads the hex
/// approver key from when `--approver-key` is not given.
pub const APPROVER_KEY_ENV: &str = "LEPTOSKIT_CODEPUSH_APPROVER_KEY";

/// Resolves `--channel`: an explicit flag wins; otherwise with a flavor
/// active, the flavor's `codepush.channel`; otherwise `"production"`.
pub(super) fn effective_channel<'a>(
	channel: Option<&'a str>,
	config: &'a LeptoskitConfig,
) -> &'a str {
	if let Some(explicit) = channel {
		return explicit;
	}

	if config.selected_flavor.is_some() {
		return &config.codepush.channel;
	}
	"production"
}

fn resolve_channel(channel: Option<&str>) -> Result<String> {
	if let Some(explicit) = channel {
		return Ok(explicit.to_owned());
	}

	let (config, _) = LeptoskitConfig::load()?;
	Ok(effective_channel(None, &config).to_owned())
}

/// Runs a code push subcommand.
pub fn run(command: CodepushCommand) -> Result<()> {
	match command {
		CodepushCommand::Release {
			from,
			store,
			channel,
			platform,
			mandatory,
			signing_key,
			binary_deltas,
		} => {
			let channel = resolve_channel(channel.as_deref())?;
			release(
				&from,
				&store,
				&channel,
				platform,
				mandatory,
				signing_key.as_deref(),
				binary_deltas,
			)
		}
		CodepushCommand::Rollout(args) => args.run(),
		CodepushCommand::Keygen { out, approver } => keygen(&out, approver),
		CodepushCommand::Approve {
			release,
			store,
			channel,
			platform,
			version,
			build,
			rebuilt,
			repository,
			commit,
			approver_key,
			out,
		} => {
			let target = match (release, version, build) {
				(Some(path), ..) => approvals::Target::Container(path),
				(None, Some(version), Some(build)) => approvals::Target::Store {
					store,
					channel: resolve_channel(channel.as_deref())?,
					platform,
					version,
					build,
				},
				_ => anyhow::bail!("pass --release <PATH>, or --version and --build"),
			};

			approvals::approve(
				&target,
				Path::new(&rebuilt),
				&repository,
				&commit,
				approver_key.as_deref(),
				Path::new(&out),
			)
		}
		CodepushCommand::Attach { store, approvals } => approvals::attach(&store, &approvals),
		CodepushCommand::Publish {
			store,
			channel,
			platform,
			cloud: use_cloud,
			org,
			project,
			environment,
			url,
			endpoint,
			bucket,
			region,
			prefix,
			path_style,
		} => {
			let channel = resolve_channel(channel.as_deref())?;
			if use_cloud {
				publish_cloud(
					&store,
					&channel,
					platform,
					url.as_deref(),
					org.as_deref(),
					project.as_deref(),
					environment.as_deref(),
				)
			} else {
				let location = S3Location {
					endpoint: endpoint
						.context("pass --endpoint <URL> and --bucket <NAME>, or pass --cloud")?,
					bucket: bucket
						.context("pass --endpoint <URL> and --bucket <NAME>, or pass --cloud")?,
					region,
					prefix,
					path_style,
				};
				publish(&store, &channel, platform, &location)
			}
		}
		CodepushCommand::Pull {
			store,
			channel,
			platform,
			location,
		} => {
			let channel = resolve_channel(channel.as_deref())?;
			pull(&store, &channel, platform, &location)
		}
		CodepushCommand::Serve { store, dir, port } => serve(&store, &dir, port),
		CodepushCommand::Check {
			store,
			channel,
			platform,
			version,
			build,
		} => {
			let channel = resolve_channel(channel.as_deref())?;
			check(&store, &channel, platform, &version, build)
		}
		CodepushCommand::Prune {
			store,
			channel,
			platform,
			keep_previous,
			cloud: use_cloud,
			org,
			project,
			environment,
			url,
		} => {
			let channel = resolve_channel(channel.as_deref())?;
			prune(
				&store,
				&channel,
				platform,
				keep_previous,
				use_cloud,
				url.as_deref(),
				org.as_deref(),
				project.as_deref(),
				environment.as_deref(),
			)
		}
	}
}

fn release(
	from: &str,
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	mandatory: bool,
	signing_key: Option<&str>,
	binary_deltas: bool,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let (channel, baseline) = release_target(&root, &config, channel, platform)?;
	let source = root.join(config.flavor_output_directory(from));
	anyhow::ensure!(
		source.is_dir(),
		"{} does not exist; build first",
		source.display()
	);

	if let Some(host) = &baseline {
		let track = host.track.as_ref().context("missing native track")?;
		track.verify_version(&config.app.version)?;
		let guest: RuntimeContract = serde_json::from_slice(
			&std::fs::read(source.join("runtime.json"))
				.context("native tracks require runtime.json")?,
		)?;
		host.verify_guest(&guest)?;
	} else {
		validate_release_platform(&root, &source, &config, platform)?;
	}

	let signer = load_signing_key(signing_key)?;
	let public_key = signer.public_key().to_hex();

	if let Some(host) = &baseline {
		anyhow::ensure!(
			host.public_keys
				.iter()
				.any(|key| key.eq_ignore_ascii_case(&public_key)),
			"the shipped native baseline does not trust this publisher"
		);
	}

	let trusted = &config.codepush.public_keys;
	anyhow::ensure!(
		trusted.is_empty()
			|| trusted
				.iter()
				.any(|key| key.eq_ignore_ascii_case(&public_key)),
		"the signing key's public key {public_key} is not in codepush.public_keys, so no app \
		 would install this release"
	);
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;
	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(store_dir.as_std_path())
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?
		.with_binary_deltas(binary_deltas);

	let (version, build) = next_version(
		&release_store,
		&config.app.name,
		&channel,
		&config.app.version,
	)?;
	let ingested = release_store
		.ingest_directory(
			&signer,
			&config.app.name,
			&channel,
			&version,
			build,
			&source,
			mandatory,
		)
		.map_err(|error| anyhow::anyhow!("could not ingest the release: {error}"))?;
	let delta_note = ingested.delta_from_previous.as_ref().map_or_else(
		|| "full bundle".to_owned(),
		|delta| format!("{} ops", delta.ops.len()),
	);
	println!(
		"released {} {}+{} on {channel} ({delta_note}, {:.1} KiB), signed by {public_key}",
		config.app.name,
		ingested.record.manifest.version,
		ingested.record.manifest.build,
		ingested.record.container.len() as f64 / 1024.0
	);
	Ok(())
}

/// Copies a channel's newest release from an S3-compatible bucket into the
/// store, after checking it is signed by a key in `codepush.public_keys`.
fn pull(
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	location: &S3Location,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let (channel, baseline) = release_target(&root, &config, channel, platform)?;
	anyhow::ensure!(
		!config.codepush.public_keys.is_empty(),
		"pulling verifies the bucket's release against codepush.public_keys; add your publisher \
		 public key there"
	);
	let trusted = leptoskit_codepush::TrustedKeys::from_hex(&config.codepush.public_keys)
		.map_err(|error| anyhow::anyhow!("codepush.public_keys: {error}"))?;
	let release_store = leptoskit_codepush::ReleaseStore::open(root.join(store))
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	let mut bucket = S3Bucket::from_env(location)?;
	let app = &config.app.name;

	let report = match baseline {
		Some(host) => host.pull_channel(&release_store, &mut bucket, &trusted),
		None => {
			leptoskit_codepush::pull_channel(&release_store, app, &channel, &mut bucket, &trusted)
		}
	}
	.map_err(|error| anyhow::anyhow!("could not pull {app}/{channel}: {error}"))?;

	match report {
		leptoskit_codepush::PullReport::Empty => {
			println!(
				"{} has no {app} releases on {channel} yet; the next release starts fresh",
				location.bucket
			);
		}
		leptoskit_codepush::PullReport::Pulled {
			version,
			build,
			imported,
		} => {
			let note = if imported {
				"pulled into the store"
			} else {
				"already in the store"
			};

			println!(
				"{app} {version}+{build} on {channel} from {}: {note}",
				location.bucket
			);
		}
	}

	Ok(())
}

/// Uploads a channel's releases from the store to an S3-compatible bucket,
/// `index.json` last.
fn publish(
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	location: &S3Location,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let (channel, baseline) = release_target(&root, &config, channel, platform)?;
	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	let mut bucket = S3Bucket::from_env(location)?;
	let app = &config.app.name;
	let report = if let Some(host) = baseline {
		host.publish_channel(&release_store, &mut bucket)
	} else if config.codepush.public_keys.is_empty() {
		leptoskit_codepush::publish_channel(&release_store, app, &channel, &mut bucket)
	} else {
		let keys = leptoskit_codepush::TrustedKeys::from_hex(&config.codepush.public_keys)?;
		let track = leptoskit_codepush::rollout::Track {
			app,
			channel: &channel,
			keys: &keys,
		};
		leptoskit_codepush::publish::publish_channel_with_keys(&release_store, track, &mut bucket)
	}
	.map_err(|error| anyhow::anyhow!("could not publish {app}/{channel}: {error}"))?;
	let uploaded = if report.releases.is_empty() {
		"no new releases".to_owned()
	} else {
		format!("uploaded {}", report.releases.join(", "))
	};

	println!(
		"published {app} {}+{} on {channel} to {}: {uploaded}; {} objects written, {} already \
		 present",
		report.version, report.build, location.bucket, report.written, report.already_present
	);
	Ok(())
}

/// Uploads the channel's latest `CodePush` release (bundle, `LKD2` binary deltas,
/// JSON deltas, signature, index, and approvals) directly to LeptosKit Cloud.
fn publish_cloud(
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	use std::collections::BTreeMap;

	use leptoskit_cloud::archive::Digest;
	use leptoskit_cloud::updates;

	let (config, root) = LeptoskitConfig::load()?;
	let (channel, _) = release_target(&root, &config, channel, platform)?;
	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	let app = &config.app.name;
	let latest = release_store
		.latest(app, &channel)
		.map_err(|error| anyhow::anyhow!("could not read latest release: {error}"))?
		.with_context(|| {
			format!(
				"no releases found for {app}/{channel} in {}",
				store_dir.display()
			)
		})?;

	let channel_dir = store_dir.join(app).join(&channel);
	let release_dir_name = format!("{}+{}", latest.manifest.version, latest.manifest.build);
	let release_dir = channel_dir.join(&release_dir_name);
	let index_json = std::fs::read_to_string(channel_dir.join("index.json"))
		.context("read channel index.json")?;
	let signature_json =
		std::fs::read_to_string(release_dir.join("release.sig")).context("read release.sig")?;

	let target = crate::cloud::resolve_update_target(url, org, project, environment)?;

	let upload_blob = |kind: updates::UpdateUploadKind, bytes: &[u8]| -> Result<uuid::Uuid> {
		let began = target
			.client
			.begin_update_upload(updates::BeginUpdateUpload {
				organization: target.organization.clone(),
				project: target.project.clone(),
				environment: target.environment.clone(),
				kind,
				digest: Digest::of(bytes),
				size: bytes.len() as u64,
			})?;
		crate::cloud::upload_update_ticket(&began.ticket, bytes, &target.client)?;
		Ok(began.upload_id)
	};

	let bundle_upload_id =
		upload_blob(updates::UpdateUploadKind::CodepushBundle, &latest.container)?;

	let mut delta_inputs = Vec::new();
	let mut uploaded_filenames = std::collections::BTreeSet::new();
	let deltas_dir = release_dir.join("deltas");

	if deltas_dir.is_dir() {
		for entry in std::fs::read_dir(&deltas_dir)? {
			let entry = entry?;
			let path = entry.path();

			if !path.is_file() {
				continue;
			}

			let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
			else {
				continue;
			};

			if !(filename.ends_with(".lkdelta") || filename.ends_with(".jsondelta")) {
				continue;
			}

			let bytes = std::fs::read(&path)?;
			let upload_id = upload_blob(updates::UpdateUploadKind::CodepushDelta, &bytes)?;
			uploaded_filenames.insert(filename.clone());
			delta_inputs.push(updates::CodepushDeltaInput {
				filename: filename.clone(),
				upload_id,
			});
			// Also synthesize a compact `.lkdelta` binary delta when only
			// `.jsondelta` exists on disk, giving desktop/mobile Cloud clients
			// fast constant-memory binary patching automatically.
			if let Some(stem) = filename.strip_suffix(".jsondelta") {
				let binary_name = format!("{stem}.lkdelta");

				if !deltas_dir.join(&binary_name).is_file()
					&& !uploaded_filenames.contains(&binary_name)
					&& let Ok(parsed) = serde_json::from_slice::<leptoskit_codepush::Delta>(&bytes)
					&& let Ok(binary_bytes) = parsed.encode_binary()
				{
					let bin_upload_id =
						upload_blob(updates::UpdateUploadKind::CodepushDelta, &binary_bytes)?;
					uploaded_filenames.insert(binary_name.clone());
					delta_inputs.push(updates::CodepushDeltaInput {
						filename: binary_name,
						upload_id: bin_upload_id,
					});
				}
			}
		}
	}

	let mut approvals = BTreeMap::new();
	let approvals_dir = release_dir.join("approvals");

	if approvals_dir.is_dir() {
		for entry in std::fs::read_dir(&approvals_dir)? {
			let entry = entry?;
			let path = entry.path();

			if path.is_file()
				&& path
					.extension()
					.is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
				&& let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
			{
				approvals.insert(filename, std::fs::read_to_string(&path)?);
			}
		}
	}

	let summary = target
		.client
		.publish_codepush_release(updates::PublishCodepushRelease {
			organization: target.organization,
			project: target.project,
			environment: target.environment,
			app: app.clone(),
			channel: channel.clone(),
			version: latest.manifest.version.to_string(),
			build: latest.manifest.build,
			bundle_upload_id,
			index_json,
			signature_json,
			mandatory: latest.manifest.mandatory,
			deltas: delta_inputs,
			approvals,
		})?;
	println!(
		"published {app} {}+{} on {channel} to LeptosKit Cloud ({:.1} KiB, {} deltas)",
		summary.version,
		summary.build,
		summary.bundle_size as f64 / 1024.0,
		summary.delta_count
	);
	println!("codepush server URL: {}", summary.server_url);
	println!("channel index URL:   {}", summary.index_url);
	Ok(())
}

/// Cleans up old `CodePush` releases locally or on LeptosKit Cloud.
#[allow(clippy::too_many_arguments)]
fn prune(
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	keep_previous: u32,
	use_cloud: bool,
	url: Option<&str>,
	org: Option<&str>,
	project: Option<&str>,
	environment: Option<&str>,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let (channel, _) = release_target(&root, &config, channel, platform)?;
	let app = &config.app.name;

	if use_cloud {
		let target = crate::cloud::resolve_update_target(url, org, project, environment)?;
		let report = target.client.prune_codepush_releases(
			leptoskit_cloud::updates::PruneCodepushReleases {
				organization: target.organization,
				project: target.project,
				environment: target.environment,
				app: app.clone(),
				channel: channel.clone(),
				keep_previous: Some(keep_previous),
			},
		)?;
		println!(
			"pruned {} Cloud CodePush releases on {app}/{channel} ({} objects removed, {:.1} KiB \
			 reclaimed)",
			report.removed_releases,
			report.removed_objects,
			report.bytes_reclaimed as f64 / 1024.0
		);

		return Ok(());
	}

	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(&store_dir)
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	let policy = leptoskit_codepush::RetentionPolicy {
		keep_previous: usize::try_from(keep_previous).unwrap_or(2),
		..leptoskit_codepush::RetentionPolicy::default()
	};
	let report = release_store
		.prune(app, &channel, &policy)
		.map_err(|error| anyhow::anyhow!("could not prune {app}/{channel}: {error}"))?;
	println!(
		"pruned {} local CodePush releases on {app}/{channel} ({} temp files removed, {:.1} KiB \
		 reclaimed)",
		report.removed_releases,
		report.removed_temp_files,
		report.bytes_reclaimed as f64 / 1024.0
	);
	Ok(())
}

/// Reads the signing key from `path`, or from [`SIGNING_KEY_ENV`] without
/// one. Errors never quote the key.
pub(crate) fn load_signing_key(path: Option<&str>) -> Result<ReleaseSigningKey> {
	load_key(path, SIGNING_KEY_ENV, "signing key", || {
		format!(
			"releases must be signed: pass --signing-key <PATH> or set {SIGNING_KEY_ENV}; create \
			 a key with `leptoskit codepush keygen --out <PATH>`"
		)
	})
}

/// Reads a hex secret key from `path`, or from `variable` without one.
/// Errors never quote the key.
fn load_key(
	path: Option<&str>,
	variable: &str,
	what: &str,
	missing: impl FnOnce() -> String,
) -> Result<ReleaseSigningKey> {
	let encoded = match path {
		Some(path) => std::fs::read_to_string(path)
			.with_context(|| format!("could not read the {what} {path}"))?,
		None => std::env::var(variable).map_err(|_| anyhow::anyhow!(missing()))?,
	};

	ReleaseSigningKey::from_hex(&encoded)
		.map_err(|error| anyhow::anyhow!("could not load the {what}: {error}"))
}

/// Creates a signing key at `out`, readable only by its owner, and prints the
/// public key. The secret is never printed.
fn keygen(out: &str, approver: bool) -> Result<()> {
	let mut seed = [0u8; 32];
	getrandom::fill(&mut seed)
		.map_err(|error| anyhow::anyhow!("could not gather randomness: {error}"))?;
	let key = ReleaseSigningKey::from_seed(&seed);

	let mut file = create_private_key(Path::new(out))
		.with_context(|| format!("could not create {out}; an existing key is never overwritten"))?;
	file.write_all(format!("{}\n", key.to_hex()).as_bytes())
		.and_then(|()| file.sync_all())
		.with_context(|| format!("could not write {out}"))?;

	if approver {
		println!(
			"wrote a code push approver key to {out}; keep it secret and out of version control"
		);
		println!(
			"\napps that require your approval list it in \
			 leptoskit.toml:\n\n[codepush.provenance]\napprovers = [\"{}\"]",
			key.public_key().to_hex()
		);

		return Ok(());
	}

	println!("wrote a code push signing key to {out}; keep it secret and out of version control");
	println!(
		"\ntrust it in leptoskit.toml:\n\n[codepush]\npublic_keys = [\"{}\"]",
		key.public_key().to_hex()
	);
	Ok(())
}

/// Restricts access when the file is created, before any secret is written.
#[cfg(unix)]
fn create_private_key(path: &Path) -> Result<std::fs::File> {
	use std::os::unix::fs::OpenOptionsExt;

	Ok(std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.mode(0o600)
		.open(path)?)
}

/// Fails closed when no owner-only creation primitive is available.
#[cfg(not(any(unix, windows)))]
fn create_private_key(path: &Path) -> Result<std::fs::File> {
	anyhow::bail!(
		"owner-only signing keys are not supported on this platform: {}",
		path.display()
	)
}

/// The version and build the next release of `project_version` takes: the
/// next build of the latest release when the versions match, build 1 of a
/// newer version, and an error for a version older than the latest release,
/// which clients would never update to.
fn next_version(
	store: &leptoskit_codepush::ReleaseStore,
	app: &str,
	channel: &str,
	project_version: &Version,
) -> Result<(Version, u64)> {
	let latest = store
		.latest(app, channel)
		.map_err(|error| anyhow::anyhow!("could not read the latest release: {error}"))?;
	let Some(record) = latest else {
		return Ok((project_version.clone(), 1));
	};
	let latest_version = &record.manifest.version;

	match project_version.cmp(latest_version) {
		std::cmp::Ordering::Equal => Ok((project_version.clone(), record.manifest.build + 1)),
		std::cmp::Ordering::Greater => Ok((project_version.clone(), 1)),
		std::cmp::Ordering::Less => {
			anyhow::bail!(
				"app.version {project_version} is older than the latest {channel} release \
				 {latest_version}+{}; bump app.version in leptoskit.toml",
				record.manifest.build
			)
		}
	}
}

fn serve(store: &str, dir: &str, port: Option<u16>) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;
	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(store_dir.as_std_path())
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	let port = port.unwrap_or(DEFAULT_CODEPUSH_PORT);
	let address = &config.serve.address;
	println!("serving code push updates on http://{address}:{port}/api/codepush");
	let runtime = tokio::runtime::Runtime::new().context("could not start the async runtime")?;

	let output = Utf8PathBuf::from_path_buf(config.flavor_output_directory(dir))
		.map_err(|path| anyhow::anyhow!("output path {} is not UTF-8", path.display()))?;
	let options =
		leptoskit_axum::ServeOptions::new(root.join(output).as_std_path(), address.clone(), port)
			.with_release_store(release_store);
	runtime.block_on(async {
		leptoskit_axum::serve(options)
			.await
			.map_err(|error| anyhow::anyhow!("{error}"))
	})
}

fn check(
	store: &str,
	channel: &str,
	platform: Option<Platform>,
	version: &str,
	build: u64,
) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let (channel, baseline) = release_target(&root, &config, channel, platform)?;
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;
	let store_dir = root.join(store);
	let release_store = leptoskit_codepush::ReleaseStore::open(store_dir.as_std_path())
		.map_err(|error| anyhow::anyhow!("could not open the release store: {error}"))?;
	anyhow::ensure!(
		baseline.is_none(),
		"native tracks require a rollout-aware host to check eligibility"
	);
	let current = Version::parse(version).context("could not parse the version")?;
	let plan = release_store
		.plan_update(&config.app.name, &channel, &current, build)
		.map_err(|error| anyhow::anyhow!("could not plan the update: {error}"))?;

	match plan {
		leptoskit_codepush::UpdatePlan::UpToDate => {
			println!(
				"{} {current}+{build} on {channel}: up to date",
				config.app.name
			);
		}
		leptoskit_codepush::UpdatePlan::Available(offer) => {
			println!(
				"update available: {}+{} ({}, delta: {})",
				offer.manifest.version,
				offer.manifest.build,
				offer.manifest.bundle_hash(),
				offer.delta_url.is_some()
			);
		}
	}

	Ok(())
}

/// Explicit destinations select the same namespace embedded in native hosts.
fn selected_channel(
	root: &Path,
	config: &LeptoskitConfig,
	base: &str,
	platform: Option<Platform>,
) -> Result<String> {
	Ok(release_target(root, config, base, platform)?.0)
}

/// The archived host is a local build input. Never infer the destination
/// from a guest, a registry index, or the project's current version.
fn release_target(
	root: &Path,
	config: &LeptoskitConfig,
	base: &str,
	platform: Option<Platform>,
) -> Result<(String, Option<UpdateConfiguration>)> {
	let Some(platform) = platform else {
		anyhow::ensure!(
			config.codepush.native_track.is_none(),
			"native tracks require --platform"
		);

		return Ok((base.to_owned(), None));
	};
	anyhow::ensure!(
		platform.feature().is_some(),
		"code push --platform requires a concrete application platform, such as web, ios, or \
		 android; `{platform}` is an aggregate build target"
	);
	config.ensure_platform_enabled(platform)?;

	if platform.is_native()
		&& let Some(settings) = &config.codepush.native_track
	{
		let path = settings
			.baseline
			.as_deref()
			.context("set codepush.native_track.baseline to the shipped host's codepush.json")?;
		let mut host: UpdateConfiguration = serde_json::from_slice(
			&std::fs::read(root.join(path))
				.with_context(|| format!("read native baseline {path}"))?,
		)
		.context("invalid native baseline codepush.json")?;
		let track = host
			.track
			.as_ref()
			.context("native baseline has no strict track")?;
		track.verify_pin(&host)?;
		anyhow::ensure!(
			host.enabled
				&& host.app == config.app.name
				&& track.package_id == config.native.package_id
				&& track.distribution == settings.distribution
				&& track.logical_channel == base
				&& host
					.runtime
					.host
					.as_ref()
					.is_some_and(|descriptor| descriptor.platform == platform.to_string()),
			"native baseline must enable code push and match app, package id, distribution, --channel and --platform"
		);
		// A stricter project policy must also apply to the previous remote
		// index when signing or publishing a replacement.
		if !config.codepush.public_keys.is_empty() {
			let project = leptoskit_codepush::TrustedKeys::from_hex(&config.codepush.public_keys)?;
			host.public_keys = leptoskit_codepush::TrustedKeys::from_hex(&host.public_keys)?
				.iter()
				.filter(|key| project.contains(key))
				.map(leptoskit_codepush::ReleasePublicKey::to_hex)
				.collect();

			anyhow::ensure!(
				!host.public_keys.is_empty(),
				"no publisher trusted by both the native baseline and the project"
			);
		}

		return Ok((host.channel.clone(), Some(host)));
	}
	Ok((native_config::channel(root, base, platform), None))
}

/// A bundle's signed native requirements must agree with its release channel.
fn validate_release_platform(
	root: &Path,
	source: &Path,
	config: &LeptoskitConfig,
	platform: Option<Platform>,
) -> Result<()> {
	if config.codepush.native_track.is_none() && !native_config::universal(root) {
		return Ok(());
	}

	let descriptor = source.join("runtime.json");
	let native_platform = platform.filter(|platform| platform.is_native());

	if !descriptor.is_file() && native_platform.is_none() {
		return Ok(());
	}

	let platform = native_platform.context(
		"native Wasm releases require --platform ios, android, macos, windows, or linux; use the \
		 same platform as `leptoskit native bundle --target`",
	)?;
	let runtime: RuntimeContract =
		serde_json::from_slice(&std::fs::read(&descriptor).with_context(|| {
			format!(
				"native releases need {}; build with `leptoskit native bundle --target \
				 {platform}` first",
				descriptor.display()
			)
		})?)
		.with_context(|| format!("invalid native runtime descriptor {}", descriptor.display()))?;
	let expected_shell = native_config::shell(root, config, platform);
	anyhow::ensure!(
		runtime.shell == expected_shell,
		"native runtime shell `{}` does not match --platform {platform} (expected \
		 `{expected_shell}`); release the bundle built for this platform",
		runtime.shell
	);

	Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
