//! Native release identity comes exclusively from the shipped host.

use semver::Version;
use serde::Deserialize;
use serde::Serialize;

use super::RuntimeContract;
use super::UpdateConfiguration;
use super::activation;
use crate::BundleManifest;
use crate::CodePushError;
use crate::capability::ContractCompatibility;
use crate::hash_bytes;

/// Whether strict code push supports this exact platform and distribution.
/// This local restriction does not grant permission to distribute code.
///
/// Mobile store distributions (`ios`/`app-store`, `android`/`play`) and
/// desktop store distributions (`macos`/`mac-app-store`, `windows`/`microsoft-store`)
/// remain disallowed; internal and direct distributions are supported across
/// iOS (internal), Android, macOS, Linux, and Windows.
pub fn native_distribution_allowed(platform: &str, distribution: &str) -> bool {
	matches!(
		(platform, distribution),
		(
			"android" | "macos" | "linux" | "windows",
			"internal" | "direct"
		) | ("ios", "internal")
	)
}

/// Inputs pinned alongside the shipped host's app id and runtime descriptor.
/// The native build counter never participates in guest build ordering.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeTrack {
	/// Stable application identifier, independent of the registry app name.
	pub package_id: String,
	/// `internal` on iOS, or `internal` / `direct` on Android, macOS, Linux,
	/// and Windows.
	pub distribution: String,
	/// Human-readable channel, before deriving the signed channel.
	pub logical_channel: String,
	/// Version of the native build, also the minimum compatible guest version.
	pub native_version: Version,
	/// Native build counter (`CFBundleVersion` or `versionCode`).
	pub native_build: u64,
}

impl NativeTrack {
	pub(crate) fn is_channel(channel: &str) -> bool {
		channel.strip_prefix("native-v1-").is_some_and(|digest| {
			digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
		})
	}

	/// Derives the signed channel from the trusted native build. A JSON tuple
	/// preserves field boundaries even for names containing delimiters.
	pub fn channel(&self, app: &str, runtime: &RuntimeContract) -> Result<String, CodePushError> {
		runtime.validate_host()?;
		let host = runtime
			.host
			.as_ref()
			.ok_or_else(|| activation("native tracks require a versioned host descriptor"))?;

		if !native_distribution_allowed(&host.platform, &self.distribution) {
			return Err(activation(
				"strict code push supports only internal iOS and internal or direct Android, \
				 macOS, Linux, and Windows distributions",
			));
		}

		if self.native_build == 0
			|| [app, &self.package_id, &self.logical_channel, &runtime.shell]
				.iter()
				.any(|name| name.trim().is_empty())
		{
			return Err(activation(
				"native tracks require a positive build and nonempty app, package id, channel and shell",
			));
		}
		// The descriptor digest canonicalizes capabilities, plugin grants and
		// options, and includes the target flavor and ABI/bridge protocols.
		let lineage = hash_bytes(&serde_json::to_vec(&(
			"leptoskit.native-runtime.v1",
			runtime.format_version,
			&runtime.shell,
			host.digest(),
		))?);

		let digest = hash_bytes(&serde_json::to_vec(&(
			"leptoskit.native-track.v1",
			app,
			&self.package_id,
			&host.platform,
			&self.distribution,
			&self.logical_channel,
			&self.native_version,
			self.native_build,
			lineage,
		))?);
		Ok(format!("native-v1-{digest}"))
	}

	/// Checks an archived or installed store configuration against its channel.
	pub fn verify_pin(&self, config: &UpdateConfiguration) -> Result<(), CodePushError> {
		if self.channel(&config.app, &config.runtime)? != config.channel {
			return Err(activation("native track does not match the pinned channel"));
		}

		Ok(())
	}

	/// A guest may advance within the native major, starting at its baseline.
	pub fn verify_version(&self, version: &Version) -> Result<(), CodePushError> {
		if version.major != self.native_version.major
			|| version.cmp_precedence(&self.native_version).is_lt()
		{
			return Err(activation(format!(
				"guest version {version} is outside the native track starting at {}",
				self.native_version
			)));
		}
		Ok(())
	}
}

impl UpdateConfiguration {
	/// Checks the identity and version of a manifest against this host.
	/// The caller must also verify the publisher signature for downloads.
	pub fn verify_target(&self, manifest: &BundleManifest) -> Result<(), CodePushError> {
		manifest.verify_target(&self.app, &self.channel, self.track.as_ref())
	}

	/// Verifies guest requirements against this host. Only legacy channels
	/// accept guests that predate capability contracts.
	pub fn verify_guest(
		&self,
		guest: &RuntimeContract,
	) -> Result<ContractCompatibility, CodePushError> {
		let compatibility = guest.verify_guest(&self.runtime)?;

		if self.track.is_some() && compatibility == ContractCompatibility::Legacy {
			return Err(activation(
				"native tracks require versioned guest requirements",
			));
		}

		Ok(compatibility)
	}
}

impl BundleManifest {
	pub(crate) fn verify_target(
		&self,
		app: &str,
		channel: &str,
		track: Option<&NativeTrack>,
	) -> Result<(), CodePushError> {
		if self.app != app || self.channel != channel {
			return Err(CodePushError::WrongTarget {
				tracked: format!("{app}/{channel}"),
				offered: format!("{}/{}", self.app, self.channel),
			});
		}

		if let Some(track) = track {
			track.verify_version(&self.version)?;
		} else if NativeTrack::is_channel(channel) {
			return Err(activation("native channels require a pinned track"));
		}

		Ok(())
	}
}
