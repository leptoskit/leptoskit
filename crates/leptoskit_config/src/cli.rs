//! App command-line client and release settings.

use std::path::Component;
use std::path::PathBuf;

use serde::Deserialize;
use serde::Serialize;

use crate::ConfigError;

/// Dedicated release signing seed. Strip this from build and plugin subprocesses.
pub const SIGNING_KEY_ENV: &str = "LEPTOSKIT_CLI_SIGNING_KEY";

/// Native binaries supported by the app CLI release workflow.
pub const TARGETS: &[&str] = &[
	"aarch64-apple-darwin",
	"aarch64-pc-windows-msvc",
	"aarch64-unknown-linux-gnu",
	"x86_64-apple-darwin",
	"x86_64-pc-windows-msvc",
	"x86_64-unknown-linux-gnu",
];

/// Settings for `lk cli generate`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CliConfig {
	/// Allow building this app's CLI.
	pub enabled: bool,
	/// Binary name, defaulting to the app package name.
	pub name: Option<String>,
	/// Default Rust target triple. Omit to build for the host.
	pub target: Option<String>,
	/// RPC origin embedded in the program.
	pub server_url: Option<String>,
	/// Optional list of exact RPC names. An empty list includes all eligible annotated commands.
	pub operations: Vec<String>,
	/// Directory of a crate with commands of your own, relative to `leptoskit.toml`. Its `Commands`
	/// join the generated ones and run without a server.
	pub commands: Option<PathBuf>,
	/// Where to ship releases.
	pub publish: CliPublish,
}

/// Destination of a complete signed release.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Provider {
	/// A versioned directory under the managed CLI output.
	#[default]
	Local,
	/// Stage locally for inclusion in the next LeptosKit Cloud deployment.
	Cloud,
	/// A GitHub release in `repository`.
	Github,
	/// The configured S3-compatible bucket.
	S3,
}

/// Settings for `lk cli publish`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CliPublish {
	/// Defaults to local files.
	pub provider: Provider,
	/// Pinned Ed25519 public key in lowercase hex. Required for Cloud downloads.
	pub public_key: Option<String>,
	/// Rust triples to release together, defaulting to the generation target.
	pub targets: Vec<String>,
	/// GitHub owner/repository.
	pub repository: Option<String>,
	/// S3-compatible object store.
	pub s3: Option<CliBucket>,
}

/// Object store address. AWS credentials come from the environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CliBucket {
	/// HTTPS endpoint.
	pub endpoint: String,
	/// Bucket name.
	pub bucket: String,
	/// Signing region, e.g. `auto` on R2.
	pub region: String,
	/// Optional path within the bucket.
	pub prefix: Option<String>,
	/// Address the bucket by path instead of subdomain.
	#[serde(default)]
	pub path_style: bool,
}

fn valid_origin(raw: &str, allow_local: bool) -> bool {
	let Ok(url) = url::Url::parse(raw) else {
		return false;
	};
	let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
	url.has_host()
		&& (url.scheme() == "https" || allow_local && local && url.scheme() == "http")
		&& url.username().is_empty()
		&& url.password().is_none()
		&& url.query().is_none()
		&& url.fragment().is_none()
		&& url.path() == "/"
}

fn invalid(reason: &str) -> ConfigError {
	ConfigError::InvalidCli(reason.into())
}

impl CliConfig {
	pub(crate) fn is_default(&self) -> bool {
		self == &Self::default()
	}
	/// Check the effective server, including command-line overrides.
	pub fn validate_server(raw: &str) -> Result<(), ConfigError> {
		if !valid_origin(raw, true) {
			return Err(ConfigError::InvalidCli(
				"server_url must be an HTTPS origin or loopback HTTP origin without credentials"
					.into(),
			));
		}

		Ok(())
	}

	pub(crate) fn validate(&self, app: &str) -> Result<(), ConfigError> {
		if self.enabled || self.name.is_some() {
			let name = self.name.as_deref().unwrap_or(app);

			if !name.starts_with(|c: char| c.is_ascii_alphabetic())
				|| !name
					.bytes()
					.all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
			{
				return Err(invalid(
					"name must start with an ASCII letter and contain only letters, digits, '-' or '_'",
				));
			}
		}

		if let Some(url) = &self.server_url {
			Self::validate_server(url)?;
		}

		if self.commands.as_ref().is_some_and(|path| {
			path.as_os_str().is_empty()
				|| path
					.components()
					.any(|part| matches!(part, Component::Prefix(_) | Component::RootDir))
		}) {
			return Err(invalid(
				"commands must be the directory of a crate, relative to leptoskit.toml",
			));
		}

		for target in self.target.iter().chain(&self.publish.targets) {
			if !TARGETS.contains(&target.as_str()) {
				return Err(ConfigError::InvalidCli(format!(
					"unsupported target `{target}`, expected one of {}",
					TARGETS.join(", ")
				)));
			}
		}

		for list in [&self.operations, &self.publish.targets] {
			if list
				.iter()
				.enumerate()
				.any(|(i, v)| v.trim().is_empty() || list[..i].contains(v))
			{
				return Err(invalid(
					"operations and publish.targets must contain unique, nonempty entries",
				));
			}
		}

		match self.publish.provider {
			Provider::Local => Ok(()),
			Provider::Cloud => self.validate_cloud(),
			Provider::Github => self.validate_github(),
			Provider::S3 => self.validate_s3(),
		}
	}

	fn validate_cloud(&self) -> Result<(), ConfigError> {
		if !self.enabled {
			return Err(invalid("Cloud CLI downloads require cli.enabled = true"));
		}

		if !self.publish.public_key.as_deref().is_some_and(|key| {
			key.len() == 64
				&& key
					.bytes()
					.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
		}) {
			return Err(invalid(
				"Cloud CLI downloads require publish.public_key (64 lowercase hex characters)",
			));
		}

		Ok(())
	}

	fn validate_github(&self) -> Result<(), ConfigError> {
		let segment = |s: &str| {
			!s.is_empty()
				&& !s.starts_with(['.', '-'])
				&& s.bytes()
					.all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
		};

		if !self
			.publish
			.repository
			.as_deref()
			.and_then(|s| s.split_once('/'))
			.is_some_and(|(owner, repo)| segment(owner) && segment(repo))
		{
			return Err(invalid(
				"publish.repository must be owner/repository for GitHub releases",
			));
		}

		Ok(())
	}

	fn validate_s3(&self) -> Result<(), ConfigError> {
		let bucket = self
			.publish
			.s3
			.as_ref()
			.ok_or_else(|| invalid("configure [cli.publish.s3] for S3 releases"))?;

		if !valid_origin(&bucket.endpoint, false)
			|| bucket.bucket.is_empty()
			|| bucket.region.is_empty()
		{
			return Err(invalid(
				"publish.s3 needs an HTTPS origin, bucket and region",
			));
		}

		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn app_cli_defaults_to_disabled_local_distribution() {
		let cli: CliConfig = toml::from_str("").unwrap();
		assert!(!cli.enabled);
		assert_eq!(cli.publish.provider, Provider::Local);
		assert!(cli.target.is_none());
		assert!(cli.operations.is_empty() && cli.publish.targets.is_empty());
		assert!(toml::from_str::<CliConfig>("include_internal = true").is_err());
	}

	#[test]
	fn app_cli_cloud_requires_an_enabled_client_and_a_canonical_public_key() {
		let mut cli: CliConfig = toml::from_str("[publish]\nprovider = 'cloud'").unwrap();
		cli.publish.public_key = Some("ab".repeat(32));
		assert!(cli.validate("notes").is_err());
		cli.enabled = true;
		cli.validate("notes").unwrap();

		for invalid in ["ab".repeat(31), "xx".repeat(32), "AB".repeat(32)] {
			cli.publish.public_key = Some(invalid);
			assert!(cli.validate("notes").is_err());
		}
	}

	#[test]
	fn app_cli_rejects_unsafe_defaults_and_missing_provider_settings() {
		for raw in [
			"name = '../oops'",
			"server_url = 'http://notes.example'",
			"server_url = 'https://user:password@notes.example'",
			"target = 'invalid'",
			"operations = ['one','one']",
			"commands = ''",
			"commands = '/notes/commands'",
			"[publish]\nprovider = 'github'",
			"[publish]\nprovider = 'github'\nrepository = '../app'",
			"[publish]\nprovider = 's3'",
			"enabled = true\n[publish]\nprovider = 'cloud'",
			"enabled = true\n[publish]\nprovider = 'cloud'\npublic_key = 'bad'",
			"[publish]\ntargets = ['aarch64-apple-darwin','aarch64-apple-darwin']",
		] {
			let cli: CliConfig = toml::from_str(raw).unwrap();
			assert!(cli.validate("notes").is_err(), "{raw}");
		}
		let shared: CliConfig = toml::from_str("commands = '../commands'").unwrap();
		shared.validate("notes").unwrap();
		CliConfig::validate_server("http://127.0.0.1:3000").unwrap();
		let github: CliConfig =
			toml::from_str("[publish]\nprovider = 'github'\nrepository = 'example/notes'").unwrap();
		github.validate("notes").unwrap();
	}
}
