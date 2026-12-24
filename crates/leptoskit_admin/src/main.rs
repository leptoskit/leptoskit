//! `leptoskit-admin`: the admin web app, with the deployment service and its
//! worker embedded, signed in through the main site.
//!
//! It is installed on its own, so `lk` carries no admin: `cargo install
//! leptoskit_admin`. `lk admin …` runs this binary when it is installed.

use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use anyhow::Result;
use clap::Parser;
use leptoskit_admin::Admin;
use leptoskit_admin::Environment;
use leptoskit_admin::MainSite;
use leptoskit_deploy_console::host;

/// The `lk` binary the deployment worker runs, when `--lk` isn't given.
/// `lk admin` sets it to itself.
const LK_ENV: &str = "LEPTOSKIT_CLI";

/// One admin web app for a leptoskit site: analytics, infrastructure, and
/// lessons, signed in through the site's own sign-in.
#[derive(Debug, Parser)]
#[command(name = "leptoskit-admin", version)]
struct Cli {
	#[command(subcommand)]
	command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
	/// Serves the admin for trusted repositories. People sign in on the main
	/// site; only accounts it gives an admin role get in.
	///
	/// Reads `LEPTOSKIT_ADMIN_CLIENT_SECRET` (the client secret the main site
	/// issued), `LEPTOSKIT_ADMIN_KEYS` (the admin's own session keys), and
	/// `LEPTOSKIT_CONTROL_KEY` (the deployment service's owner credential).
	/// For the Analytics area it reads `LEPTOSKIT_SERVICE_ANALYTICS_TOKEN`,
	/// the analytics service's token, the same one the main site's server
	/// has, and for the Messaging area `LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN`,
	/// the notifications service's.
	Serve(Box<Serve>),
}

#[derive(Debug, clap::Args)]
struct Serve {
	/// A repository whose `[infra]` the admin manages. Repeat for more.
	#[arg(long, required = true)]
	project: Vec<PathBuf>,
	/// Where the admin keeps its database and the deployment journal.
	#[arg(long)]
	data: Option<PathBuf>,
	#[arg(long, default_value = "127.0.0.1:4801")]
	bind: std::net::SocketAddr,
	/// The admin's public origin, such as `https://admin.notes.example`.
	#[arg(long, default_value = "http://127.0.0.1:4801")]
	url: String,
	/// The main site's origin, which is the issuer the admin signs in
	/// through.
	#[arg(long)]
	main_site: String,
	/// The client ID the main site issued to the admin.
	#[arg(long)]
	client_id: String,
	/// The main site's name, for "Continue with …". Defaults to
	/// `--app-name`.
	#[arg(long)]
	main_site_name: Option<String>,
	/// A role that lets an account in. Repeat to accept several.
	#[arg(long = "role", default_value = "admin")]
	roles: Vec<String>,
	/// Asks the main site for the `operate` scope, which the Users area
	/// needs to look people up and act on their accounts. Register the
	/// admin with it at the main site first: one that didn't refuses the
	/// sign-in.
	#[arg(long)]
	operate: bool,
	/// Which deployment this admin watches.
	#[arg(long, default_value = "production")]
	environment: Environment,
	/// The app's name, shown in the top bar.
	#[arg(long, default_value = "LeptosKit")]
	app_name: String,
	/// Where the main site's analytics service answers, such as
	/// `http://10.0.0.2:4800`: the address the admin can reach, not
	/// necessarily the public one. Defaults to
	/// `LEPTOSKIT_SERVICE_ANALYTICS_URL`; without either, the Analytics
	/// area explains how to connect.
	#[arg(long)]
	analytics_url: Option<String>,
	/// Where the main site's notifications service answers, such as
	/// `http://10.0.0.2:3120`: the address the admin can reach, not
	/// necessarily the public one. Defaults to
	/// `LEPTOSKIT_SERVICE_NOTIFICATIONS_URL`; without either, the
	/// Notifications page explains how to connect.
	#[arg(long)]
	notifications_url: Option<String>,
	/// The admin pages' browser half: the directory `leptoskit build
	/// --release --platform web` wrote in `crates/leptoskit_admin_pages`.
	/// Defaults to `LEPTOSKIT_ADMIN_CLIENT_DIR`, then to the client built
	/// into a `leptoskit-admin` installed from crates.io. Without any, the
	/// pages render but don't respond to presses.
	#[arg(long)]
	client_dir: Option<PathBuf>,
	/// The `lk` the deployment worker runs for each operation. Defaults to
	/// `LEPTOSKIT_CLI`, which `lk admin` sets to itself, then `lk` on the
	/// `PATH`.
	#[arg(long)]
	lk: Option<PathBuf>,
}

fn main() -> Result<()> {
	match Cli::parse().command {
		Command::Serve(serve) => run(*serve),
	}
}

fn run(serve: Serve) -> Result<()> {
	let Serve {
		project,
		data,
		bind,
		url,
		main_site,
		client_id,
		main_site_name,
		roles,
		operate,
		environment,
		app_name,
		analytics_url,
		notifications_url,
		client_dir,
		lk,
	} = serve;
	let lk = lk_binary(lk)?;
	let secret = std::env::var("LEPTOSKIT_ADMIN_CLIENT_SECRET").context(
		"set LEPTOSKIT_ADMIN_CLIENT_SECRET to the client secret the main site issued to the admin",
	)?;
	let keys = leptoskit_auth::Keys::from_env("LEPTOSKIT_ADMIN_KEYS")?;
	let data = host::data_directory(data)?;
	let lock = host::directory_lock(&data)?;
	let service = host::open_service(&data, project, &url)?;
	let mut site = MainSite::new(main_site, client_id, secret).operate(operate);

	if let Some(name) = main_site_name {
		site = site.name(name);
	}

	let analytics = match configured(analytics_url, "LEPTOSKIT_SERVICE_ANALYTICS_URL") {
		Some(url) => Some(leptoskit_admin::AnalyticsService::new(
			url,
			std::env::var("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN").context(
				"set LEPTOSKIT_SERVICE_ANALYTICS_TOKEN to the analytics service's token, the \
					 one the main site's server uses",
			)?,
		)),
		None => None,
	};

	let notifications = match configured(notifications_url, "LEPTOSKIT_SERVICE_NOTIFICATIONS_URL") {
		Some(url) => Some(leptoskit_admin::NotificationsService::new(
			url,
			std::env::var("LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN").context(
				"set LEPTOSKIT_SERVICE_NOTIFICATIONS_TOKEN to the notifications service's \
					 token, the one the main site's server uses",
			)?,
		)),
		None => None,
	};

	let client_dir = client_dir.or_else(|| {
		std::env::var_os("LEPTOSKIT_ADMIN_CLIENT_DIR")
			.filter(|directory| !directory.is_empty())
			.map(PathBuf::from)
	});
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.worker_threads(4)
		.enable_all()
		.build()?;
	runtime.block_on(async {
		let admin = Admin::builder(app_name)
			.origin(&url)
			.main_site(site)
			.roles(roles)
			.environment(environment)
			.keys(keys)
			.data_dir(data.join("admin"))
			.control(service.clone());
		let admin = match client_dir {
			Some(directory) => admin.client_dir(directory),
			None if leptoskit_admin::has_embedded_client() => admin.embedded_client(),
			None => {
				eprintln!(
					"This leptoskit-admin has no pages' client built in, so the pages render but 					 don't respond to presses. Pass --client-dir, or install it from crates.io."
				);
				admin
			}
		};
		let admin = match analytics {
			Some(analytics) => admin.analytics(analytics),
			None => admin,
		};
		let admin = match notifications {
			Some(notifications) => admin.notifications(notifications),
			None => admin,
		}
		.build()
		.await?;
		let mut worker = service.worker(Arc::new(host::CommandRunner::new(
			data,
			lk,
			service.clone(),
		)))?;
		let listener = tokio::net::TcpListener::bind(bind).await?;
		println!("LeptosKit admin: {url}{}", leptoskit_admin::BASE);
		let result = tokio::select! {
			result = leptoskit_axum::serve_listener(listener, admin.router()) => result,
			_ = &mut worker => anyhow::bail!(
				"deployment worker stopped; restart the admin and reconcile interrupted operations"
			),
		};

		worker.abort();
		let _ = worker.await;
		result?;
		Ok::<_, anyhow::Error>(())
	})?;
	drop(lock);
	Ok(())
}

/// A service's address from its flag, else from `variable`, unless blank.
fn configured(flag: Option<String>, variable: &str) -> Option<String> {
	flag.or_else(|| std::env::var(variable).ok())
		.filter(|url| !url.trim().is_empty())
}

/// The `lk` the worker runs: `--lk`, else `LEPTOSKIT_CLI`, else `lk` on the
/// `PATH`. Checked now, so a missing `lk` fails at start rather than at the
/// first deployment.
fn lk_binary(flag: Option<PathBuf>) -> Result<PathBuf> {
	let named = flag.or_else(|| {
		std::env::var_os(LK_ENV)
			.filter(|path| !path.is_empty())
			.map(PathBuf::from)
	});

	if let Some(path) = named {
		anyhow::ensure!(
			path.is_file(),
			"`{}` isn't a file; pass --lk or set {LK_ENV} to the `lk` binary",
			path.display()
		);

		return Ok(path);
	}

	on_path(OsStr::new("lk"), std::env::var_os("PATH").as_deref()).context(
		"the deployment worker runs `lk`, which isn't on the PATH; install it with `cargo install \
		 leptoskit_cli`, or pass --lk",
	)
}

/// The first `program` in the directories of `path`, a `PATH` value.
fn on_path(program: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
	let name = Path::new(program).with_extension(std::env::consts::EXE_EXTENSION);

	std::env::split_paths(path?)
		.map(|directory| directory.join(&name))
		.find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
	use std::ffi::OsStr;

	use clap::Parser as _;

	use super::Cli;
	use super::Command;
	use super::Serve;
	use super::on_path;

	fn serve(extra: &[&str]) -> Serve {
		let mut arguments = vec![
			"leptoskit-admin",
			"serve",
			"--project",
			"notes",
			"--main-site",
			"https://notes.example",
			"--client-id",
			"admin",
		];
		arguments.extend_from_slice(extra);
		let Command::Serve(serve) = Cli::try_parse_from(arguments).unwrap().command;
		*serve
	}

	#[test]
	fn the_command_line_is_well_formed() {
		<Cli as clap::CommandFactory>::command().debug_assert();
	}

	#[test]
	fn serve_takes_the_notifications_services_address() {
		let Serve {
			notifications_url, ..
		} = serve(&["--notifications-url", "http://10.0.0.2:3120"]);
		assert_eq!(notifications_url.as_deref(), Some("http://10.0.0.2:3120"));

		let Serve {
			notifications_url, ..
		} = serve(&[]);
		assert_eq!(notifications_url, None, "the environment fills it in later");
	}

	#[test]
	fn serve_takes_the_lk_the_worker_runs() {
		let Serve { lk, .. } = serve(&["--lk", "/opt/leptoskit/lk"]);
		assert_eq!(
			lk.as_deref(),
			Some(std::path::Path::new("/opt/leptoskit/lk"))
		);
	}

	#[test]
	fn lk_is_found_on_the_path() {
		let empty = tempfile::tempdir().unwrap();
		let installed = tempfile::tempdir().unwrap();
		let lk = installed
			.path()
			.join("lk")
			.with_extension(std::env::consts::EXE_EXTENSION);
		std::fs::write(&lk, "").unwrap();
		let path = std::env::join_paths([empty.path(), installed.path()]).unwrap();

		assert_eq!(on_path(OsStr::new("lk"), Some(&path)), Some(lk));
		assert_eq!(
			on_path(OsStr::new("lk"), Some(empty.path().as_os_str())),
			None
		);
		assert_eq!(on_path(OsStr::new("lk"), None), None);
	}
}
