//! Receipts are pinned by trusted CI, outside either source tree. The
//! planner verifies the native inventory and runtime and data contracts.

mod produce;

#[cfg(test)]
pub(super) use produce::capture;
pub(super) use produce::produce;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::capability::CAP_HOST_UPDATE_CODEPUSH;
use leptoskit_codepush::capability::CapabilityState;
use leptoskit_codepush::capability::ContractCompatibility;
use leptoskit_codepush::capability::RuntimeContract;
use leptoskit_codepush::hash_bytes;
use leptoskit_codepush::installed::UpdateConfiguration;
use leptoskit_config::LeptoskitConfig;
use serde::Deserialize;
use serde::Serialize;
use walkdir::WalkDir;

use super::Request;
use super::Revision;
use super::history::Snapshot;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileDigest {
	pub path: PathBuf,
	pub sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
	commit: String,
	app_id: String,
	target: String,
	platform: String,
	distribution: String,
	native: BTreeMap<String, String>,
	data_sha256: String,
	runtime_sha256: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	host_sha256: Option<String>,
	codepush_sha256: Option<String>,
	wasm_sha256: Option<String>,
	request_sha256: Option<String>,
	shipped_sha256: Option<String>,
}

/// Only populated for an eligible plan. The guest uses the shipped channel.
#[derive(Debug, Serialize)]
pub(super) struct OtaInputs {
	pub(super) app: String,
	pub(super) channel: String,
	pub(super) codepush: FileDigest,
	pub(super) runtime: FileDigest,
	pub(super) wasm: FileDigest,
}

struct Artifacts {
	update: UpdateConfiguration,
	codepush: FileDigest,
	runtime: FileDigest,
	wasm: FileDigest,
	request_sha256: String,
	shipped_sha256: Option<String>,
}

pub(super) struct Evidence {
	native: BTreeMap<String, String>,
	data: String,
	runtime: RuntimeContract,
	host: Option<RuntimeContract>,
	artifacts: Option<Artifacts>,
}

fn checked(path: &Path, expected: &str) -> Result<Vec<u8>> {
	ensure!(
		path.symlink_metadata()?.is_file(),
		"expected a regular file at {}",
		path.display()
	);
	let bytes = fs::read(path)?;
	ensure!(
		!bytes.is_empty() && hash_bytes(&bytes) == expected,
		"empty file or SHA-256 mismatch at {}",
		path.display()
	);
	Ok(bytes)
}

fn inventory(root: &Path) -> Result<BTreeMap<String, String>> {
	let mut files = BTreeMap::new();

	for entry in WalkDir::new(root).follow_root_links(false) {
		let entry = entry?;

		if entry.file_type().is_dir() {
			continue;
		}

		ensure!(
			entry.file_type().is_file(),
			"native inputs must be regular files"
		);
		let path = entry
			.path()
			.strip_prefix(root)?
			.to_str()
			.context("invalid native input path")?
			.replace(std::path::MAIN_SEPARATOR, "/");
		files.insert(path, hash_bytes(&fs::read(entry.path())?));
	}

	ensure!(!files.is_empty(), "empty native inventory");
	Ok(files)
}

pub(super) fn read_pinned(dir: &Path, file: &FileDigest) -> Result<Vec<u8>> {
	let mut path = dir.to_owned();

	for component in file.path.components() {
		ensure!(
			matches!(component, std::path::Component::Normal(_)),
			"expected relative evidence path"
		);
		path.push(component);
		ensure!(
			!path.symlink_metadata()?.is_symlink(),
			"symlink in evidence path"
		);
	}

	checked(&path, &file.sha256)
}

fn verify_config(
	update: &UpdateConfiguration,
	request: &Request,
	build: &Revision,
	config: &LeptoskitConfig,
) -> Result<()> {
	if !update.server.is_empty() {
		let server = url::Url::parse(&update.server).context("invalid code push server")?;
		ensure!(
			server.scheme() == "https"
				&& server.username().is_empty()
				&& server.password().is_none()
				&& server.query().is_none()
				&& server.fragment().is_none(),
			"release evidence requires a public HTTPS server URL without credentials or query"
		);
	}

	ensure!(
		config.native.package_id == request.app_id
			&& config.app.default_platform.to_string() == request.platform
			&& update.enabled == config.codepush.enabled
			&& !update.allow_http
			&& update.server == config.codepush.server
			&& update.public_keys == config.codepush.public_keys
			&& update.app == config.app.name
			&& update.runtime.plugins == config.native.plugins
			&& serde_json::to_value(&update.provenance)?
				== serde_json::to_value(&config.codepush.provenance)?,
		"code push configuration differs from the approved target"
	);

	match (&config.codepush.native_track, &update.track) {
		(Some(settings), Some(track)) => {
			ensure!(
				settings.distribution == request.distribution
					&& track.distribution == settings.distribution
					&& track.package_id == request.app_id
					&& track.logical_channel == config.codepush.channel
					&& track.native_version == super::version(build)?
					&& track.native_build == build.build
					&& update.runtime.shell
						== format!("{}/{}", config.native.update_contract, request.platform),
				"native track differs from the approved build"
			);
			track.verify_pin(update)?;
		}
		(None, None) => {}
		_ => anyhow::bail!("missing or unexpected native track"),
	}

	Ok(())
}

pub(super) fn load(
	dir: &Path,
	request: &Request,
	build: &Revision,
	snapshot: &Snapshot<'_>,
) -> Result<Option<Evidence>> {
	let Some(file) = &build.evidence else {
		return Ok(None);
	};
	let receipt: Receipt = serde_json::from_slice(&read_pinned(dir, file)?)?;
	ensure!(
		receipt.commit == build.commit
			&& receipt.app_id == request.app_id
			&& receipt.target == request.target
			&& receipt.platform == request.platform
			&& receipt.distribution == request.distribution,
		"evidence belongs to a different build or distribution"
	);
	let folder = file.path.parent().context("missing evidence directory")?;
	let dir = dir.join(folder);
	ensure!(
		inventory(&dir.join("native"))? == receipt.native,
		"generated native inventory differs"
	);
	let data: serde_json::Map<String, serde_json::Value> =
		serde_json::from_slice(&checked(&dir.join("data.json"), &receipt.data_sha256)?)?;
	ensure!(!data.is_empty(), "empty data contract");
	let runtime: RuntimeContract = serde_json::from_slice(&checked(
		&dir.join("runtime.json"),
		&receipt.runtime_sha256,
	)?)?;

	if let Some(host) = &runtime.host {
		ensure!(host.platform == request.platform, "host platform differs");
	}

	let mut native = receipt.native;
	let mut artifacts = None;
	let host = if let Some(digest) = &receipt.host_sha256 {
		let mut inputs = serde_json::from_slice(&fs::read(dir.join("native/inputs.json"))?)?;
		produce::validate_inputs(&inputs, &request.platform)?;
		let installed: RuntimeContract =
			serde_json::from_slice(&checked(&dir.join("host.json"), digest)?)?;
		ensure!(
			installed
				.host
				.as_ref()
				.is_some_and(|h| h.platform == request.platform && h.flavor == request.platform)
				&& runtime.verify_guest(&installed)? == ContractCompatibility::Verified,
			"unverified build runtime"
		);
		if let (Some(codepush), Some(wasm), Some(request_sha256)) = (
			receipt.codepush_sha256,
			receipt.wasm_sha256,
			receipt.request_sha256,
		) {
			ensure!(
				inputs["mobile/codepush.json"] == codepush,
				"archived code push config differs from generated inputs"
			);
			let bytes = checked(&dir.join("codepush.json"), &codepush)?;

			checked(&dir.join("app.wasm"), &wasm)?;
			let update: UpdateConfiguration = serde_json::from_slice(&bytes)?;
			verify_config(&update, request, build, &snapshot.resolved(request)?)?;
			ensure!(
				update.runtime == installed,
				"archived host differs from code push config"
			);

			if update.track.is_some() {
				// Only these three verified fields change for a new build
				// of the same host. Keep the original file and digest intact.
				let mut comparable: serde_json::Value = serde_json::from_slice(&bytes)?;
				comparable["channel"] = serde_json::Value::Null;
				comparable["track"]["native_version"] = serde_json::Value::Null;
				comparable["track"]["native_build"] = serde_json::Value::Null;
				inputs.insert(
					"mobile/codepush.json".into(),
					hash_bytes(&serde_json::to_vec(&comparable)?),
				);
				native.insert(
					"inputs.json".into(),
					hash_bytes(&serde_json::to_vec(&inputs)?),
				);

				if update.enabled {
					let pin = |name: &str, sha256| FileDigest {
						path: folder.join(name),
						sha256,
					};
					artifacts = Some(Artifacts {
						update,
						codepush: pin("codepush.json", codepush),
						runtime: pin("runtime.json", receipt.runtime_sha256),
						wasm: pin("app.wasm", wasm),
						request_sha256,
						shipped_sha256: receipt.shipped_sha256,
					});
				}
			}
		}
		Some(installed)
	} else {
		None
	};

	Ok(Some(Evidence {
		native,
		data: receipt.data_sha256,
		runtime,
		host,
		artifacts,
	}))
}

pub(super) fn same_lineage(
	host: Option<&Evidence>,
	previous: Option<&Evidence>,
	shipped: &Revision,
) -> bool {
	let (Some(host), Some(previous)) = (host, previous) else {
		return false;
	};
	let Some(prior) = &previous.artifacts else {
		return false;
	};
	host.native == previous.native
		&& host.data == previous.data
		&& shipped
			.evidence
			.as_ref()
			.is_some_and(|pin| prior.shipped_sha256.as_ref() == Some(&pin.sha256))
}

pub(super) fn ota_inputs(
	host: Option<Evidence>,
	guest: Option<Evidence>,
	request: &Request,
) -> Result<Option<OtaInputs>> {
	let (Some(host), Some(guest)) = (
		host.and_then(|e| e.artifacts),
		guest.and_then(|e| e.artifacts),
	) else {
		return Ok(None);
	};
	ensure!(
		guest.request_sha256 == request.approval_digest()?,
		"candidate evidence belongs to a different request"
	);
	host.update
		.track
		.context("missing shipped track")?
		.verify_version(&super::version(&request.candidate)?)?;
	Ok(Some(OtaInputs {
		app: host.update.app,
		channel: host.update.channel,
		codepush: host.codepush,
		runtime: guest.runtime,
		wasm: guest.wasm,
	}))
}

/// Return true only for confirmed changes requiring a major release.
/// Missing or incomplete evidence still bars OTA.
pub(super) fn compare(
	host: Option<&Evidence>,
	guest: Option<&Evidence>,
	reasons: &mut Vec<&'static str>,
) -> bool {
	let (Some(host), Some(guest)) = (host, guest) else {
		reasons.push("missing_evidence");

		return false;
	};
	let mut incompatible = false;

	if host.native != guest.native {
		reasons.push("generated_native_change");
		incompatible = true;
	}

	if host.data != guest.data {
		reasons.push("data_change");
		incompatible = true;
	}

	// Older pinned receipts supplied just one role in runtime.json.
	let installed = host.host.as_ref().unwrap_or(&host.runtime);
	let candidate = &guest.runtime;

	if installed.abi != candidate.abi
		|| installed.shell != candidate.shell
		|| candidate
			.plugins
			.iter()
			.any(|p| !installed.plugins.contains(p))
	{
		reasons.push("runtime_change");

		return true;
	}

	if installed.shell.trim().is_empty()
		|| installed.host.is_none()
		|| candidate.requirements.is_none()
	{
		reasons.push("unverified_runtime");

		return incompatible;
	}

	match candidate.verify_guest(installed) {
		Ok(ContractCompatibility::Verified) => {}
		Ok(_) => reasons.push("unverified_runtime"),
		Err(_) => {
			reasons.push("runtime_change");
			incompatible = true;
		}
	}
	if !installed.host.as_ref().is_some_and(|host| {
		matches!(
			host.state_of(CAP_HOST_UPDATE_CODEPUSH),
			Some((CapabilityState::Available, _))
		)
	}) {
		reasons.push("host_updates_unavailable");
	}

	incompatible
}
