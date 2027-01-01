//! `leptoskit dev`: watch, rebuild, and serve every platform, with short
//! feedback loops.
//!
//! By default it runs every platform `app.platforms` enables that this
//! machine can run: the web app, and each native app on this machine, in a
//! simulator or emulator, or on an attached device. `--platform` narrows that
//! to the platforms named. Every change rebuilds the web app and each native
//! guest, and the native apps swap their new guest in without being
//! reinstalled.
//!
//! With a `[db]` table, it also runs the development database (see
//! `db::dev_server`) and keeps it in step with the tables as they change.

pub(crate) mod guests;
pub mod hot_patch;
mod native;
pub(crate) mod progress;
mod session;
mod stop;

use std::collections::BTreeMap;

use std::net::IpAddr;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Instant;

use anyhow::Context;
use anyhow::Result;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::Platform;
use notify::RecursiveMode;
use notify::Watcher;

use self::progress::Progress;
pub(crate) use self::session::lan_address;
pub(crate) use self::session::qr_text;
use crate::budgets::Package;
use crate::budgets::Rebuild;
use crate::budgets::classify_edit;
use crate::budgets::dependency_names;
use crate::cli::REBUILD_DEBOUNCE;
use crate::server::LeptosEnv;
use crate::server::SiteEnv;
use crate::ui;
use crate::ui::BAD;
use crate::ui::BOLD;
use crate::ui::DIM;
use crate::ui::GOOD;

/// The output directory `leptoskit dev` builds into, relative to the root.
const DEV_OUT: &str = "dist";

/// Builds the terminal app as `leptoskit build --platform tui` does, then runs
/// it in this terminal until it exits.
fn terminal(config: &LeptoskitConfig, root: &Path) -> Result<()> {
	config.ensure_platform_enabled(Platform::Tui)?;
	crate::native::run(crate::native::NativeCommand::Build {
		target: crate::native::Target::Tui,
		release: false,
		options: crate::native::signing::ReleaseOptions::default(),
	})?;

	let application = crate::native::application(root, config, crate::native::Target::Tui);
	let status = Command::new(&application)
		.status()
		.with_context(|| format!("could not run {}", application.display()))?;
	anyhow::ensure!(status.success(), "the terminal app exited with {status}");
	Ok(())
}

/// Starts the studio beside the app when asked to, over the database `dev`
/// uses.
fn start_studio(
	studio: bool,
	database: Option<&crate::db::DevDatabase>,
) -> Result<Option<crate::db::StudioProcess>> {
	if !studio {
		return Ok(None);
	}

	database
		.context("--studio serves the database, and leptoskit.toml has no `[db]` table")?
		.studio()
		.map(Some)
}

/// Flags for a program that runs `leptoskit dev` as part of its own work, as
/// `leptoskit review` does. People don't need them, so help leaves them out.
#[derive(Clone, Debug, Default, clap::Args)]
pub struct Led {
	/// Report to a hub that already runs, instead of starting one. It can be
	/// a path, for a hub on the app's own origin.
	#[arg(long, value_name = "URL", hide = true, conflicts_with_all = ["no_devtools", "devtools_port"])]
	devtools_hub: Option<String>,
	/// Print each step as a line for the program that started this one.
	#[arg(long, hide = true)]
	progress: bool,
	/// Don't build guests for phones that no launched app runs, which take a
	/// build of their own.
	#[arg(long, hide = true)]
	no_phone_guests: bool,
}

/// Runs the dev loop: an initial build of every selected platform, then a
/// rebuild once changes settle after each change, including one made while
/// the initial build ran. `platforms` names the
/// platforms to run; empty means every enabled platform this machine can run.
/// `devices` narrows the mobile platforms to the simulators and devices named.
///
/// The terminal app needs this terminal to itself, so it runs alone: when it
/// is the one platform named, or when nothing is named and it is the app's
/// default platform.
#[derive(Debug, Clone, Copy)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each bool is an independent `dev` flag"
)]
pub struct Options<'a> {
	/// Open the web app after it starts.
	pub open: bool,
	/// Override the configured web port.
	pub port: Option<u16>,
	/// Requested platforms, or empty for enabled platforms.
	pub platforms: &'a [Platform],
	/// Devices to run native apps on.
	pub devices: &'a [String],
	/// Show the windows of mobile devices started by this run.
	pub headful: bool,
	/// Android runtime override for local launches.
	pub android_runtime: Option<leptoskit_testing::control::apksim::Runtime>,
	/// Disable the developer tools hub.
	pub no_devtools: bool,
	/// Override the developer tools port.
	pub devtools_port: Option<u16>,
	/// What the program that started this one asks for.
	pub led: &'a Led,
	/// Serve the database studio beside the app.
	pub studio: bool,
	/// Serve the compiled guests on every network interface, so a phone on
	/// the same network can load the app; the printed link then carries the
	/// run's token. Loopback only otherwise.
	pub expose_guests: bool,
	/// Browser used by the extension platform.
	pub browser: crate::extension::browser::ExtensionBrowser,
}

/// Starts the selected platforms and watches the app for changes.
/// # Errors
/// When a selected platform cannot start or the initial build fails.
pub fn run(options: Options<'_>) -> Result<()> {
	let Options {
		open,
		port,
		platforms,
		devices,
		headful,
		android_runtime,
		no_devtools,
		devtools_port,
		led,
		studio,
		expose_guests,
		browser,
	} = options;

	if led.progress {
		progress::turn_on();
	}

	let (config, root) = LeptoskitConfig::load()?;
	config.ensure_application_root()?;

	if terminal_only(&config, &root, platforms, open, port, devices, studio)? {
		return Ok(());
	}

	let mut tools = native::Tools::from_environment();
	tools.extension_browser = browser;
	tools.headful = headful;
	tools.android_runtime = android_runtime;
	tools.play_services = config.native.android.push;
	let selection = native::select(&config, platforms, &tools)?;
	report_skipped(&selection);
	anyhow::ensure!(
		selection.web || selection.extension || !selection.native.is_empty(),
		"this machine can run none of the platforms in app.platforms"
	);

	if selection.web {
		serve_address(&config, port)?;
	}

	// Held for the whole loop: dropping the runtime would stop the servers.
	let runtime = tokio::runtime::Runtime::new().context("could not start the async runtime")?;
	let database = start_database(&config, &root)?;

	develop(
		database,
		|database| {
			let watching = watch(&config, &root, &runtime, database.as_ref())?;
			// The first build can take minutes. Say the watcher is already
			// running before that build starts, so an edit during it is
			// visibly queued instead of looking ignored.
			say_watching(&root);
			Ok(watching)
		},
		|database| {
			Started::start(Start {
				config: &config,
				root: &root,
				port,
				devices,
				tools,
				selection: &selection,
				runtime: &runtime,
				no_devtools,
				devtools_port,
				led,
				studio,
				expose_guests,
				database,
			})
		},
		|started, watching| {
			open_started(open, started.web.as_ref());
			rebuild(started, watching);
		},
	)
}

/// Starts watching before anything builds, then starts the platforms, then
/// rebuilds on every change. An edit made while the first build runs, which
/// takes minutes on a fresh checkout, waits in the watcher's queue and
/// rebuilds as soon as the platforms are up. Watching only afterwards lost
/// it unless the platform's watcher happened to report it late, which
/// inotify never does, leaving the server on the code from before the edit
/// until the next one. The database, which the watcher follows, starts
/// first.
fn develop<D, W, S>(
	database: D,
	watch: impl FnOnce(&D) -> Result<W>,
	start: impl FnOnce(D) -> Result<S>,
	rebuild: impl FnOnce(S, &W),
) -> Result<()> {
	let watching = watch(&database)?;

	let started = match start(database) {
		Ok(started) => started,
		// Asked to stop while starting: the build it stopped failed, and
		// nothing after it started.
		Err(_) if stop::requested() => return Ok(()),
		Err(error) => return Err(error),
	};

	rebuild(started, &watching);
	Ok(())
}

/// Fails once `dev` was asked to stop, so startup builds nothing more.
fn starting() -> Result<()> {
	anyhow::ensure!(!stop::requested(), "asked to stop while starting");
	Ok(())
}

/// Says the watcher is running. Printed when it starts, before the first
/// build, which is the long part of `dev`.
fn say_watching(root: &Path) {
	anstream::println!(
		"{DIM}watching{DIM:#} {} {DIM}for changes{DIM:#}",
		root.display()
	);
	// Piped logs are block-buffered. CI reads this line as soon as it is
	// printed, which is before the first build finishes.
	let _ = std::io::Write::flush(&mut std::io::stdout());
}

/// Opens the web app when asked to, after the server is up.
fn open_started(open: bool, web: Option<&Web>) {
	if let Some(web) = web
		&& open
		&& let Err(error) = open_browser(&web.url())
	{
		ui::warning(format_args!("could not open the browser: {error:#}"));
	}
}

fn terminal_only(
	config: &LeptoskitConfig,
	root: &Path,
	platforms: &[Platform],
	open: bool,
	port: Option<u16>,
	devices: &[String],
	studio: bool,
) -> Result<bool> {
	let terminal_only = match platforms {
		[] => config.app.default_platform == Platform::Tui,
		platforms => platforms.iter().all(|platform| *platform == Platform::Tui),
	};

	if !terminal_only {
		return Ok(false);
	}

	anyhow::ensure!(
		!open && port.is_none() && devices.is_empty() && !studio,
		"--open, --port, --device, and --studio serve other platforms; the terminal app runs in \
		 this terminal alone"
	);
	terminal(config, root)?;
	Ok(true)
}

fn report_skipped(selection: &native::Selection) {
	for (platform, reason) in &selection.skipped {
		ui::tagged(platform, format_args!("{DIM}skipped: {reason}{DIM:#}"));
	}
}

struct Started {
	web: Option<Web>,
	/// The studio over the development database, stopped before it.
	_studio: Option<crate::db::StudioProcess>,
	/// The development database, stopped after the server that uses it.
	database: Option<crate::db::DevDatabase>,
	extension: Option<crate::extension::dev::ExtensionDev>,
	native: Option<native::NativeDev>,
	_devtools: Option<crate::devtools::Hub>,
}

struct Start<'a> {
	config: &'a LeptoskitConfig,
	root: &'a Path,
	port: Option<u16>,
	devices: &'a [String],
	tools: native::Tools,
	selection: &'a native::Selection,
	runtime: &'a tokio::runtime::Runtime,
	no_devtools: bool,
	devtools_port: Option<u16>,
	led: &'a Led,
	studio: bool,
	/// Serve the guests on every network interface, not loopback only.
	expose_guests: bool,
	/// The development database, started before the watcher, which follows
	/// its tables.
	database: Option<crate::db::DevDatabase>,
}

impl Started {
	fn start(start: Start<'_>) -> Result<Self> {
		let Start {
			config,
			root,
			port,
			devices,
			tools,
			selection,
			runtime,
			no_devtools,
			devtools_port,
			led,
			studio,
			expose_guests,
			database,
		} = start;
		let devtools = if let Some(hub) = &led.devtools_hub {
			crate::build::devtools::set_hub(hub);
			None
		} else if no_devtools {
			None
		} else {
			let hub = crate::devtools::start(
				root,
				runtime,
				devtools_port,
				port.unwrap_or(config.serve.port),
			)?;
			crate::build::devtools::set_hub(hub.url());
			Some(hub)
		};

		let studio = start_studio(studio, database.as_ref())?;
		starting()?;
		let web = selection
			.web
			.then(|| Web::start(config, root, port, runtime, database.as_ref()))
			.transpose()?;

		if let Some(web) = &web {
			progress::say(&Progress::Web {
				address: web.address,
			});
			progress::say(&Progress::Ready);
		}

		starting()?;
		let extension = selection
			.extension
			.then(|| {
				crate::extension::dev::ExtensionDev::start(root, runtime, tools.extension_browser)
			})
			.transpose()?;
		let phones = [Platform::Android, Platform::Ios]
			.into_iter()
			.filter(|platform| !led.no_phone_guests && config.app.platforms.contains(platform))
			.collect::<Vec<_>>();
		let native = if selection.native.is_empty() && phones.is_empty() {
			None
		} else {
			starting()?;
			let mut native = native::NativeDev::start(
				root,
				config,
				&selection.native,
				devices,
				tools,
				runtime,
				expose_guests,
			)?;

			for &platform in &phones {
				if native.serves(platform) {
					continue;
				}

				starting()?;

				if let Err(error) = native.publish_phone_guest(config, platform) {
					starting()?;
					ui::tagged(
						platform,
						format_args!("the phone guest was not published: {error:#}"),
					);
				}
			}

			session::print_session(native.port(), native.token(), expose_guests);
			progress::say(&Progress::Guests {
				port: native.port(),
				token: native.token().to_owned(),
				platforms: phones
					.iter()
					.filter(|platform| native.serves(**platform))
					.map(ToString::to_string)
					.collect(),
			});
			anyhow::ensure!(
				web.is_some() || extension.is_some() || !native.is_empty(),
				"no platform started"
			);
			(!native.is_empty()).then_some(native)
		};

		if web.is_none() {
			progress::say(&Progress::Ready);
		}

		Ok(Self {
			web,
			_studio: studio,
			database,
			extension,
			native,
			_devtools: devtools,
		})
	}
}

fn watch(
	config: &LeptoskitConfig,
	root: &Path,
	runtime: &tokio::runtime::Runtime,
	database: Option<&crate::db::DevDatabase>,
) -> Result<Watching> {
	let (events_tx, events_rx) = mpsc::channel::<Wake>();
	let wake = events_tx.clone();
	runtime.spawn(async move {
		leptoskit_axum::shutdown_signal().await;
		stop::request();
		let _ = wake.send(Wake::Stop);
	});

	let (mut watcher, heard, scope) = start_watcher(config, root, events_tx, database)?;
	watch_roots(&mut watcher, &scope)?;
	heard.branch.watch(&mut watcher)?;

	Ok(Watching {
		_watcher: watcher,
		events: events_rx,
		heard,
	})
}

/// The running watcher, and what it has heard since the last rebuild.
struct Watching {
	/// Held for the whole loop: dropping it stops the watching.
	_watcher: notify::RecommendedWatcher,
	events: mpsc::Receiver<Wake>,
	heard: Heard,
}

/// What the watcher notes for the next rebuild, beyond that something changed.
#[derive(Clone)]
struct Heard {
	config_changed: Arc<AtomicBool>,
	tables_changed: Arc<AtomicBool>,
	branch: BranchWatch,
	paths: Arc<Mutex<Vec<PathBuf>>>,
}

impl Heard {
	#[cfg(test)]
	fn new(database: bool, root: &Path) -> Self {
		Self {
			config_changed: Arc::new(AtomicBool::new(false)),
			tables_changed: Arc::new(AtomicBool::new(false)),
			branch: BranchWatch::new(database, root),
			paths: Arc::new(Mutex::new(Vec::new())),
		}
	}

	/// Records a filesystem event and says whether it should wake the dev loop.
	fn record(
		&self,
		event: &notify::Event,
		filter: &WatchFilter,
		config: &Path,
		tables_dir: Option<&Path>,
	) -> bool {
		// Linux reports reads and opens too. Builds read these same inputs,
		// so treating access as an edit would rebuild forever.
		if event.kind.is_access() {
			return false;
		}

		if self.branch.heard(event) {
			return true;
		}

		if !event.paths.iter().any(|path| filter.is_relevant(path)) {
			return false;
		}

		if event.paths.iter().any(|path| path == config) {
			self.config_changed.store(true, Ordering::Relaxed);
		}

		if let Some(dir) = tables_dir
			&& event
				.paths
				.iter()
				.any(|path| path.starts_with(dir) && filter.is_relevant(path))
		{
			self.tables_changed.store(true, Ordering::Relaxed);
		}

		if let Ok(mut paths) = self.paths.lock() {
			paths.extend(
				event
					.paths
					.iter()
					.filter(|path| filter.is_relevant(path))
					.cloned(),
			);
		}

		true
	}

	fn take_paths(&self) -> Vec<PathBuf> {
		std::mem::take(
			&mut self
				.paths
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner),
		)
	}
}

/// The files the watcher covers.
struct Watched {
	metadata: crate::wasm::CargoMetadata,
	public: PathBuf,
	excluded: Vec<PathBuf>,
	config_file: PathBuf,
}

fn start_watcher(
	config: &LeptoskitConfig,
	root: &Path,
	events_tx: mpsc::Sender<Wake>,
	database: Option<&crate::db::DevDatabase>,
) -> Result<(notify::RecommendedWatcher, Heard, Watched)> {
	let metadata = crate::wasm::cargo_metadata(root)?;
	let out_dir = root.join(config.output_directory(DEV_OUT));
	let excluded = excluded_dirs(root, &metadata, &out_dir);
	let public = root.join(&config.build.inputs.public);
	let config_file = root.join(leptoskit_config::CONFIG_FILE);
	let config_changed = Arc::new(AtomicBool::new(false));
	// The package that declares the tables: a change there may change them.
	let tables_dir = database.and_then(|database| database.package_dir(&metadata));
	let tables_changed = Arc::new(AtomicBool::new(false));
	let branch = BranchWatch::new(database.is_some(), root);
	let paths = Arc::new(Mutex::new(Vec::new()));

	let filter = WatchFilter {
		public: resolve_event_path(&public),
		assets: vec![
			resolve_event_path(&root.join(&config.build.inputs.web)),
			resolve_event_path(&root.join(&config.build.inputs.assets)),
		],
		excluded: excluded.clone(),
		// Each build rewrites the generated modules when their inputs
		// changed; those writes must not trigger another build. Plugins
		// report theirs; the translations module is hardwired for now.
		generated: crate::build::generate_outputs(root, config)?
			.into_iter()
			.chain(config.l10n.as_ref().map(|l10n| root.join(&l10n.output)))
			.map(|generated| resolve_event_path(&generated))
			.collect(),
	};
	let watched_config = config_file.clone();
	let heard = Heard {
		config_changed,
		tables_changed,
		branch,
		paths,
	};
	let changes = heard.clone();
	let watcher =
		notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
			Ok(event)
				if changes.record(&event, &filter, &watched_config, tables_dir.as_deref()) =>
			{
				let _ = events_tx.send(Wake::Changed);
			}

			Ok(_) => {}
			Err(error) => ui::warning(format_args!("could not watch for changes: {error}")),
		})
		.context("could not start the file watcher")?;

	Ok((
		watcher,
		heard,
		Watched {
			metadata,
			public,
			excluded,
			config_file,
		},
	))
}

fn watch_roots(watcher: &mut notify::RecommendedWatcher, scope: &Watched) -> Result<()> {
	let mut recursive_roots = Vec::new();

	for package in &scope.metadata.packages {
		if let Some(dir) = package.manifest_path.parent() {
			watch_tree(watcher, dir, &scope.excluded, &mut recursive_roots)?;
		}
	}

	if scope.public.is_dir()
		&& !recursive_roots
			.iter()
			.any(|dir| scope.public.starts_with(dir))
	{
		watch_tree(
			watcher,
			&scope.public,
			&scope.excluded,
			&mut recursive_roots,
		)?;
	}

	for file in [
		scope.metadata.workspace_root.join("Cargo.toml"),
		scope.config_file.clone(),
	] {
		watcher
			.watch(&file, RecursiveMode::NonRecursive)
			.with_context(|| format!("could not watch {}", file.display()))?;
	}

	Ok(())
}

/// Rebuilds every platform after a debounced change. A config change warns
/// that the native apps themselves still need a restart, then reloads the
/// guests with the new configuration.
fn rebuild(mut started: Started, watching: &Watching) {
	let Watching { events, heard, .. } = watching;

	on_changes(events, || {
		let paths = heard.take_paths();
		progress::say(&Progress::Building);
		// Before the rebuild, so the server starts on the branch's database
		// and embeds a migration written now.
		follow_database(
			started.database.as_mut(),
			&heard.branch,
			&heard.tables_changed,
			started.web.as_mut(),
		);

		let mut result = Ok(());

		if let Some(web) = &mut started.web {
			result = web.rebuild(&paths);
		}

		progress::say(&match result {
			Ok(()) => Progress::Ready,
			Err(reason) => Progress::Failed { reason },
		});

		if let Some(extension) = &mut started.extension {
			extension.rebuild();
		}

		if let Some(native) = &started.native {
			reload_native(native, &heard.config_changed);
		}
	});
}

/// Calls `rebuild` once changes settle after each change, until `dev` is
/// asked to stop.
fn on_changes(events: &mpsc::Receiver<Wake>, mut rebuild: impl FnMut()) {
	while let Ok(Wake::Changed) = events.recv() {
		// Debounce: keep absorbing events until none arrives for a whole
		// window, so an editor's burst of writes triggers one rebuild.
		loop {
			match events.recv_timeout(REBUILD_DEBOUNCE) {
				Ok(Wake::Changed) => {}
				Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => return,
				Err(RecvTimeoutError::Timeout) => break,
			}
		}

		rebuild();
	}
}

fn reload_native(native: &native::NativeDev, config_changed: &AtomicBool) {
	if config_changed.swap(false, Ordering::Relaxed) {
		ui::warning(
			"leptoskit.toml changed: guests rebuild with it, but restart `leptoskit dev` to \
			 rebuild the native apps themselves",
		);
	}

	match LeptoskitConfig::load() {
		Ok((config, _)) => native.reload(&config),
		Err(error) => {
			ui::warning(format_args!("could not reload leptoskit.toml: {error:#}"));
		}
	}
}

/// Git's `HEAD`, which it rewrites when the project switches branch: each
/// branch may have its own database.
#[derive(Clone)]
struct BranchWatch {
	head: Option<PathBuf>,
	switched: Arc<AtomicBool>,
}

impl BranchWatch {
	/// Follows the project's branch, when it has a database.
	fn new(database: bool, root: &Path) -> Self {
		Self {
			head: database
				.then(|| crate::db::branches::head_file(root))
				.flatten(),
			switched: Arc::new(AtomicBool::new(false)),
		}
	}

	/// Notes an event about `HEAD`, and says whether it was one.
	fn heard(&self, event: &notify::Event) -> bool {
		let heard = self
			.head
			.as_ref()
			.is_some_and(|head| event.paths.contains(head));

		if heard {
			self.switched.store(true, Ordering::Relaxed);
		}

		heard
	}

	/// Watches `HEAD`'s directory, since git replaces the file rather than
	/// writing it.
	fn watch(&self, watcher: &mut impl Watcher) -> Result<()> {
		if let Some(directory) = self.head.as_ref().and_then(|head| head.parent()) {
			watcher
				.watch(directory, RecursiveMode::NonRecursive)
				.with_context(|| format!("could not watch {}", directory.display()))?;
		}

		Ok(())
	}
}

/// Keeps the database in step with the project: the branch's own database
/// after a switch, which the app server restarts on with the next rebuild,
/// and the tables after they change.
fn follow_database(
	database: Option<&mut crate::db::DevDatabase>,
	branch: &BranchWatch,
	tables_changed: &AtomicBool,
	mut web: Option<&mut Web>,
) {
	let Some(database) = database else {
		return;
	};

	if branch.switched.swap(false, Ordering::Relaxed) {
		// Postgres copies a database only while nothing is connected to
		// it, and the server is connected to the branch it's leaving.
		if let Some(web) = web.as_deref_mut() {
			web.stop_app_server();
		}

		match database.switch_branch() {
			Ok(Some(env)) => {
				if let Some(web) = web {
					web.env = env;
					web.database_url = database.app_database();
				}
			}
			Ok(None) => {}
			Err(error) => eprintln!("[db] couldn't switch to the branch's database: {error:#}"),
		}
	}

	if tables_changed.swap(false, Ordering::Relaxed) {
		database.tables_changed();
	}
}

/// What wakes the dev loop.
enum Wake {
	/// A watched file changed.
	Changed,
	/// Ctrl-C or `SIGTERM` asked `dev` to stop.
	Stop,
}

/// The web half of `leptoskit dev`: the build in `dist/` and its server.
///
/// An app with a server package runs its own server binary, with the
/// `LEPTOS_*` environment pointing at `dist/`, restarted after every
/// successful rebuild: server-rendered apps (`ssr`, `islands`) need it to
/// render, and client-rendered ones to answer their API. A client-rendered
/// app without a server gets leptoskit's static server over `dist/`.
struct Web {
	config: LeptoskitConfig,
	root: PathBuf,
	/// Where browsers reach the app: `serve.port`.
	address: SocketAddr,
	/// Where the app (its server, or the static server) listens: `address`,
	/// or an internal port when the services' proxy holds `address`.
	app_address: SocketAddr,
	/// Whether the app's own server serves the site, so it restarts after
	/// each rebuild.
	runs_app_server: bool,
	app_server: Option<Child>,
	/// Extra variables for the app server, such as the database's URL.
	env: Vec<(String, String)>,
	/// The app's development database, beside which services get theirs.
	database_url: Option<crate::services::run::AppDatabase>,
	/// The app's services, running beside it.
	services: DevServices,
	/// Workspace packages, for deciding which side an edit rebuilds.
	packages: Vec<Package>,
	/// Packages the wasm client links.
	client_packages: std::collections::BTreeSet<String>,
	/// Packages the server links.
	server_packages: std::collections::BTreeSet<String>,
	/// Directories copied without a compile.
	asset_dirs: Vec<PathBuf>,
	/// Last-seen contents of workspace `.rs` files for subsecond `.class(...)`
	/// literal hot-patching.
	source_snapshots: BTreeMap<PathBuf, String>,
	/// Monotonic hot-patch version counter.
	hot_patch_version: u64,
}

/// The services `leptoskit dev` runs, and what the app receives for them.
#[derive(Default)]
struct DevServices {
	/// Each service's token, kept across rebuilds.
	tokens: BTreeMap<String, String>,
	running: crate::services::run::Running,
	/// The variables the app receives for the services.
	app_env: Vec<(String, String)>,
}

fn serve_address(config: &LeptoskitConfig, port: Option<u16>) -> Result<SocketAddr> {
	let ip: IpAddr = config.serve.address.parse().with_context(|| {
		format!(
			"invalid serve.address `{}`: expected an IP address such as 127.0.0.1",
			config.serve.address
		)
	})?;
	Ok(SocketAddr::new(ip, port.unwrap_or(config.serve.port)))
}

impl Web {
	/// Binds the configured address, builds, and starts serving.
	fn start(
		config: &LeptoskitConfig,
		root: &Path,
		port: Option<u16>,
		runtime: &tokio::runtime::Runtime,
		database: Option<&crate::db::DevDatabase>,
	) -> Result<Self> {
		let address = serve_address(config, port)?;
		let ip = address.ip();
		let port = address.port();
		// Bind first, so a taken port fails before the initial build rather
		// than leaving a dev loop with no server behind it.
		let listener = std::net::TcpListener::bind(address)
			.with_context(|| format!("could not bind {address}"))?;
		let server_rendered =
			config.app.render.renders_on_server() && config.app.default_platform == Platform::Web;

		let output = crate::build::run_dev(Rebuild::Full)?;
		let (packages, client_packages, server_packages, asset_dirs) = edit_scope(config, root);
		crate::build::serve_plugins(config)?;
		// An app with a server package runs it, whatever its render mode: a
		// client-rendered app's server is where its API and sign-in live, and
		// it serves the built site itself. The app's server binds the port.
		let runs_app_server = server_rendered || output.server_binary.is_some();
		// Public services share the app's origin through a proxy on the
		// configured port, with the app behind it on an internal one.
		let routes = crate::services::proxy::Routes::of(&output.services);
		let app_address = if routes.is_empty() {
			address
		} else {
			free_address(ip)?
		};
		let listener = if runs_app_server && routes.is_empty() {
			drop(listener);
			None
		} else {
			listener
				.set_nonblocking(true)
				.context("could not configure the listener")?;
			Some(listener)
		};

		let source_roots: Vec<PathBuf> = packages.iter().map(|pkg| pkg.dir.join("src")).collect();
		let source_snapshots = hot_patch::seed_snapshots(&source_roots);

		let mut web = Self {
			config: config.clone(),
			root: root.to_path_buf(),
			address,
			app_address,
			runs_app_server,
			app_server: None,
			env: database.map_or_else(Vec::new, crate::db::DevDatabase::env),
			database_url: database.and_then(crate::db::DevDatabase::app_database),
			services: DevServices {
				tokens: crate::services::run::tokens(&output.services)?,
				..DevServices::default()
			},
			packages,
			client_packages,
			server_packages,
			asset_dirs,
			source_snapshots,
			hot_patch_version: 0,
		};
		web.start_services(&output.services)?;

		let adopt = |listener: std::net::TcpListener| {
			let _guard = runtime.enter();
			tokio::net::TcpListener::from_std(listener).context("could not adopt the listener")
		};

		let proxied = !routes.is_empty();

		if let Some(listener) = listener.as_ref().filter(|_| proxied) {
			let listener = listener
				.try_clone()
				.context("could not share the listener")?;
			let proxy = crate::services::proxy::router(routes, app_address);
			let listener = adopt(listener)?;
			runtime.spawn(async move {
				if let Err(error) = axum::serve(listener, proxy).await {
					ui::warning(format_args!("the services' proxy stopped: {error}"));
				}
			});
			ui::tagged(
				"services",
				format_args!("public paths proxied at {BOLD}{}{BOLD:#}", web.url()),
			);
		} else if let Some(listener) = listener {
			// No services to proxy, and no app server: leptoskit's static
			// server takes the configured port.
			serve_static(config, root, ip, port, adopt(listener)?, runtime);
			ui::tagged(
				"web",
				format_args!(
					"serving {} at {BOLD}{}{BOLD:#}",
					root.join(config.output_directory(DEV_OUT)).display(),
					web.url()
				),
			);
		}

		if runs_app_server {
			web.app_server = Some(start_app_server(
				config,
				&output,
				app_address,
				&web.app_env(),
			)?);
			ui::tagged(
				"web",
				format_args!("app server at {BOLD}{}{BOLD:#}", web.url()),
			);
		} else if app_address != address {
			let listener = std::net::TcpListener::bind(app_address)
				.with_context(|| format!("could not bind {app_address}"))?;
			listener
				.set_nonblocking(true)
				.context("could not configure the listener")?;
			serve_static(
				config,
				root,
				ip,
				app_address.port(),
				adopt(listener)?,
				runtime,
			);
			ui::tagged(
				"web",
				format_args!(
					"serving {} at {BOLD}{}{BOLD:#}",
					root.join(config.output_directory(DEV_OUT)).display(),
					web.url()
				),
			);
		}

		Ok(web)
	}

	/// The app server's variables: the database's and the services'.
	fn app_env(&self) -> Vec<(String, String)> {
		self.env
			.iter()
			.chain(&self.services.app_env)
			.cloned()
			.collect()
	}

	/// Starts the services a build made, each ready before the next, with
	/// the tokens this session made for them.
	fn start_services(&mut self, built: &[crate::services::BuiltService]) -> Result<()> {
		if built.is_empty() {
			return Ok(());
		}

		// A service added since the session started gets a token too.
		for (name, token) in crate::services::run::tokens(built)? {
			self.services.tokens.entry(name).or_insert(token);
		}

		let session = crate::services::run::Session {
			config: &self.config,
			root: &self.root,
			public_origin: self.url(),
			app_url: format!("http://{}", self.app_address),
			app_database: self.database_url.clone(),
			tokens: &self.services.tokens,
		};
		let prepared = crate::services::run::prepare(built, &session)?;
		self.services.running = crate::services::run::start(
			&prepared,
			&[(crate::services::env::DRAIN_MS.to_owned(), "0".to_owned())],
			crate::server::DEV_STOP_GRACE,
		)?;
		self.services.app_env = prepared.app_env;
		crate::crashes::note_services(&self.root, &self.services.app_env)
	}

	fn url(&self) -> String {
		format!("http://{}", self.address)
	}

	/// Stops the app server, if it's running, until the next rebuild.
	fn stop_app_server(&mut self) {
		if let Some(mut child) = self.app_server.take() {
			stop(&mut child);
		}
	}

	/// Stops the app server and the services, before a new build takes their
	/// place.
	fn stop_servers(&mut self) {
		self.stop_app_server();
		self.services.running.stop();
	}

	/// Classifies an edit for the web target, recognizing `[theme]`-only
	/// `leptoskit.toml` updates so stylesheets refresh without invoking Cargo.
	fn classify_web_edit(&mut self, paths: &[PathBuf]) -> Rebuild {
		if crate::budgets::is_config_only_edit(paths)
			&& let Ok((reloaded, _)) = LeptoskitConfig::load()
		{
			let edit = crate::budgets::classify_config_change(&self.config, &reloaded);
			self.config = reloaded;

			return edit;
		}
		classify_edit(
			paths,
			&self.packages,
			&self.client_packages,
			&self.server_packages,
			&self.asset_dirs,
		)
	}

	/// Rebuilds after an edit, and says why when what runs is still the old
	/// build.
	fn rebuild(&mut self, paths: &[PathBuf]) -> Result<(), String> {
		let edit = self.classify_web_edit(paths);
		let out_dir = self.root.join(self.config.output_directory(DEV_OUT));

		if edit.compiles_client() || edit.compiles_server() {
			let patch_started = Instant::now();
			match hot_patch::try_patch_files(
				paths,
				&mut self.source_snapshots,
				&out_dir,
				&mut self.hot_patch_version,
			) {
				Ok(hot_patch::HotPatchOutcome::Patched(patch)) => {
					let elapsed = patch_started.elapsed();
					ui::tagged(
						"web",
						format_args!(
							"{GOOD}hot-patched{GOOD:#} {} {DIM}in {} (inside the {} edit budget); \
							 syncing compiled build...{DIM:#}",
							ui::count(patch.replacements.len(), "class literal"),
							ui::seconds(elapsed),
							ui::seconds(crate::budgets::EDIT_TO_PRESENT),
						),
					);
				}
				Ok(hot_patch::HotPatchOutcome::Unchanged) => {
					return Ok(());
				}
				Ok(hot_patch::HotPatchOutcome::NeedsFullRebuild) => {}
				Err(error) => {
					ui::warning(format_args!("could not write hot-patch styles: {error:#}"));
				}
			}
		}

		// An asset, theme, or client-only edit leaves the server running.
		// Any other keeps the previous build answering until there is a new
		// one, so a build that fails doesn't take the app away. Windows
		// refuses to overwrite a running executable, so there everything
		// stops first.
		let restarts = edit.compiles_server();

		if restarts && cfg!(windows) {
			self.stop_servers();
		}

		let started = Instant::now();

		match crate::build::run_dev(edit) {
			Ok(output) => {
				if edit.compiles_client() || edit.compiles_server() {
					hot_patch::clear_patch(output.out_dir.as_std_path());
				}

				let elapsed = started.elapsed();
				let budget = crate::budgets::EDIT_TO_PRESENT;
				let place = if elapsed <= budget {
					"inside"
				} else {
					"outside"
				};

				ui::tagged(
					"web",
					format_args!(
						"{GOOD}rebuilt{GOOD:#} {} {DIM}in {} ({place} the {} edit budget){DIM:#}",
						edit.label(),
						ui::seconds(elapsed),
						ui::seconds(budget),
					),
				);

				if !restarts {
					return Ok(());
				}

				self.stop_servers();

				if let Err(error) = self.start_services(&output.services) {
					ui::tagged_error(
						"services",
						format_args!("{BAD}could not restart the services:{BAD:#} {error:#}"),
					);
				}

				if self.runs_app_server {
					match start_app_server(&self.config, &output, self.app_address, &self.app_env())
					{
						Ok(child) => self.app_server = Some(child),
						Err(error) => {
							ui::tagged_error(
								"web",
								format_args!(
									"{BAD}could not restart the app server:{BAD:#} {error:#}"
								),
							);
							return Err(format!("{error:#}"));
						}
					}
				}
			}
			// Asked to stop mid-build: the build was stopped, not broken.
			Err(_) if stop::requested() => {}
			Err(error) => {
				ui::tagged_error("web", format_args!("{BAD}rebuild failed:{BAD:#} {error:#}"));
				return Err(format!("{error:#}"));
			}
		}

		Ok(())
	}
}

impl Drop for Web {
	fn drop(&mut self) {
		if let Some(mut child) = self.app_server.take() {
			stop(&mut child);
		}
	}
}

/// An address on `ip` with a port the OS says is free.
fn free_address(ip: IpAddr) -> Result<SocketAddr> {
	let listener = std::net::TcpListener::bind(SocketAddr::new(ip, 0))
		.context("could not find a free port for the app behind the services' proxy")?;
	listener
		.local_addr()
		.context("could not read the free port's address")
}

/// Serves `dist/` with leptoskit's static server on `listener`.
fn serve_static(
	config: &LeptoskitConfig,
	root: &Path,
	ip: IpAddr,
	port: u16,
	listener: tokio::net::TcpListener,
	runtime: &tokio::runtime::Runtime,
) {
	let out_dir = root.join(config.output_directory(DEV_OUT));
	let router = leptoskit_axum::dev_router(&leptoskit_axum::ServeOptions::new(
		&out_dir,
		ip.to_string(),
		port,
	));
	runtime.spawn(async move {
		if let Err(error) = axum::serve(listener, router).await {
			ui::warning(format_args!("the dev server stopped: {error}"));
		}
	});
}

/// Starts the server binary a build produced, in the leptos `DEV`
/// environment.
fn start_app_server(
	config: &LeptoskitConfig,
	output: &crate::build::BuildOutput,
	address: SocketAddr,
	env: &[(String, String)],
) -> Result<Child> {
	let binary = output.server_binary.as_deref().with_context(|| {
		format!(
			"app.render = \"{}\" runs the server package's binary, but `{}` built none (or more \
			 than one, none named after the package)",
			config.app.render, config.app.name
		)
	})?;
	let site = SiteEnv {
		output_name: crate::server::output_name(output.client.as_ref(), &config.app.name),
		site_root: output.out_dir.clone().into_std_path_buf(),
		address,
		env: LeptosEnv::Dev,
	};
	crate::server::ensure_port_free(address, "the app server")?;
	crate::server::spawn_with(binary, &site, env)
}

/// Stops a child process (`SIGTERM`, then `SIGKILL` after
/// [`DEV_STOP_GRACE`](crate::server::DEV_STOP_GRACE)) and reaps it. A child
/// that already exited is fine.
fn stop(child: &mut Child) {
	crate::server::stop_gracefully(&mut [child], crate::server::DEV_STOP_GRACE);
}

/// Decides which watched paths trigger a rebuild.
struct WatchFilter {
	public: PathBuf,
	assets: Vec<PathBuf>,
	excluded: Vec<PathBuf>,
	/// The generated routes module, when the file router is on.
	generated: Vec<PathBuf>,
}

impl WatchFilter {
	fn is_relevant(&self, path: &Path) -> bool {
		if self.excluded.iter().any(|dir| path.starts_with(dir))
			|| self
				.generated
				.iter()
				.any(|generated| path.starts_with(generated))
		{
			return false;
		}
		// Every public asset is copied into the output, whatever its type.
		path.starts_with(&self.public)
			|| self
				.assets
				.iter()
				.any(|directory| path.starts_with(directory))
			|| matches!(
				path.extension().and_then(|extension| extension.to_str()),
				Some("rs" | "toml" | "lock" | "css" | "html" | "js" | "wasm" | "arb")
			)
	}
}

/// The directories the watcher ignores: build output, which changes on every
/// build, and leptoskit's own state.
fn excluded_dirs(
	root: &Path,
	metadata: &crate::wasm::CargoMetadata,
	out_dir: &Path,
) -> Vec<PathBuf> {
	let mut excluded = vec![
		metadata.target_directory.clone(),
		out_dir.to_path_buf(),
		root.join(".leptoskit"),
		// The dev build compiles the wasm client into a target directory
		// under the project root (see
		// [`crate::build::dev_client_target_dir`]), which a workspace
		// member has no cargo target directory of its own to cover.
		// Everything beneath `target/` is build output either way, and
		// watching it would make every build trigger the next.
		root.join("target"),
	];
	// Gradle keeps its caches and outputs inside the app-owned Android project.
	let android = crate::native::host_dir(root, crate::native::Target::Android);
	excluded.extend([".gradle", "build", "app/build", "app/.cxx"].map(|path| android.join(path)));
	excluded
		.into_iter()
		.map(|path| resolve_event_path(&path))
		.collect()
}

/// The form filesystem events report `path` in: resolved through symlinks
/// when the path exists, lexically without `.` and `..` otherwise. The
/// watcher matches event paths against watched, excluded, and generated
/// prefixes with `starts_with`, and those reach it in whatever form their
/// source wrote them — cargo's `target_directory` may carry `..` components
/// (a shared target directory chosen relative to the workspace), and a
/// symlinked one resolves to elsewhere entirely. Events always name real
/// paths, so prefixes are resolved to the same form once, at setup.
fn resolve_event_path(path: &Path) -> PathBuf {
	if let Ok(resolved) = path.canonicalize() {
		return resolved;
	}

	let mut normalized = PathBuf::new();

	for component in path.components() {
		match component {
			std::path::Component::CurDir => {}
			std::path::Component::ParentDir => {
				if !normalized.pop() {
					normalized.push(component);
				}
			}
			component => normalized.push(component.as_os_str()),
		}
	}

	normalized
}

/// Packages an edit can belong to, and which side links each one.
fn edit_scope(
	config: &LeptoskitConfig,
	root: &Path,
) -> (
	Vec<Package>,
	std::collections::BTreeSet<String>,
	std::collections::BTreeSet<String>,
	Vec<PathBuf>,
) {
	let asset_dirs = crate::budgets::asset_dirs(root);
	let Ok(metadata) = crate::wasm::cargo_metadata(root) else {
		return (
			Vec::new(),
			std::collections::BTreeSet::new(),
			std::collections::BTreeSet::new(),
			asset_dirs,
		);
	};
	let packages: Vec<Package> = metadata
		.packages
		.iter()
		.map(|package| Package {
			name: package.name.clone(),
			dir: package.manifest_path.parent().unwrap_or(root).to_path_buf(),
			deps: package
				.dependencies
				.iter()
				.filter(|dependency| metadata.package(&dependency.name).is_some())
				.map(|dependency| dependency.name.clone())
				.collect(),
		})
		.collect();
	let client = crate::wasm::detect_client_with(
		config.build.client_package.as_deref(),
		Some(&config.app.name),
		&metadata,
	)
	.ok()
	.flatten()
	.map(|client| client.name)
	.unwrap_or_default();
	let server = crate::server::backend_package(config, &metadata, Platform::Web)
		.ok()
		.flatten()
		.map(|package| package.name.clone())
		.unwrap_or_default();

	let client_packages = dependency_names(&packages, &client);
	let server_packages = dependency_names(&packages, &server);
	(packages, client_packages, server_packages, asset_dirs)
}

/// Starts the app's development database, if it has one, and checks its
/// tables against the latest migration once.
fn start_database(config: &LeptoskitConfig, root: &Path) -> Result<Option<crate::db::DevDatabase>> {
	let database = crate::db::DevDatabase::start(config, root)?;

	if let Some(database) = &database {
		database.tables_changed();
	}

	Ok(database)
}

/// Watches `dir` recursively, except for the `excluded` directories (cargo's
/// target directory and the output) beneath it: those change on every build,
/// and watching them would make each build trigger the next.
fn watch_tree(
	watcher: &mut impl Watcher,
	dir: &Path,
	excluded: &[PathBuf],
	recursive_roots: &mut Vec<PathBuf>,
) -> Result<()> {
	if excluded.iter().any(|excluded| dir.starts_with(excluded))
		|| recursive_roots.iter().any(|root| dir.starts_with(root))
	{
		return Ok(());
	}

	if !excluded.iter().any(|excluded| excluded.starts_with(dir)) {
		watcher
			.watch(dir, RecursiveMode::Recursive)
			.with_context(|| format!("could not watch {}", dir.display()))?;
		recursive_roots.push(dir.to_path_buf());

		return Ok(());
	}

	watcher
		.watch(dir, RecursiveMode::NonRecursive)
		.with_context(|| format!("could not watch {}", dir.display()))?;
	let entries =
		std::fs::read_dir(dir).with_context(|| format!("could not list {}", dir.display()))?;

	for entry in entries {
		let entry = entry.with_context(|| format!("could not list {}", dir.display()))?;
		let hidden = entry.file_name().to_string_lossy().starts_with('.');

		if !hidden && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
			watch_tree(watcher, &entry.path(), excluded, recursive_roots)?;
		}
	}

	Ok(())
}

/// Opens `url` in the default browser with the platform's opener.
pub(crate) fn open_browser(url: &str) -> Result<()> {
	let mut command = if cfg!(target_os = "macos") {
		Command::new("open")
	} else if cfg!(target_os = "windows") {
		let mut command = Command::new("cmd");
		// `start` treats its first quoted argument as a window title.
		command.args(["/C", "start", ""]);
		command
	} else {
		Command::new("xdg-open")
	};

	let program = command.get_program().display().to_string();
	let status = command
		.arg(url)
		.status()
		.with_context(|| format!("could not run {program}"))?;
	anyhow::ensure!(status.success(), "{program} exited with {status}");
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_studio_starts_only_when_asked_and_needs_a_database() {
		assert!(start_studio(false, None).unwrap().is_none());
		let error = start_studio(true, None).err().unwrap();
		assert!(
			error.to_string().contains("--studio serves the database"),
			"{error}"
		);
	}

	#[test]
	fn the_dev_loop_follows_git_s_head_and_the_tables() {
		let root = tempfile::tempdir().unwrap();
		assert!(
			BranchWatch::new(true, root.path()).head.is_none(),
			"not a repository"
		);
		let status = crate::git::command(root.path())
			.args(["init", "--quiet"])
			.status()
			.unwrap();
		assert!(status.success());
		assert!(
			BranchWatch::new(false, root.path()).head.is_none(),
			"no database"
		);

		let branch = BranchWatch::new(true, root.path());
		let head = branch.head.clone().unwrap();
		let event =
			|path: &Path| notify::Event::new(notify::EventKind::Any).add_path(path.to_path_buf());
		assert!(!branch.heard(&event(&root.path().join("src/lib.rs"))));
		assert!(branch.heard(&event(&head)));
		let mut watcher = notify::recommended_watcher(|_| {}).unwrap();
		branch.watch(&mut watcher).unwrap();

		// Without a database there's nothing to follow; with one, a switch
		// outside the development Postgres changes nothing, and changed
		// tables are read again, which fails here and carries on.
		let tables = AtomicBool::new(true);
		follow_database(None, &branch, &tables, None);
		assert!(tables.load(Ordering::Relaxed));

		let config: LeptoskitConfig =
			toml::from_str("[app]\nname = \"app\"\n[db]\ndialect = \"sqlite\"\nwatch = \"push\"\n")
				.unwrap();
		let mut database = crate::db::DevDatabase::start(&config, root.path())
			.unwrap()
			.unwrap();
		follow_database(Some(&mut database), &branch, &tables, None);
		assert!(!branch.switched.load(Ordering::Relaxed));
		assert!(!tables.load(Ordering::Relaxed));
	}

	fn filter(generated: &[&str]) -> WatchFilter {
		WatchFilter {
			public: PathBuf::from("/app/public"),
			assets: vec![PathBuf::from("/app/web"), PathBuf::from("/app/assets")],
			excluded: vec![PathBuf::from("/app/target"), PathBuf::from("/app/dist")],
			generated: generated.iter().map(PathBuf::from).collect(),
		}
	}

	#[test]
	fn reading_watched_inputs_never_rebuilds_or_switches_the_database() {
		use notify::Event;
		use notify::EventKind;
		use notify::event::AccessKind;
		use notify::event::AccessMode;

		let root = Path::new("/app");
		let config = root.join("leptoskit.toml");
		let tables = root.join("tables");
		let branch_file = root.join(".git/HEAD");
		let mut heard = Heard::new(false, root);
		heard.branch.head = Some(branch_file.clone());
		let filter = filter(&[]);

		for path in [
			root.join("src/lib.rs"),
			config.clone(),
			tables.join("lib.rs"),
			branch_file,
		] {
			for access in [
				AccessKind::Any,
				AccessKind::Open(AccessMode::Any),
				AccessKind::Read,
				AccessKind::Close(AccessMode::Read),
				AccessKind::Close(AccessMode::Write),
				AccessKind::Other,
			] {
				let event = Event::new(EventKind::Access(access)).add_path(path.clone());
				assert!(
					!heard.record(&event, &filter, &config, Some(&tables)),
					"{event:?}"
				);
			}
		}

		assert_eq!(heard.take_paths(), Vec::<PathBuf>::new());
		assert!(!heard.config_changed.load(Ordering::Relaxed));
		assert!(!heard.tables_changed.load(Ordering::Relaxed));
		assert!(!heard.branch.switched.load(Ordering::Relaxed));

		let event = Event::new(EventKind::Modify(notify::event::ModifyKind::Data(
			notify::event::DataChange::Any,
		)))
		.add_path(config.clone())
		.add_path(tables.join("lib.rs"));
		assert!(heard.record(&event, &filter, &config, Some(&tables)));
		assert_eq!(heard.take_paths(), event.paths);
		assert!(heard.config_changed.load(Ordering::Relaxed));
		assert!(heard.tables_changed.load(Ordering::Relaxed));
		let event = Event::new(EventKind::Modify(notify::event::ModifyKind::Name(
			notify::event::RenameMode::To,
		)))
		.add_path(root.join(".git/HEAD"));
		assert!(heard.record(&event, &filter, &config, Some(&tables)));
		assert!(heard.branch.switched.load(Ordering::Relaxed));
	}

	#[test]
	fn rebuilds_for_sources_and_public_assets_only() {
		let filter = filter(&[]);
		assert!(filter.is_relevant(Path::new("/app/src/lib.rs")));
		assert!(filter.is_relevant(Path::new("/app/locales/pt-BR.arb")));
		assert!(filter.is_relevant(Path::new("/app/public/logo.png")));
		assert!(filter.is_relevant(Path::new("/app/assets/logo.png")));
		assert!(filter.is_relevant(Path::new("/app/web/favicon.ico")));
		assert!(!filter.is_relevant(Path::new("/app/src/notes.txt")));
		assert!(!filter.is_relevant(Path::new("/app/target/debug/app.rs")));

		assert!(!filter.is_relevant(Path::new("/app/dist/pkg/app.wasm")));
	}

	/// The filter of an app inside a larger workspace: the workspace's own
	/// target directory is elsewhere, so the only build output under the app
	/// is `dist/`, `.leptoskit/`, and the dev wasm client's target.
	fn dev_filter(generated: &[&str]) -> WatchFilter {
		WatchFilter {
			public: PathBuf::from("/app/public"),
			assets: vec![PathBuf::from("/app/web"), PathBuf::from("/app/assets")],
			excluded: vec![
				PathBuf::from("/workspace/target"),
				PathBuf::from("/app/dist"),
				PathBuf::from("/app/.leptoskit"),
				PathBuf::from("/app/target"),
			],
			generated: generated.iter().map(PathBuf::from).collect(),
		}
	}

	#[test]
	fn build_outputs_and_service_data_never_trigger_a_rebuild() {
		let filter = dev_filter(&[]);

		for path in [
			// The wasm client's target directory, rewritten on every build.
			"/app/target/leptoskit-dev-wasm/wasm32-unknown-unknown/leptoskit-dev/app.wasm",
			"/app/target/leptoskit-dev-wasm/wasm32-unknown-unknown/leptoskit-dev/app.js",
			"/app/target/leptoskit-dev-wasm/CACHEDIR.TAG",
			// The site the build writes.
			"/app/dist/pkg/app.js",
			"/app/dist/index.html",
			"/app/dist/style.css",
			// What the running app and its services write: the devtools
			// hub's state and the service's SQLite database, journal
			// included.
			"/app/.leptoskit/devtools.json",
			"/app/.leptoskit/services/analytics/analytics.sqlite3",
			"/app/.leptoskit/services/analytics/analytics.sqlite3-wal",
			"/app/.leptoskit/services/analytics/analytics.sqlite3-shm",
			// The workspace's shared target directory, outside the app here.
			"/workspace/target/leptoskit/services-0123456789abcdef.json",
			"/workspace/target/debug/analytics_app",
		] {
			assert!(
				!filter.is_relevant(Path::new(path)),
				"{path} woke the watcher"
			);
		}

		for path in [
			"/app/src/app.rs",
			"/app/src/lib.rs",
			"/app/Cargo.toml",
			"/app/leptoskit.toml",
			"/app/public/style.css",
			"/workspace/Cargo.toml",
		] {
			assert!(
				filter.is_relevant(Path::new(path)),
				"{path} did not wake the watcher"
			);
		}
	}

	#[test]
	fn event_paths_resolve_through_symlinks_and_dotdot() {
		let temporary = tempfile::tempdir().unwrap();
		std::fs::create_dir_all(temporary.path().join("real/dist")).unwrap();

		assert_eq!(
			resolve_event_path(&temporary.path().join("real/./dist/../dist")),
			temporary.path().join("real/dist").canonicalize().unwrap(),
			"an existing path resolves like the events that name it"
		);
		// Nothing at the far end either: Windows resolves `..` before it
		// looks, so a path through a missing directory to a real one exists
		// there.
		assert_eq!(
			resolve_event_path(&temporary.path().join("missing/../absent/dist")),
			temporary.path().join("absent").join("dist"),
			"a path that is not there yet normalises without one"
		);

		#[cfg(unix)]
		{
			use std::os::unix::fs::symlink;
			symlink(temporary.path().join("real"), temporary.path().join("link")).unwrap();
			assert_eq!(
				resolve_event_path(&temporary.path().join("link/dist")),
				temporary.path().join("real/dist").canonicalize().unwrap(),
				"a symlinked path resolves to the tree the events name"
			);
		}
	}

	#[cfg(unix)]
	#[test]
	fn excluded_dirs_resolve_to_the_form_events_use_and_cover_the_dev_wasm_target() {
		use std::os::unix::fs::symlink;

		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path().join("app");
		let real_target = temporary.path().join("shared/target");
		std::fs::create_dir_all(&root).unwrap();
		std::fs::create_dir_all(&real_target).unwrap();
		symlink(
			temporary.path().join("shared"),
			temporary.path().join("link"),
		)
		.unwrap();
		// A shared target directory chosen relative to the workspace arrives
		// carrying `..` and, here, a symlink: the form no event ever uses.
		let metadata = crate::wasm::CargoMetadata {
			packages: Vec::new(),
			target_directory: root.join("..").join("link/target"),
			workspace_root: root.clone(),
		};

		let excluded = excluded_dirs(&root, &metadata, &root.join("dist"));

		// The resolved form is what events name (`/var` is `/private/var`
		// here), so compare against it.
		let real_target = real_target.canonicalize().unwrap();
		assert_eq!(excluded[0], real_target, "the target directory resolves");
		for path in [
			real_target.join("debug/gen.rs"),
			real_target.join("wasm32-unknown-unknown/debug/app.wasm"),
			// The dev wasm target a build leaves under the app, and the
			// app's own output and state.
			root.join("target/leptoskit-dev-wasm/wasm32-unknown-unknown/leptoskit-dev/app.wasm"),
			root.join("dist/index.html"),
			root.join(".leptoskit/services/analytics/analytics.sqlite3"),
		] {
			assert!(
				excluded.iter().any(|dir| path.starts_with(dir)),
				"{} is excluded: {excluded:?}",
				path.display()
			);
		}
	}

	#[test]
	fn excluded_dirs_normalize_a_missing_target_directory_and_cover_the_dev_wasm_target() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path().join("app");
		std::fs::create_dir_all(&root).unwrap();
		let metadata = crate::wasm::CargoMetadata {
			packages: Vec::new(),
			// The first run: the target directory is reported with `..`,
			// and nothing is there yet to resolve.
			target_directory: root.join("..").join("shared/target"),
			workspace_root: root.clone(),
		};

		let excluded = excluded_dirs(&root, &metadata, &root.join("dist"));

		assert_eq!(excluded[0], temporary.path().join("shared/target"));
		for path in [
			root.join("target/leptoskit-dev-wasm/wasm32-unknown-unknown/leptoskit-dev/app.wasm"),
			root.join("dist/index.html"),
			root.join(".leptoskit/services/analytics/analytics.sqlite3"),
		] {
			assert!(
				excluded.iter().any(|dir| path.starts_with(dir)),
				"{} is excluded: {excluded:?}",
				path.display()
			);
		}
	}

	#[test]
	fn watching_skips_the_dev_wasm_target_a_previous_build_left_behind() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		std::fs::create_dir_all(root.join("src")).unwrap();
		std::fs::create_dir_all(
			root.join("target/leptoskit-dev-wasm/wasm32-unknown-unknown/leptoskit-dev"),
		)
		.unwrap();
		let excluded = vec![
			root.join("target"),
			root.join("dist"),
			root.join(".leptoskit"),
		];

		let mut watcher = RecordingWatcher {
			watched: Vec::new(),
		};
		let mut recursive = Vec::new();
		watch_tree(&mut watcher, root, &excluded, &mut recursive).unwrap();
		assert_eq!(recursive, [root.join("src")]);
		assert!(
			!watcher
				.watched
				.iter()
				.any(|(path, _)| path.starts_with(root.join("target"))),
			"the dev wasm target tree is watched: {:?}",
			watcher.watched
		);
	}

	#[test]
	fn generated_modules_never_trigger_a_rebuild() {
		let filter = filter(&["/app/src/routes.rs", "/app/src/gen/theme.rs"]);
		assert!(!filter.is_relevant(Path::new("/app/src/routes.rs")));
		assert!(!filter.is_relevant(Path::new("/app/src/gen/theme.rs")));
		assert!(filter.is_relevant(Path::new("/app/src/routes/index.rs")));
		assert!(filter.is_relevant(Path::new("/app/locales/en.arb")));
	}

	/// A watcher that records what it was asked to watch instead of watching.
	struct RecordingWatcher {
		watched: Vec<(PathBuf, RecursiveMode)>,
	}

	impl Watcher for RecordingWatcher {
		fn new<F: notify::EventHandler>(_: F, _: notify::Config) -> notify::Result<Self> {
			Ok(Self {
				watched: Vec::new(),
			})
		}

		fn watch(&mut self, path: &Path, mode: RecursiveMode) -> notify::Result<()> {
			self.watched.push((path.to_path_buf(), mode));
			Ok(())
		}

		fn unwatch(&mut self, _: &Path) -> notify::Result<()> {
			Ok(())
		}

		fn kind() -> notify::WatcherKind {
			notify::WatcherKind::NullWatcher
		}
	}

	#[test]
	fn watching_skips_build_output_and_walks_around_excluded_children() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		std::fs::create_dir_all(root.join("src/deep")).unwrap();
		std::fs::create_dir_all(root.join("target/debug")).unwrap();
		std::fs::create_dir_all(root.join("dist/assets")).unwrap();
		std::fs::create_dir_all(root.join(".hidden/source")).unwrap();
		let excluded = vec![root.join("target"), root.join("dist")];

		let mut watcher = RecordingWatcher {
			watched: Vec::new(),
		};
		let mut recursive = Vec::new();
		watch_tree(&mut watcher, root, &excluded, &mut recursive).unwrap();
		assert!(
			watcher
				.watched
				.contains(&(root.to_path_buf(), RecursiveMode::NonRecursive))
		);
		assert_eq!(recursive, [root.join("src")]);
		assert!(
			!watcher
				.watched
				.iter()
				.any(|(path, _)| path == &root.join("target")),
			"{:?}",
			watcher.watched
		);

		// Starting inside an excluded tree watches nothing.
		watcher.watched.clear();
		watch_tree(
			&mut watcher,
			&root.join("target/debug"),
			&excluded,
			&mut recursive,
		)
		.unwrap();
		assert_eq!(watcher.watched.len(), 0);
		assert_eq!(recursive, [root.join("src")]);

		// A directory with nothing excluded beneath it is watched in one
		// recursive registration.
		let mut file = RecordingWatcher {
			watched: Vec::new(),
		};
		let mut file_roots = Vec::new();
		watch_tree(&mut file, &root.join("target/debug"), &[], &mut file_roots).unwrap();
		assert_eq!(file_roots, [root.join("target/debug")]);

		// A hidden directory and an excluded child stay out of the walk.
		let mut nested = RecordingWatcher {
			watched: Vec::new(),
		};
		let mut nested_roots = Vec::new();
		watch_tree(
			&mut nested,
			root,
			&[root.join("src/deep")],
			&mut nested_roots,
		)
		.unwrap();
		assert!(
			nested
				.watched
				.contains(&(root.to_path_buf(), RecursiveMode::NonRecursive))
		);
		assert!(
			!nested
				.watched
				.iter()
				.any(|(path, _)| path == &root.join("src/deep")),
			"{:?}",
			nested.watched
		);
		assert!(
			!nested
				.watched
				.iter()
				.any(|(path, _)| path == &root.join(".hidden")),
			"hidden directories stay alone: {:?}",
			nested.watched
		);
	}

	#[test]
	fn the_watcher_covers_the_workspace_and_skips_generated_state() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		std::fs::write(
			root.join("Cargo.toml"),
			"[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n",
		)
		.unwrap();
		std::fs::create_dir_all(root.join("app/src")).unwrap();
		std::fs::write(
			root.join("app/Cargo.toml"),
			"[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
		)
		.unwrap();
		std::fs::write(root.join("app/src/lib.rs"), "").unwrap();
		std::fs::write(
			root.join("leptoskit.toml"),
			"schema_version = 0\n\n[app]\nname = \"app\"\nversion = \"0.1.0\"\n",
		)
		.unwrap();
		std::fs::create_dir_all(root.join("public")).unwrap();

		let config = LeptoskitConfig::load_from(root).unwrap();
		let (events, _received) = mpsc::channel();
		let (mut watcher, heard, scope) = start_watcher(&config, root, events, None).unwrap();

		assert_eq!(scope.public, root.join(&config.build.inputs.public));
		assert_eq!(scope.config_file, root.join(leptoskit_config::CONFIG_FILE));
		assert!(
			scope
				.metadata
				.packages
				.iter()
				.any(|package| package.name == "app"),
			"{:?}",
			scope.metadata.packages
		);
		assert!(scope.excluded.contains(&root.join("dist")));
		assert!(scope.excluded.contains(&root.join(".leptoskit")));
		assert_eq!(
			excluded_dirs(root, &scope.metadata, &root.join("dist")),
			scope.excluded
		);
		assert!(scope.excluded.contains(
			&crate::native::host_dir(root, crate::native::Target::Android).join("build")
		));

		watch_roots(&mut watcher, &scope).unwrap();
		assert!(!heard.config_changed.load(Ordering::Relaxed));
		assert!(!heard.tables_changed.load(Ordering::Relaxed));
	}

	#[test]
	fn an_edit_during_the_first_build_rebuilds_once_the_platforms_start() {
		let (temporary, config) = workspace();
		let root = &temporary.path().canonicalize().unwrap();
		let (events, received) = mpsc::channel();
		let stop = events.clone();
		let observed_paths = std::cell::OnceCell::new();
		let expires = Instant::now() + std::time::Duration::from_secs(30);
		// Ends the loop if the edit is never heard, so the test fails
		// rather than hangs.
		let deadline = events.clone();
		std::thread::spawn(move || {
			std::thread::sleep(std::time::Duration::from_secs(30));
			let _ = deadline.send(Wake::Stop);
		});

		let mut order = Vec::new();
		let mut rebuilds = 0;

		develop(
			(),
			|()| {
				let (mut watcher, heard, scope) = start_watcher(&config, root, events, None)?;
				watch_roots(&mut watcher, &scope)?;
				assert!(observed_paths.set(heard.paths).is_ok());
				Ok(watcher)
			},
			|()| {
				// Keep the simulated first build open until the real backend
				// records an edit. Watch registration can return before the
				// backend is ready; a burst of edits avoids racing that
				// startup.
				let paths = observed_paths
					.get()
					.expect("watching precedes the first build");
				loop {
					std::fs::write(root.join("app/src/lib.rs"), "pub fn edited() {}\n").unwrap();
					if paths
						.lock()
						.unwrap()
						.iter()
						.any(|path| path.ends_with("app/src/lib.rs"))
					{
						break;
					}
					assert!(Instant::now() < expires, "the watcher hears the edit");
					std::thread::sleep(std::time::Duration::from_millis(50));
				}

				order.push("started");
				Ok(())
			},
			|(), _watcher| {
				on_changes(&received, || {
					rebuilds += 1;
					let _ = stop.send(Wake::Stop);
				});
			},
		)
		.unwrap();

		assert_eq!(order, ["started"]);
		assert_eq!(rebuilds, 1, "the edit made during the first build rebuilds");

		// A platform that fails to start ends `dev` before it rebuilds.
		let error = develop(
			(),
			|()| Ok(()),
			|()| -> Result<()> { anyhow::bail!("could not build") },
			|(), ()| unreachable!("nothing started"),
		)
		.unwrap_err();
		assert_eq!(error.to_string(), "could not build");
	}

	#[test]
	fn a_terminal_build_refuses_the_flags_meant_for_other_platforms() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		let mut config = LeptoskitConfig::default();
		assert!(!terminal_only(&config, root, &[], false, None, &[], false).unwrap());
		assert!(!terminal_only(&config, root, &[Platform::Web], false, None, &[], false).unwrap());

		config.app.default_platform = Platform::Tui;
		for (open, port, devices, studio) in [
			(true, None, Vec::new(), false),
			(false, Some(4000), Vec::new(), false),
			(false, None, vec!["simulator".to_owned()], false),
			(false, None, Vec::new(), true),
		] {
			let error = terminal_only(&config, root, &[], open, port, &devices, studio)
				.unwrap_err()
				.to_string();
			assert!(
				error.contains("the terminal app runs in this terminal alone"),
				"{error}"
			);
		}
	}

	#[test]
	fn skipped_platforms_are_reported_with_their_reason() {
		report_skipped(&native::Selection {
			web: true,
			extension: false,
			native: Vec::new(),
			skipped: vec![
				(Platform::Windows, "not here".to_owned()),
				(Platform::Linux, "no GTK".to_owned()),
			],
		});
		report_skipped(&native::Selection {
			web: true,
			..native::Selection::default()
		});
	}

	#[test]
	fn the_app_server_needs_a_binary_when_the_render_mode_needs_one() {
		let mut config = LeptoskitConfig::default();
		config.app.name = "app".into();
		config.app.render = leptoskit_config::RenderMode::Ssr;
		let output = crate::build::BuildOutput {
			out_dir: camino::Utf8PathBuf::from("/tmp/dist"),
			client: None,
			server_binary: None,
			services: Vec::new(),
		};
		let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
		let error = start_app_server(&config, &output, address, &[]).unwrap_err();
		assert!(error.to_string().contains("built none"), "{error}");
	}

	#[test]
	fn stopping_a_child_reaps_it_and_a_finished_child_is_fine() {
		let mut child = Command::new(if cfg!(windows) { "cmd" } else { "sh" })
			.args(if cfg!(windows) {
				["/C", "ping -n 30 127.0.0.1"]
			} else {
				["-c", "sleep 30"]
			})
			.spawn()
			.unwrap();
		stop(&mut child);
		assert!(child.try_wait().unwrap().is_some(), "the child was reaped");

		let mut finished = Command::new(if cfg!(windows) { "cmd" } else { "sh" })
			.args(if cfg!(windows) {
				["/C", "exit 0"]
			} else {
				["-c", "exit 0"]
			})
			.spawn()
			.unwrap();
		stop(&mut finished);
		assert!(finished.try_wait().unwrap().is_some());
	}

	#[test]
	fn a_web_server_reports_its_url_and_stops_its_child() {
		let mut web = Web {
			config: LeptoskitConfig::default(),
			address: "127.0.0.1:4810".parse().unwrap(),
			app_address: "127.0.0.1:4810".parse().unwrap(),
			root: PathBuf::new(),
			database_url: None,
			services: DevServices::default(),
			runs_app_server: false,
			app_server: None,
			env: Vec::new(),
			packages: Vec::new(),
			client_packages: std::collections::BTreeSet::new(),
			server_packages: std::collections::BTreeSet::new(),
			asset_dirs: Vec::new(),
			source_snapshots: BTreeMap::new(),
			hot_patch_version: 0,
		};
		assert_eq!(web.url(), "http://127.0.0.1:4810");
		web.stop_app_server();

		let mut running = Web {
			config: LeptoskitConfig::default(),
			address: "127.0.0.1:4811".parse().unwrap(),
			app_address: "127.0.0.1:4811".parse().unwrap(),
			root: PathBuf::new(),
			database_url: None,
			services: DevServices::default(),
			runs_app_server: true,
			env: vec![("DATABASE_URL".into(), "sqlite::memory:".into())],
			app_server: Some(
				Command::new(if cfg!(windows) { "cmd" } else { "sh" })
					.args(if cfg!(windows) {
						["/C", "ping -n 30 127.0.0.1"]
					} else {
						["-c", "sleep 30"]
					})
					.spawn()
					.unwrap(),
			),
			packages: Vec::new(),
			client_packages: std::collections::BTreeSet::new(),
			server_packages: std::collections::BTreeSet::new(),
			asset_dirs: Vec::new(),
			source_snapshots: BTreeMap::new(),
			hot_patch_version: 0,
		};

		running.stop_app_server();
		assert!(running.app_server.is_none());
		assert_eq!(running.env.len(), 1);

		// Dropping the web half also reaps the app server it started.
		let created = Command::new(if cfg!(windows) { "cmd" } else { "sh" })
			.args(if cfg!(windows) {
				["/C", "ping -n 30 127.0.0.1"]
			} else {
				["-c", "sleep 30"]
			})
			.spawn()
			.unwrap();
		let doomed = Web {
			config: LeptoskitConfig::default(),
			address: "127.0.0.1:4812".parse().unwrap(),
			app_address: "127.0.0.1:4812".parse().unwrap(),
			root: PathBuf::new(),
			database_url: None,
			services: DevServices::default(),
			runs_app_server: true,
			env: Vec::new(),
			app_server: Some(created),
			packages: Vec::new(),
			client_packages: std::collections::BTreeSet::new(),
			server_packages: std::collections::BTreeSet::new(),
			asset_dirs: Vec::new(),
			source_snapshots: BTreeMap::new(),
			hot_patch_version: 0,
		};

		drop(doomed);
	}

	#[test]
	fn watching_starts_the_dev_loop_and_stops_without_a_browser() {
		let (root, config) = workspace();
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let watching = watch(&config, root.path(), &runtime, None).unwrap();
		say_watching(root.path());
		drop(watching);
	}

	fn workspace() -> (tempfile::TempDir, LeptoskitConfig) {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		std::fs::write(
			root.join("Cargo.toml"),
			"[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n",
		)
		.unwrap();
		std::fs::create_dir_all(root.join("app/src")).unwrap();
		std::fs::write(
			root.join("app/Cargo.toml"),
			"[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
		)
		.unwrap();
		std::fs::write(root.join("app/src/lib.rs"), "").unwrap();
		std::fs::write(
			root.join("leptoskit.toml"),
			"schema_version = 0\n\n[app]\nname = \"app\"\nversion = \"0.1.0\"\n",
		)
		.unwrap();
		let config = LeptoskitConfig::load_from(root).unwrap();

		(temporary, config)
	}

	fn event_channel() -> (
		mpsc::Sender<Wake>,
		mpsc::Receiver<Wake>,
		notify::RecommendedWatcher,
	) {
		let (events, received) = mpsc::channel();
		let sender = events.clone();
		let watcher = notify::recommended_watcher(|_| {}).unwrap();
		(sender, received, watcher)
	}

	fn started() -> Started {
		Started {
			web: None,
			_studio: None,
			database: None,
			extension: None,
			native: None,
			_devtools: None,
		}
	}

	#[test]
	fn the_rebuild_loop_absorbs_bursts_and_stops_on_the_signal() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		let (events, received, watcher) = event_channel();
		events.send(Wake::Changed).unwrap();
		events.send(Wake::Changed).unwrap();
		events.send(Wake::Stop).unwrap();
		let watching = Watching {
			_watcher: watcher,
			events: received,
			heard: Heard::new(false, root),
		};
		rebuild(started(), &watching);
	}

	#[test]
	fn the_rebuild_loop_waits_out_the_debounce_and_rebuilds() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		let (events, received, watcher) = event_channel();
		let sender = events.clone();
		let handle = std::thread::spawn(move || {
			sender.send(Wake::Changed).unwrap();
			std::thread::sleep(REBUILD_DEBOUNCE + std::time::Duration::from_millis(250));
			sender.send(Wake::Stop).unwrap();
		});
		let watching = Watching {
			_watcher: watcher,
			events: received,
			heard: Heard::new(false, root),
		};
		rebuild(started(), &watching);
		handle.join().unwrap();
	}

	#[cfg(unix)]
	#[test]
	fn the_app_server_starts_from_the_binary_a_build_produced() {
		let temporary = tempfile::tempdir().unwrap();
		let root = temporary.path();
		let binary = root.join("server");
		std::fs::write(&binary, "#!/bin/sh\nexit 0\n").unwrap();
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
		let config = LeptoskitConfig::default();
		let output = crate::build::BuildOutput {
			out_dir: camino::Utf8PathBuf::from_path_buf(root.join("dist")).unwrap(),
			client: None,
			server_binary: Some(binary),
			services: Vec::new(),
		};
		let mut child = start_app_server(
			&config,
			&output,
			"127.0.0.1:0".parse().unwrap(),
			&[("DATABASE_URL".into(), "sqlite::memory:".into())],
		)
		.unwrap();

		assert!(child.wait().unwrap().success());
	}

	#[test]
	fn the_development_database_starts_with_the_dev_loop() {
		let temporary = tempfile::tempdir().unwrap();
		let config: LeptoskitConfig = toml::from_str(
			"[app]\nname = \"app\"\nversion = \"0.1.0\"\n\n[db]\ndialect = \"sqlite\"\nwatch = \
			 \"push\"\n",
		)
		.unwrap();
		let database = start_database(&config, temporary.path()).unwrap();
		assert!(database.is_some());

		let none = start_database(&LeptoskitConfig::default(), temporary.path()).unwrap();
		assert!(none.is_none());
	}
}
