//! Native desktop auto-updater configuration (`[updater]`).
//!
//! Configures automatic full-application binary/bundle updates on macOS,
//! Windows, and Linux — backed either by LeptosKit Cloud or a self-hosted /
//! custom update server.
//!
//! ```toml
//! [updater]
//! enabled = true
//! channel = "stable"
//! mode = "prompt" # or "force-background", "install-on-quit"
//! public_keys = ["0123..."]
//! retain_previous_versions = 1
//!
//! [updater.signing]
//! macos = "required"
//! windows = "required"
//! linux = "optional"
//! ```

use serde::Deserialize;
use serde::Serialize;

use crate::CloudConfig;
use crate::ConfigError;
use crate::Platform;
use crate::is_public_key;
#[cfg(feature = "schema")]
use crate::schema;

/// Where the native auto-updater fetches its release feed and binary deltas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum UpdaterProvider {
	/// Hosted by LeptosKit Cloud under `/_leptoskit/updates/<org>/<project>/<env>`.
	Cloud,
	/// A custom or self-hosted update server (`updater.server`).
	Custom,
}

/// How the desktop auto-updater handles a discovered release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum UpdaterMode {
	/// Notify the app so the UI can show an update prompt ("Ready to update")
	/// and let the user choose when to restart. Mandatory releases still
	/// trigger background installation and restart.
	#[default]
	Prompt,
	/// Download in the background, verify signatures, atomically swap the app
	/// at runtime, and restart into the new version automatically.
	ForceBackground,
	/// Download and stage in the background, then swap the app cleanly when
	/// the user quits.
	InstallOnQuit,
}

/// Per-OS signature enforcement policy for native app updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum UpdaterSigningPolicy {
	/// Both the Ed25519 manifest/artifact signature and the OS-native code
	/// signature (`codesign` on macOS, Authenticode on Windows) are required.
	Required,
	/// Signatures are verified when present, but unsigned artifacts are
	/// permitted (the default for Linux).
	Optional,
}

/// Per-platform code-signing requirements for native desktop updates.
///
/// By default, macOS and Windows require signed updates while Linux treats
/// signatures as optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct UpdaterSigningConfig {
	/// Signing requirement for macOS updates. Defaults to `"required"`.
	pub macos: UpdaterSigningPolicy,
	/// Signing requirement for Windows updates. Defaults to `"required"`.
	pub windows: UpdaterSigningPolicy,
	/// Signing requirement for Linux updates. Defaults to `"optional"`.
	pub linux: UpdaterSigningPolicy,
	/// Optional 10-character Apple Team ID required on macOS `codesign`
	/// verification (falls back to `native.apple_team_id` when unset).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub apple_team_id: Option<String>,
	/// Optional Windows Authenticode publisher Subject CN substring required
	/// during signature verification.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub windows_publisher: Option<String>,
}

impl Default for UpdaterSigningConfig {
	fn default() -> Self {
		Self {
			macos: UpdaterSigningPolicy::Required,
			windows: UpdaterSigningPolicy::Required,
			linux: UpdaterSigningPolicy::Optional,
			apple_team_id: None,
			windows_publisher: None,
		}
	}
}

impl UpdaterSigningConfig {
	/// Returns the signing policy for a desktop platform, if applicable.
	#[must_use]
	pub const fn policy_for(&self, platform: Platform) -> Option<UpdaterSigningPolicy> {
		match platform {
			Platform::Macos => Some(self.macos),
			Platform::Windows => Some(self.windows),
			Platform::Linux => Some(self.linux),
			_ => None,
		}
	}
}

/// Native desktop automatic update settings (`[updater]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[allow(clippy::struct_excessive_bools)]
pub struct UpdaterConfig {
	/// Whether native desktop automatic updates are enabled.
	pub enabled: bool,
	/// Update feed provider (`"cloud"` or `"custom"`). When omitted, a
	/// non-empty `server` uses `"custom"`, and an empty `server` with `[cloud]`
	/// configured uses LeptosKit Cloud.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub provider: Option<UpdaterProvider>,
	/// Custom update feed base URL, or an override for the LeptosKit Cloud
	/// origin (for self-hosted clouds).
	pub server: String,
	/// LeptosKit Cloud environment serving updates when using Cloud hosting
	/// (defaults to `"production"`).
	pub environment: String,
	/// Allows plaintext HTTP for local development servers. Release builds
	/// always require HTTPS.
	pub allow_http: bool,
	/// Release channel to track (for example `"stable"`, `"beta"`, or
	/// `"nightly"`).
	pub channel: String,
	/// How updates are applied: prompt the user, force background runtime
	/// replacement + restart, or install on quit.
	pub mode: UpdaterMode,
	/// Seconds between automatic background update checks (`0` disables
	/// periodic polling).
	pub check_interval_secs: u64,
	/// Whether discovered updates begin downloading automatically in the
	/// background.
	pub auto_download: bool,
	/// Whether a staged update is applied automatically when the user quits
	/// the app.
	pub install_on_quit: bool,
	/// Whether `SemVer` prerelease builds (for example `2.0.0-beta.1`) are
	/// eligible on this track.
	pub allow_prerelease: bool,
	/// Hex-encoded Ed25519 public keys (64 hex chars each) trusted to sign
	/// update manifests and artifacts. List multiple keys during key rotation.
	#[cfg_attr(feature = "schema", schemars(schema_with = "schema::public_keys"))]
	pub public_keys: Vec<String>,
	/// Per-OS signing policy (macOS and Windows default to required; Linux
	/// defaults to optional).
	pub signing: UpdaterSigningConfig,
	/// Number of previous app backups retained on disk for automatic rollback
	/// before older versions are cleaned up.
	pub retain_previous_versions: usize,
	/// Maximum disk budget in MiB for downloaded archives, deltas, and backups
	/// before cleanup reclaims older versions.
	pub max_cache_mib: u64,
	/// Subdirectory inside the app's data directory where downloaded updates
	/// and backups are staged.
	pub staging_dir: String,
	/// Optional GitHub repository (`"owner/repo"`) whose GitHub Releases host
	/// desktop artifacts for zero-egress LeptosKit Cloud redirect forwarding.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub github_repo: Option<String>,
}

impl Default for UpdaterConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			provider: None,
			server: String::new(),
			environment: "production".to_owned(),
			allow_http: false,
			channel: "stable".to_owned(),
			mode: UpdaterMode::Prompt,
			check_interval_secs: 3600,
			auto_download: true,
			install_on_quit: true,
			allow_prerelease: false,
			public_keys: Vec::new(),
			signing: UpdaterSigningConfig::default(),
			retain_previous_versions: 1,
			max_cache_mib: 512,
			staging_dir: "updater".to_owned(),
			github_repo: None,
		}
	}
}

impl UpdaterConfig {
	/// Whether every field still holds its default value.
	#[must_use]
	pub fn is_default(&self) -> bool {
		self == &Self::default()
	}

	/// Resolves the effective provider given an optional `[cloud]` table.
	#[must_use]
	pub fn effective_provider(&self, cloud: Option<&CloudConfig>) -> UpdaterProvider {
		if let Some(provider) = self.provider {
			return provider;
		}

		if !self.server.trim().is_empty() {
			UpdaterProvider::Custom
		} else if cloud.is_some() {
			UpdaterProvider::Cloud
		} else {
			UpdaterProvider::Custom
		}
	}

	/// Validates `[updater]` settings, including public keys, provider/server
	/// presence, signing policy requirements, and cleanup bounds.
	///
	/// # Errors
	/// Returns [`ConfigError::InvalidUpdater`] when any setting cannot work as
	/// written.
	pub fn validate(
		&self,
		cloud: Option<&CloudConfig>,
		platforms: &[Platform],
	) -> Result<(), ConfigError> {
		self.validate_keys_and_signing()?;
		self.validate_channel_and_limits()?;

		if !self.enabled {
			return Ok(());
		}

		self.validate_provider(cloud)?;
		self.validate_required_keys(platforms)?;

		Ok(())
	}

	fn validate_keys_and_signing(&self) -> Result<(), ConfigError> {
		if let Some(key) = self.public_keys.iter().find(|k| !is_public_key(k)) {
			return Err(ConfigError::InvalidUpdater(format!(
				"invalid updater.public_keys entry `{key}`: expected 64 hex characters"
			)));
		}

		if let Some(team) = &self.signing.apple_team_id
			&& !is_valid_apple_team_id(team)
		{
			return Err(ConfigError::InvalidUpdater(format!(
				"invalid updater.signing.apple_team_id `{team}`: expected 10 uppercase letters or \
				 digits"
			)));
		}

		Ok(())
	}

	fn validate_channel_and_limits(&self) -> Result<(), ConfigError> {
		if !is_valid_channel(&self.channel) {
			return Err(ConfigError::InvalidUpdater(format!(
				"invalid updater.channel `{}`: use letters, digits, `-`, `_`, or `.`",
				self.channel
			)));
		}

		if !is_valid_relative_dir(&self.staging_dir) {
			return Err(ConfigError::InvalidUpdater(format!(
				"invalid updater.staging_dir `{}`: must be a relative directory name",
				self.staging_dir
			)));
		}

		if self.max_cache_mib == 0 {
			return Err(ConfigError::InvalidUpdater(
				"updater.max_cache_mib must be at least 1 MiB".to_owned(),
			));
		}

		if let Some(repo) = &self.github_repo
			&& !is_valid_github_repo(repo)
		{
			return Err(ConfigError::InvalidUpdater(format!(
				"invalid updater.github_repo `{repo}`: expected `owner/repo`"
			)));
		}

		Ok(())
	}

	fn validate_provider(&self, cloud: Option<&CloudConfig>) -> Result<(), ConfigError> {
		match self.effective_provider(cloud) {
			UpdaterProvider::Custom if self.server.trim().is_empty() => {
				Err(ConfigError::InvalidUpdater(
					"updater.enabled is true: set updater.server for a custom update server, or \
					 configure [cloud] to host updates on LeptosKit Cloud"
						.to_owned(),
				))
			}
			UpdaterProvider::Cloud if cloud.is_none() && self.server.trim().is_empty() => {
				Err(ConfigError::InvalidUpdater(
					"updater.provider = \"cloud\" requires a [cloud] table or updater.server"
						.to_owned(),
				))
			}
			UpdaterProvider::Cloud if self.environment.trim().is_empty() => Err(
				ConfigError::InvalidUpdater("updater.environment can't be empty".to_owned()),
			),
			UpdaterProvider::Custom | UpdaterProvider::Cloud => Ok(()),
		}
	}

	fn validate_required_keys(&self, platforms: &[Platform]) -> Result<(), ConfigError> {
		if self.requires_signing_keys(platforms) && self.public_keys.is_empty() {
			return Err(ConfigError::InvalidUpdater(
				"updater.public_keys is required when signing is \"required\" for an enabled \
				 desktop platform (macOS and Windows require signatures by default); generate a \
				 keypair with `leptoskit updater keygen`"
					.to_owned(),
			));
		}

		Ok(())
	}

	fn requires_signing_keys(&self, platforms: &[Platform]) -> bool {
		let desktop_platforms: Vec<Platform> = platforms
			.iter()
			.copied()
			.filter(|p| matches!(p, Platform::Macos | Platform::Windows | Platform::Linux))
			.collect();

		if desktop_platforms.is_empty() {
			return self.signing.macos == UpdaterSigningPolicy::Required
				|| self.signing.windows == UpdaterSigningPolicy::Required
				|| self.signing.linux == UpdaterSigningPolicy::Required;
		}

		desktop_platforms
			.iter()
			.any(|p| self.signing.policy_for(*p) == Some(UpdaterSigningPolicy::Required))
	}
}

fn is_valid_apple_team_id(team: &str) -> bool {
	team.len() == 10
		&& team
			.bytes()
			.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn is_valid_channel(channel: &str) -> bool {
	!channel.trim().is_empty()
		&& channel
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_valid_relative_dir(dir: &str) -> bool {
	!dir.trim().is_empty() && !dir.contains("..") && !dir.starts_with('/') && !dir.starts_with('\\')
}

fn is_valid_github_repo(repo: &str) -> bool {
	let mut parts = repo.split('/');
	let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
		return false;
	};
	let valid = |segment: &str| {
		!segment.is_empty()
			&& segment != "."
			&& segment != ".."
			&& segment
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
	};
	valid(owner) && valid(name)
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;
	use crate::CodePushActivation;
	use crate::LeptoskitConfig;

	#[test]
	fn signing_defaults_require_macos_and_windows_and_allow_unsigned_linux() {
		let signing = UpdaterSigningConfig::default();
		assert_eq!(signing.macos, UpdaterSigningPolicy::Required);
		assert_eq!(signing.windows, UpdaterSigningPolicy::Required);
		assert_eq!(signing.linux, UpdaterSigningPolicy::Optional);
	}

	#[test]
	fn cloud_backed_updater_works_without_custom_server() {
		let raw = format!(
			r#"
			[app]
			name = "desk"
			platforms = ["macos", "windows", "linux"]
			default_platform = "macos"

			[cloud]
			project = "desk"

			[updater]
			enabled = true
			mode = "force-background"
			public_keys = ["{}"]
			retain_previous_versions = 2
			"#,
			"a".repeat(64)
		);
		let config = LeptoskitConfig::from_toml(&raw, Path::new("/project")).unwrap();
		assert!(config.updater.enabled);
		assert_eq!(
			config.updater.effective_provider(config.cloud.as_ref()),
			UpdaterProvider::Cloud
		);
		assert_eq!(config.updater.mode, UpdaterMode::ForceBackground);
		assert_eq!(config.updater.retain_previous_versions, 2);
	}

	#[test]
	fn linux_only_updater_allows_unsigned_by_default_while_macos_requires_keys() {
		let linux_only = r#"
			[app]
			name = "desk"
			platforms = ["linux"]
			default_platform = "linux"

			[updater]
			enabled = true
			server = "https://updates.example.com"
		"#;
		let config = LeptoskitConfig::from_toml(linux_only, Path::new("/project")).unwrap();
		assert!(config.updater.public_keys.is_empty());

		let macos_unsigned = r#"
			[app]
			name = "desk"
			platforms = ["macos"]
			default_platform = "macos"

			[updater]
			enabled = true
			server = "https://updates.example.com"
		"#;
		let err = LeptoskitConfig::from_toml(macos_unsigned, Path::new("/project"))
			.unwrap_err()
			.to_string();
		assert!(err.contains("updater.public_keys"), "{err}");

		let windows_unsigned = r#"
			[app]
			name = "desk"
			platforms = ["windows"]
			default_platform = "windows"

			[updater]
			enabled = true
			server = "https://updates.example.com"
		"#;
		let err = LeptoskitConfig::from_toml(windows_unsigned, Path::new("/project"))
			.unwrap_err()
			.to_string();
		assert!(err.contains("updater.public_keys"), "{err}");
	}

	#[test]
	fn codepush_activation_and_retention_parse_cleanly() {
		let raw = format!(
			r#"
			[app]
			name = "desk"
			platforms = ["macos", "linux", "windows"]
			default_platform = "macos"

			[codepush]
			enabled = true
			server = "https://updates.example.com"
			public_keys = ["{}"]
			activation = "in-app"
			retain_previous_versions = 2
			"#,
			"b".repeat(64)
		);
		let config = LeptoskitConfig::from_toml(&raw, Path::new("/project")).unwrap();
		assert_eq!(config.codepush.activation, Some(CodePushActivation::InApp));
		assert_eq!(config.codepush.retain_previous_versions, Some(2));
	}

	#[test]
	fn rejects_invalid_updater_settings() {
		for bad in [
			"[updater]\nenabled = true\n",
			"[updater]\npublic_keys = ['not-hex']\n",
			"[updater]\nmax_cache_mib = 0\n",
			"[updater]\nstaging_dir = '../escape'\n",
			"[updater.signing]\napple_team_id = 'short'\n",
		] {
			assert!(
				LeptoskitConfig::from_toml(bad, Path::new("/project")).is_err(),
				"expected error for:\n{bad}"
			);
		}
	}
}
