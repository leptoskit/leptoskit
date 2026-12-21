//! The supported-client manifest: which RPC protocol generations still have
//! installed clients, where each one's baseline spec lives, and the staged
//! deprecation and retirement policy around the explicit protocol minimum.
//!
//! Protocol generations are numbered independently of native app releases and
//! code-push bundle versions. A single protocol generation can serve many
//! native and bundle releases, so the manifest never accepts or infers a
//! protocol generation from those versions.

use std::collections::BTreeMap;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use leptoskit_rpc_codegen::ApiSpec;
use serde::Deserialize;

/// Marks a supported-client manifest and its format version.
const MANIFEST_MARKER: &str = "leptoskit_rpc_clients";
/// The manifest format this tool reads.
const MANIFEST_VERSION: u32 = 1;

/// One protocol generation's lifecycle stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GenerationStatus {
	Supported,
	Deprecated,
	Retired,
	Current,
}

impl GenerationStatus {
	pub(super) fn as_str(self) -> &'static str {
		match self {
			Self::Supported => "supported",
			Self::Deprecated => "deprecated",
			Self::Retired => "retired",
			Self::Current => "current",
		}
	}
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
	#[serde(rename = "leptoskit_rpc_clients")]
	_version: u32,
	protocol_minimum: u32,
	current_protocol: u32,
	generations: Vec<RawGeneration>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGeneration {
	protocol: u32,
	status: GenerationStatus,
	#[serde(default)]
	baseline: Option<String>,
	#[serde(default)]
	deprecated_in_protocol: Option<u32>,
	#[serde(default)]
	retired_in_protocol: Option<u32>,
}

/// A still-supported client protocol generation and the baseline spec every
/// change is checked against.
#[derive(Debug, Clone)]
pub(super) struct SupportedBaseline {
	pub(super) protocol: u32,
	pub(super) status: GenerationStatus,
	pub(super) baseline: String,
	pub(super) spec: ApiSpec,
}

/// Breaking changes found against one still-supported baseline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BaselineBreaks {
	pub(super) protocol: u32,
	pub(super) baseline: String,
	pub(super) breaks: Vec<String>,
}

/// A validated supported-client manifest with every still-supported baseline
/// loaded.
#[derive(Debug, Clone)]
pub(super) struct SupportedClients {
	pub(super) protocol_minimum: u32,
	pub(super) current_protocol: u32,
	pub(super) baselines: Vec<SupportedBaseline>,
}

impl SupportedClients {
	/// Reads and validates `path`, then loads every current, supported, and
	/// deprecated baseline relative to the manifest's directory. Retired
	/// entries are validated for staged deprecation, but their baselines are
	/// not read.
	pub(super) fn load(path: &Path) -> Result<Self> {
		let text = std::fs::read_to_string(path).with_context(|| {
			format!(
				"could not read supported-client manifest {}",
				path.display()
			)
		})?;
		let raw = parse_manifest(path, &text)?;
		let protocol_minimum = raw.protocol_minimum;
		let current_protocol = raw.current_protocol;
		let generations = validate_manifest(path, raw)?;
		let baselines = load_baselines(path, generations)?;

		Ok(Self {
			protocol_minimum,
			current_protocol,
			baselines,
		})
	}

	/// Compares `current` against every still-supported baseline in protocol
	/// order, returning only the baselines with breaking changes.
	pub(super) fn compare(&self, current: &ApiSpec, include_internal: bool) -> Vec<BaselineBreaks> {
		let mut failures = Vec::new();

		for baseline in &self.baselines {
			let previous = baseline.spec.published(include_internal, &[]);
			let breaks = previous.breaking_changes(current);

			if !breaks.is_empty() {
				failures.push(BaselineBreaks {
					protocol: baseline.protocol,
					baseline: baseline.baseline.clone(),
					breaks,
				});
			}
		}

		failures
	}
}

fn parse_manifest(path: &Path, text: &str) -> Result<RawManifest> {
	let value: serde_json::Value = serde_json::from_str(text)
		.with_context(|| format!("reading supported-client manifest {}", path.display()))?;
	let found = value
		.get(MANIFEST_MARKER)
		.and_then(serde_json::Value::as_u64)
		.ok_or_else(|| invalid(path, format!("missing `{MANIFEST_MARKER}` version marker")))?;

	if found != u64::from(MANIFEST_VERSION) {
		bail!(
			"supported-client manifest {} uses version {found}; this tool reads version \
			 {MANIFEST_VERSION}",
			path.display()
		);
	}

	serde_json::from_value(value).map_err(|error| invalid(path, error.to_string()))
}

fn validate_manifest(path: &Path, raw: RawManifest) -> Result<BTreeMap<u32, RawGeneration>> {
	let RawManifest {
		_version: _,
		protocol_minimum,
		current_protocol,
		generations,
	} = raw;

	if protocol_minimum == 0 {
		return Err(invalid(path, "`protocol_minimum` must be at least 1"));
	}

	if current_protocol == 0 {
		return Err(invalid(path, "`current_protocol` must be at least 1"));
	}

	if protocol_minimum > current_protocol {
		return Err(invalid(
			path,
			format!(
				"`protocol_minimum` {protocol_minimum} cannot exceed `current_protocol` \
				 {current_protocol}"
			),
		));
	}

	let by_protocol = index_generations(path, current_protocol, generations)?;
	let mut baseline_paths: BTreeMap<PathBuf, (u32, String)> = BTreeMap::new();

	for (&protocol, generation) in &by_protocol {
		validate_generation(
			path,
			protocol,
			generation,
			current_protocol,
			protocol_minimum,
			&mut baseline_paths,
		)?;
	}

	let current = by_protocol
		.get(&current_protocol)
		.expect("contiguous generations include current_protocol");

	if current.status != GenerationStatus::Current {
		return Err(invalid(
			path,
			format!(
				"protocol generation {current_protocol} must have status `current`, not `{}`",
				current.status.as_str()
			),
		));
	}

	Ok(by_protocol)
}

fn index_generations(
	path: &Path,
	current_protocol: u32,
	generations: Vec<RawGeneration>,
) -> Result<BTreeMap<u32, RawGeneration>> {
	let mut by_protocol = BTreeMap::new();

	for generation in generations {
		let protocol = generation.protocol;

		if protocol == 0 {
			return Err(invalid(
				path,
				"protocol generation 0 is invalid; protocol generations start at 1",
			));
		}

		if by_protocol.insert(protocol, generation).is_some() {
			return Err(invalid(
				path,
				format!("protocol generation {protocol} is listed more than once"),
			));
		}
	}

	if let Some((&protocol, _)) = by_protocol.iter().next_back()
		&& protocol > current_protocol
	{
		return Err(invalid(
			path,
			format!(
				"protocol generation {protocol} is beyond `current_protocol` {current_protocol}"
			),
		));
	}

	if by_protocol.len() != current_protocol as usize {
		// Every indexed protocol is at most `current_protocol` and unique, so
		// there are at most `len + 1` candidates before a gap must appear.
		// Bound the scan so a huge `current_protocol` cannot spin the loop.
		let bound = u32::try_from(by_protocol.len())
			.unwrap_or(u32::MAX)
			.saturating_add(1)
			.min(current_protocol);

		for protocol in 1..=bound {
			if !by_protocol.contains_key(&protocol) {
				return Err(invalid(
					path,
					format!(
						"protocol generation {protocol} is missing; generations must cover every \
						 protocol from 1 through `current_protocol` {current_protocol} without gaps"
					),
				));
			}
		}
	}

	Ok(by_protocol)
}

fn validate_generation(
	path: &Path,
	protocol: u32,
	generation: &RawGeneration,
	current_protocol: u32,
	protocol_minimum: u32,
	baseline_paths: &mut BTreeMap<PathBuf, (u32, String)>,
) -> Result<()> {
	let status = generation.status;
	let deprecated_in = generation.deprecated_in_protocol;
	let retired_in = generation.retired_in_protocol;

	match status {
		GenerationStatus::Current => {
			if protocol != current_protocol {
				return Err(invalid(
					path,
					format!(
						"protocol generation {protocol} has status `current`, but `current_protocol` \
						 is {current_protocol}"
					),
				));
			}

			if deprecated_in.is_some() || retired_in.is_some() {
				return Err(invalid(
					path,
					format!(
						"current protocol generation {protocol} must not list \
						 `deprecated_in_protocol` or `retired_in_protocol`"
					),
				));
			}

			validate_baseline(
				path,
				baseline_paths,
				protocol,
				status,
				generation.baseline.as_deref(),
			)?;
		}
		GenerationStatus::Supported => {
			if deprecated_in.is_some() || retired_in.is_some() {
				return Err(invalid(
					path,
					format!(
						"supported protocol generation {protocol} must not list \
						 `deprecated_in_protocol` or `retired_in_protocol`"
					),
				));
			}

			validate_baseline(
				path,
				baseline_paths,
				protocol,
				status,
				generation.baseline.as_deref(),
			)?;
		}
		GenerationStatus::Deprecated => {
			if retired_in.is_some() {
				return Err(invalid(
					path,
					format!(
						"deprecated protocol generation {protocol} must not list \
						 `retired_in_protocol`; retire it explicitly instead"
					),
				));
			}

			let Some(deprecated_in) = deprecated_in else {
				return Err(invalid(
					path,
					format!(
						"deprecated protocol generation {protocol} has no \
						 `deprecated_in_protocol`"
					),
				));
			};

			if deprecated_in <= protocol || deprecated_in > current_protocol {
				return Err(invalid(
					path,
					format!(
						"protocol generation {protocol} has `deprecated_in_protocol` {deprecated_in}; \
						 expected {protocol} < deprecated_in_protocol <= current_protocol \
						 {current_protocol}"
					),
				));
			}

			validate_baseline(
				path,
				baseline_paths,
				protocol,
				status,
				generation.baseline.as_deref(),
			)?;
		}
		GenerationStatus::Retired => {
			if generation.baseline.is_some() {
				return Err(invalid(
					path,
					format!("retired protocol generation {protocol} must not list a `baseline`"),
				));
			}

			let (Some(deprecated_in), Some(retired_in)) = (deprecated_in, retired_in) else {
				return Err(invalid(
					path,
					format!(
						"retired protocol generation {protocol} lacks staged deprecation; record \
						 `deprecated_in_protocol` and `retired_in_protocol` with {protocol} < \
						 deprecated_in_protocol < retired_in_protocol <= current_protocol \
						 {current_protocol}"
					),
				));
			};

			if !(protocol < deprecated_in
				&& deprecated_in < retired_in
				&& retired_in <= current_protocol)
			{
				return Err(invalid(
					path,
					format!(
						"retired protocol generation {protocol} has deprecation stages \
						 `deprecated_in_protocol` {deprecated_in} and `retired_in_protocol` \
						 {retired_in}; expected {protocol} < deprecated_in_protocol < \
						 retired_in_protocol <= current_protocol {current_protocol}"
					),
				));
			}
		}
	}

	if status == GenerationStatus::Retired {
		if protocol >= protocol_minimum {
			return Err(invalid(
				path,
				format!(
					"retired protocol generation {protocol} must be below `protocol_minimum` \
					 {protocol_minimum}"
				),
			));
		}
	} else if protocol < protocol_minimum {
		return Err(invalid(
			path,
			format!(
				"protocol generation {protocol} is still {} but is below `protocol_minimum` \
				 {protocol_minimum}; deprecate it first and retire it explicitly before raising \
				 the minimum",
				status.as_str()
			),
		));
	}

	Ok(())
}

fn load_baselines(
	path: &Path,
	generations: BTreeMap<u32, RawGeneration>,
) -> Result<Vec<SupportedBaseline>> {
	let manifest_dir = path
		.parent()
		.filter(|parent| !parent.as_os_str().is_empty())
		.unwrap_or_else(|| Path::new("."));
	let canonical_dir = std::fs::canonicalize(manifest_dir).with_context(|| {
		format!(
			"could not resolve supported-client manifest directory {}",
			manifest_dir.display()
		)
	})?;
	let mut baselines = Vec::new();
	let mut canonical_paths: BTreeMap<PathBuf, (u32, String)> = BTreeMap::new();

	for (protocol, generation) in generations {
		if generation.status == GenerationStatus::Retired {
			continue;
		}

		let baseline = generation
			.baseline
			.expect("non-retired generations have baselines");
		let relative = normalized_baseline_path(path, protocol, &baseline)?;
		let baseline_path = manifest_dir.join(&relative);
		let metadata = std::fs::symlink_metadata(&baseline_path).with_context(|| {
			format!(
				"could not inspect baseline `{baseline}` for protocol generation {protocol} at {}",
				baseline_path.display()
			)
		})?;

		if !metadata.file_type().is_file() {
			return Err(invalid(
				path,
				format!(
					"baseline `{baseline}` for protocol generation {protocol} must be a regular file \
					 beneath the manifest directory"
				),
			));
		}

		let canonical = std::fs::canonicalize(&baseline_path).with_context(|| {
			format!(
				"could not resolve baseline `{baseline}` for protocol generation {protocol} at {}",
				baseline_path.display()
			)
		})?;

		if canonical == canonical_dir || !canonical.starts_with(&canonical_dir) {
			return Err(invalid(
				path,
				format!(
					"baseline `{baseline}` for protocol generation {protocol} resolves outside the \
					 manifest directory"
				),
			));
		}

		if let Some((first_protocol, first_baseline)) =
			canonical_paths.insert(canonical.clone(), (protocol, baseline.clone()))
		{
			return Err(invalid(
				path,
				format!(
					"baseline `{baseline}` for protocol generation {protocol} resolves to the same \
					 file as baseline `{first_baseline}` for protocol generation {first_protocol}"
				),
			));
		}

		let text = std::fs::read_to_string(&canonical).with_context(|| {
			format!(
				"could not read baseline `{baseline}` for protocol generation {protocol} at {}",
				baseline_path.display()
			)
		})?;
		let spec = ApiSpec::from_json(&text).with_context(|| {
			format!(
				"reading baseline `{baseline}` for protocol generation {protocol} at {}",
				baseline_path.display()
			)
		})?;

		baselines.push(SupportedBaseline {
			protocol,
			status: generation.status,
			baseline,
			spec,
		});
	}

	Ok(baselines)
}

fn validate_baseline(
	path: &Path,
	baseline_paths: &mut BTreeMap<PathBuf, (u32, String)>,
	protocol: u32,
	status: GenerationStatus,
	baseline: Option<&str>,
) -> Result<()> {
	let Some(baseline) = baseline.filter(|value| !value.trim().is_empty()) else {
		return Err(invalid(
			path,
			format!(
				"protocol generation {protocol} is {} but has no `baseline`",
				status.as_str()
			),
		));
	};
	let normalized = normalized_baseline_path(path, protocol, baseline)?;

	if let Some((first_protocol, first_baseline)) =
		baseline_paths.insert(normalized, (protocol, baseline.to_owned()))
	{
		return Err(invalid(
			path,
			format!(
				"baseline `{baseline}` for protocol generation {protocol} duplicates baseline \
				 `{first_baseline}` for protocol generation {first_protocol} after path \
				 normalization"
			),
		));
	}

	Ok(())
}

fn normalized_baseline_path(
	manifest_path: &Path,
	protocol: u32,
	baseline: &str,
) -> Result<PathBuf> {
	let relative = Path::new(baseline);

	if relative.is_absolute() {
		return Err(invalid(
			manifest_path,
			format!(
				"baseline `{baseline}` for protocol generation {protocol} must be relative to the \
				 manifest directory"
			),
		));
	}

	let mut normalized = PathBuf::new();
	let mut has_normal = false;

	for component in relative.components() {
		match component {
			Component::CurDir => {}
			Component::Normal(part) => {
				has_normal = true;
				normalized.push(part);
			}
			Component::ParentDir => {
				return Err(invalid(
					manifest_path,
					format!(
						"baseline `{baseline}` for protocol generation {protocol} must stay within \
						 the manifest directory; `..` is not allowed"
					),
				));
			}
			Component::RootDir | Component::Prefix(_) => {
				return Err(invalid(
					manifest_path,
					format!(
						"baseline `{baseline}` for protocol generation {protocol} must be relative \
						 to the manifest directory"
					),
				));
			}
		}
	}

	if !has_normal {
		return Err(invalid(
			manifest_path,
			format!(
				"baseline `{baseline}` for protocol generation {protocol} must name a file beneath \
				 the manifest directory"
			),
		));
	}

	Ok(normalized)
}

fn invalid(path: &Path, message: impl std::fmt::Display) -> anyhow::Error {
	anyhow::anyhow!(
		"invalid supported-client manifest {}: {message}",
		path.display()
	)
}

#[cfg(test)]
mod tests;
