//! Hosting the deployment service: its private data directory and lock, the
//! repositories it manages, and the runner that carries out each operation by
//! running the `lk` binary in the repository.
//!
//! `lk console serve`, `lk console worker` and the admin's own binary all
//! host the service this way.

pub mod git;
mod runner;

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
#[cfg(unix)]
use anyhow::ensure;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::infra::InfraConfig;
use leptoskit_config::infra::InfraPlugins;
pub use runner::CommandRunner;

use crate::control::Project;
use crate::control::Service;
use crate::control::Store;

/// The binding the APM plugin's read key travels in, which the runner gives
/// the `lk` it runs.
const APM_READ_KEY: &str = "LEPTOSKIT_APM_READ_KEY";

/// The binding for the APM plugin's write key.
const APM_WRITE_KEY: &str = "LEPTOSKIT_APM_WRITE_KEY";

/// Opens the management store in `data`, registers each trusted repository,
/// and returns the control service. Reads the owner credential from
/// `LEPTOSKIT_CONTROL_KEY`.
pub fn open_service(data: &Path, projects: Vec<PathBuf>, url: &str) -> Result<Service> {
	let store = Store::open(&data.join("console.sqlite3"))?;

	for root in projects {
		let root = root
			.canonicalize()
			.context("registered repository does not exist")?;
		let config = LeptoskitConfig::load_from(&root)?;
		let infra = config
			.infra
			.and_then(InfraConfig::into_managed)
			.context("registration requires the managed application infrastructure preset")?;
		store.register(&Project {
			environment: registered_environment(&infra.plugins),
			id: infra.name,
			root,
			revision: 0,
		})?;
	}

	let key = std::env::var("LEPTOSKIT_CONTROL_KEY").map_err(|_| {
		anyhow::anyhow!(
			"set LEPTOSKIT_CONTROL_KEY to a random owner credential of at least 32 characters"
		)
	})?;
	Service::new(store, &key, url)
}

/// The deployment a managed repository registers as: the environment its
/// APM plugin reports, under the plugin's new or old table, or `production`.
pub fn registered_environment(plugins: &InfraPlugins) -> String {
	plugins
		.apm()
		.map_or_else(|| "production".into(), |apm| apm.environment.clone())
}

/// The service's data directory: `explicit` when given, otherwise
/// `~/.local/share/leptoskit/console`.
pub fn data_directory(explicit: Option<PathBuf>) -> Result<PathBuf> {
	if let Some(path) = explicit {
		return Ok(path);
	}

	Ok(
		PathBuf::from(std::env::var_os("HOME").context("set HOME or pass --data")?)
			.join(".local/share/leptoskit/console"),
	)
}

/// Creates the data directory at `path`, private to its owner, and takes
/// its lock, so only one process serves or maintains it at a time. The lock
/// is held until the returned file is dropped.
pub fn directory_lock(path: &Path) -> Result<std::fs::File> {
	#[cfg(unix)]
	let existed = path.exists();
	std::fs::create_dir_all(path)?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;

		if !existed {
			std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
		}

		ensure!(
			std::fs::metadata(path)?
				.permissions()
				.mode()
				.trailing_zeros()
				>= 6,
			"use a dedicated private management data directory"
		);
	}

	let file = std::fs::OpenOptions::new()
		.create(true)
		.truncate(false)
		.write(true)
		.open(path.join("service.lock"))?;
	fs4::FileExt::try_lock(&file)
		.context("the deployment service is running; stop it before offline maintenance")?;
	Ok(file)
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use leptoskit_config::infra::InfraApm;
	use leptoskit_config::infra::InfraPlugins;

	use super::data_directory;
	#[cfg(unix)]
	use super::directory_lock;
	use super::registered_environment;

	#[test]
	fn an_explicit_data_directory_is_used_verbatim() {
		let path = PathBuf::from("management/data");

		assert_eq!(data_directory(Some(path.clone())).unwrap(), path);
	}

	#[cfg(unix)]
	#[test]
	fn the_service_lock_is_private_and_exclusive() {
		use std::os::unix::fs::PermissionsExt as _;

		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("data");
		let first = directory_lock(&path).unwrap();

		assert_eq!(
			std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
			0o700
		);
		assert!(path.join("service.lock").exists());
		let second = directory_lock(&path).unwrap_err();
		assert!(
			second
				.to_string()
				.contains("the deployment service is running"),
			"unexpected error: {second}"
		);

		drop(first);
		assert!(directory_lock(&path).is_ok());

		let public = root.path().join("public");
		std::fs::create_dir(&public).unwrap();
		std::fs::set_permissions(&public, std::fs::Permissions::from_mode(0o755)).unwrap();
		let error = directory_lock(&public).unwrap_err();
		assert!(
			error
				.to_string()
				.contains("dedicated private management data directory"),
			"unexpected error: {error}"
		);
	}

	#[test]
	fn a_repository_registers_its_apm_environment_under_either_table() {
		let staging = InfraApm {
			environment: "staging".into(),
			..InfraApm::default()
		};

		assert_eq!(
			registered_environment(&InfraPlugins::default()),
			"production"
		);
		assert_eq!(
			registered_environment(&InfraPlugins {
				apm: Some(staging.clone()),
				..InfraPlugins::default()
			}),
			"staging"
		);
		assert_eq!(
			registered_environment(&InfraPlugins {
				analytics: Some(staging),
				..InfraPlugins::default()
			}),
			"staging",
			"the old table name still registers its environment"
		);
	}
}
