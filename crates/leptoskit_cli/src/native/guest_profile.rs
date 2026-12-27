//! Interpreted guests use optimized profiles independently of their native
//! host.
use leptoskit_config::LeptoskitConfig;

use crate::wasm;
use crate::wasm::CargoOptions;

/// Keeps guest optimization active when the surrounding host is a debug
/// build, and compiles release guests for speed.
///
/// A release build uses [`wasm::GUEST_PROFILE`] whatever `bundle.optimize`
/// says, because the interpreter runs size-optimized code far slower; the
/// `"smallest"` setting still shrinks web clients and native host libraries.
/// A debug build keeps cargo's `release` profile, so rebuilding the guest
/// stays quick. An explicit `bundle.cargo_profile` wins either way.
pub(super) fn select(config: &LeptoskitConfig, mut options: CargoOptions) -> CargoOptions {
	let release = options.release;
	options.release = true;

	match &config.bundle.cargo_profile {
		Some(profile) => options.with_profile(profile, Vec::new()),

		None if release => options.with_profile(wasm::GUEST_PROFILE, wasm::guest_profile_config()),
		None => options,
	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use leptoskit_config::Optimize;

	use super::*;

	fn arguments(config: &LeptoskitConfig, host_release: bool) -> Vec<String> {
		let options = select(
			config,
			CargoOptions {
				release: host_release,
				features: vec!["native".into()],
				..Default::default()
			},
		);
		let command = wasm::cargo_build_command(Path::new("."), "fixture", &options);
		command
			.get_args()
			.map(|argument| argument.to_str().unwrap().to_owned())
			.collect()
	}

	fn selects_profile(arguments: &[String], profile: &str) -> bool {
		arguments
			.windows(2)
			.any(|pair| pair == ["--profile", profile])
	}

	#[test]
	fn debug_host_still_builds_an_optimized_guest_with_its_native_feature() {
		let config = LeptoskitConfig::default();
		let baseline =
			wasm::cargo_build_command(Path::new("."), "fixture", &CargoOptions::default());
		assert!(!baseline.get_args().any(|argument| argument == "--release"));

		let arguments = arguments(&config, false);
		assert!(arguments.iter().any(|argument| argument == "--release"));
		assert!(
			arguments
				.windows(2)
				.any(|pair| pair == ["--features", "native"])
		);
		assert!(!arguments.iter().any(|argument| argument == "--profile"));

		assert_eq!(
			super::super::profile_directory(&config, true, false),
			"debug"
		);
	}

	#[test]
	fn release_guests_compile_for_speed_whatever_optimize_says() {
		let mut config = LeptoskitConfig::default();

		for optimize in [Optimize::Fast, Optimize::Smallest] {
			config.bundle.optimize = optimize;
			let arguments = arguments(&config, true);
			assert!(
				selects_profile(&arguments, wasm::GUEST_PROFILE),
				"{optimize}: {arguments:?}"
			);

			for setting in ["opt-level = 3", "lto = true", "codegen-units = 1"] {
				let entry = format!("profile.{}.{setting}", wasm::GUEST_PROFILE);
				assert!(
					arguments
						.windows(2)
						.any(|pair| pair[0] == "--config" && pair[1] == entry),
					"{optimize}: {entry} missing from {arguments:?}"
				);
			}

			assert!(
				!arguments
					.iter()
					.any(|argument| argument.contains("opt-level = \"z\"")),
				"{optimize}: {arguments:?}"
			);
		}

		config.bundle.optimize = Optimize::Smallest;
		assert!(!selects_profile(
			&arguments(&config, false),
			wasm::SMALLEST_PROFILE
		));
	}

	#[test]
	fn an_explicit_profile_applies_to_debug_and_release_native_builds() {
		let mut config = LeptoskitConfig::default();
		config.bundle.cargo_profile = Some("project-wasm".into());

		for host_release in [false, true] {
			let arguments = arguments(&config, host_release);
			assert!(selects_profile(&arguments, "project-wasm"));
			assert!(
				!arguments
					.iter()
					.any(|argument| argument.contains(wasm::GUEST_PROFILE))
			);
		}
	}
}
