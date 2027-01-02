//! The command surface: parsing and dispatch.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use clap::Parser;
use clap::Subcommand;
use clap_complete::Shell;
use leptoskit_fmt::cli::Outcome;
use leptoskit_rpc_codegen::cli_snapshot;

use crate::build;
use crate::codepush;
use crate::dev;
use crate::doctor;
use crate::generate;
use crate::l10n;
use crate::new_project;
use crate::routes;
use crate::rpc;
use crate::s3::S3Location;
use crate::serve_cmd;

const ROOT_AFTER_HELP: &str = "\
Agent & offline documentation:
  lk skill list             List every embedded documentation topic (100% offline)
  lk skill show <topic>     Read a full guide offline (e.g. components, mcp-and-agents, platforms)
  lk skill install          Install the skill into .claude/skills and .agents/skills
  lk mcp serve              Start the developer MCP server (devices, DevTools, trace replay, cloud)

Control any app on a simulator, emulator, phone, desktop, or website:
  lk device list            Print the ids of everything attached
  lk device snapshot --device <ID>            Read the screen as text
  lk device tap \"Sign in\" --device <ID> --show   Act on it, and print the new screen

Quick start:
  lk new my_app             Scaffold a universal web + native app (--web-only, --db, --auth, --cloud)
  lk dev                    Run web and native targets with live reload and DevTools
  lk lint --deny-warnings   Check builder syntax, accessibility, Tailwind classes, and Clippy
  lk doctor                 Verify required toolchains and SDKs for this project";

/// Build, test, serve, and ship full-stack leptoskit apps: web, native, and
/// over the air.
#[derive(Debug, Parser)]
#[command(
	name = "leptoskit",
	version,
	about,
	after_help = ROOT_AFTER_HELP,
	propagate_version = true
)]
pub struct Cli {
	/// Select a named target from the root leptoskit.toml.
	#[arg(long, global = true, value_name = "NAME")]
	pub app_target: Option<String>,
	/// Select a named flavor from the root leptoskit.toml.
	#[arg(long, alias = "flavour", global = true, value_name = "NAME")]
	pub flavor: Option<String>,
	#[command(subcommand)]
	pub command: Command,
}

/// RPC subcommands.
///
/// The RPC is described by the server binary itself: unless `--from` names a
/// spec file or URL, these commands build the server with `leptoskit build`'s
/// settings and run it with `LEPTOSKIT_RPC_SPEC_OUT` set, which
/// `leptoskit_rpc::spec::export_if_requested()` in `main` answers by writing
/// the spec and exiting.
#[derive(Debug, Subcommand)]
pub enum RpcCommand {
	/// Exports the RPC specification.
	Spec {
		/// Write to this file (relative to the project root) instead of stdout.
		#[arg(long)]
		out: Option<String>,
		/// The document to write.
		#[arg(long, value_enum, default_value_t = SpecFormat::Json)]
		format: SpecFormat,
		/// Read the spec from a file or URL instead of running the server.
		#[arg(long)]
		from: Option<String>,
		/// Include `#[api(internal)]` functions.
		#[arg(long)]
		include_internal: bool,
	},
	/// Lists the published functions with their routes.
	List {
		/// Read the spec from a file or URL instead of running the server.
		#[arg(long)]
		from: Option<String>,
		/// Include `#[api(internal)]` functions.
		#[arg(long)]
		include_internal: bool,
	},
	/// Checks the published RPC against a recorded specification and fails
	/// on a change that would break an installed client.
	Check {
		/// The previous spec, written by `leptoskit rpc spec`.
		#[arg(
			long,
			required_unless_present = "manifest",
			conflicts_with = "manifest"
		)]
		against: Option<String>,
		/// A supported-client manifest listing every still-supported client
		/// protocol generation and its baseline spec.
		#[arg(long, value_name = "FILE", required_unless_present = "against")]
		manifest: Option<String>,
		/// Read the current spec from a file or URL instead of running the
		/// server.
		#[arg(long)]
		from: Option<String>,
		/// Include `#[api(internal)]` functions.
		#[arg(long)]
		include_internal: bool,
	},
	/// Generates typed clients that speak the RPC's own protocol.
	///
	/// Targets: `typescript`, `python`, `go`, `rust`, `dart`, `cli` (a command
	/// line with one command per function), and `openapi`. Without `--target`,
	/// the `rpc.targets` from leptoskit.toml are generated, or every target
	/// when none is configured.
	Generate {
		/// A target to generate; repeatable.
		#[arg(long)]
		target: Vec<String>,
		/// The output directory, relative to the project root; only with a
		/// single `--target`.
		#[arg(long)]
		out: Option<String>,
		/// The package name (npm, PyPI, Go module, crate, or Dart).
		#[arg(long)]
		package: Option<String>,
		/// The origin the client points at by default.
		#[arg(long)]
		server_url: Option<String>,
		/// Read the spec from a file or URL instead of running the server.
		#[arg(long)]
		from: Option<String>,
		/// Include `#[api(internal)]` functions.
		#[arg(long)]
		include_internal: bool,
		/// How much to write: `create` writes generated code always and
		/// scaffolding (manifests, READMEs) only where missing; `full` writes
		/// everything, overwriting; `files` writes generated code only and
		/// leaves the package definition to you. Overrides
		/// `rpc.targets[].scaffold`.
		#[arg(long)]
		scaffold: Option<String>,
		/// Also `cargo check` the generated Rust and CLI crates.
		#[arg(long)]
		build: bool,
		/// Fail before writing anything when a target cannot represent part
		/// of the RPC exactly (a schema shape or a function's encoding),
		/// instead of falling back to a dynamic type or skipping it.
		#[arg(long)]
		strict: bool,
		/// Wire transport(s) to generate support for (`json` and/or `wire`);
		/// repeatable or comma-separated (for example `--transport json,wire`).
		/// Overrides `[rpc].transports` for this run.
		#[arg(long, value_delimiter = ',')]
		transport: Vec<String>,
		/// Default wire transport for generated clients (`json` or `wire`).
		/// Overrides `[rpc].default_transport` for this run.
		#[arg(long)]
		default_transport: Option<String>,
	},
}

/// What `leptoskit rpc spec` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SpecFormat {
	/// The leptoskit specification, which `--from` reads back.
	Json,
	/// The OpenAPI 3.1 document as JSON.
	Openapi,
	/// The OpenAPI 3.1 document as YAML.
	OpenapiYaml,
}

/// `leptoskit devtools` subcommands.
#[derive(Debug, Subcommand)]
pub enum DevtoolsCommand {
	/// Downloads the `DevTools` interface for exactly this leptoskit version,
	/// checked against the hash built into it. `leptoskit dev` does this on
	/// first use; run it ahead of time for CI or to work offline.
	Fetch {
		/// Download it again even when it is already there.
		#[arg(long)]
		force: bool,
	},
}

/// The subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
	/// Validate and list the destinations in this application's configuration.
	Targets,
	/// Legacy operator-enrolled deployment dashboard and agent API.
	#[command(
		about = "Legacy operator-enrolled deployment dashboard and agent API. For new projects, \
		         prefer `lk cloud` (LeptosKit Cloud) or `lk infra` (self-hosted)"
	)]
	Console {
		#[command(subcommand)]
		command: crate::console::ConsoleCommand,
	},
	/// Primary managed hosting track.
	#[command(
		about = "Primary managed hosting track (LeptosKit Cloud): login, launch, deploy, status, \
		         logs, secrets, domains, databases, and usage"
	)]
	Cloud(crate::cloud::CloudArgs),
	/// Runs the admin: analytics, infrastructure and lessons, signed in
	/// through the main site.
	///
	/// The admin is its own binary, installed with `cargo install
	/// leptoskit_admin`, so `lk` doesn't carry it. `lk admin` runs it with
	/// these arguments; `lk admin serve --help` lists them.
	Admin {
		/// The admin's command and its arguments, such as `serve --project
		/// …`.
		#[arg(
			trailing_var_arg = true,
			allow_hyphen_values = true,
			value_name = "ARGS"
		)]
		args: Vec<std::ffi::OsString>,
	},
	/// Primary self-hosted track.
	#[command(
		alias = "tofu",
		about = "Primary self-hosted track: generates and manages OpenTofu + Kamal infrastructure \
		         on your own servers (infra.mode = \"graph\" is experimental)"
	)]
	Infra {
		#[command(subcommand)]
		command: crate::infra::InfraCommand,
	},
	/// Deploys the application.
	#[command(
		disable_version_flag = true,
		about = "Deploys the app: ships to LeptosKit Cloud when [cloud].project is set, or \
		         releases through self-hosted OpenTofu/Kamal ([infra])"
	)]
	Deploy(crate::infra::ReleaseArgs),
	/// Builds and reproduces backends from public commits and checks signed
	/// deployment policies; does not show what a live server runs.
	Verify {
		#[command(subcommand)]
		command: crate::verify::VerifyCommand,
	},
	/// Manages CMS slots, drafts, publishing, rollbacks, and pre-deploy slot
	/// audits without code redeploys.
	Cms {
		#[command(subcommand)]
		command: crate::cms::CmsCommand,
	},
	/// Upgrades leptoskit.toml to the current configuration schema.
	Migrate {
		/// A specific file; otherwise finds the nearest leptoskit.toml.
		#[arg(long)]
		file: Option<std::path::PathBuf>,
		/// Print the migrated TOML without writing it.
		#[arg(long, conflicts_with = "check")]
		dry_run: bool,
		/// Fail when migration is needed, without writing the file.
		#[arg(long)]
		check: bool,
	},
	/// Builds native application hosts and generates plugin registration.
	Native {
		#[command(subcommand)]
		command: crate::native::NativeCommand,
	},
	/// Runs component and device tests with retained failure artifacts.
	Test {
		#[command(subcommand)]
		command: crate::testing::TestCommand,
	},
	/// Controls simulators, emulators, phones, desktop apps, and websites:
	/// reads what is on the screen, taps, types, and scrolls.
	#[command(long_about = crate::device::HELP)]
	Device {
		#[command(subcommand)]
		command: crate::device::DeviceCommand,
	},
	/// Manages the `DevTools` interface that `leptoskit dev`'s hub serves.
	Devtools {
		#[command(subcommand)]
		command: DevtoolsCommand,
	},
	/// Prints how a running app's tree, errors, and commits look, from the
	/// devtools hub. `open` prints the hub address for the inspector page.
	Debug {
		#[command(subcommand)]
		command: Option<crate::debug::DebugCommand>,
	},
	/// Lists the crashes your app's analytics service collected, shows one,
	/// and marks it fixed. Without a command, lists the open ones.
	Crashes {
		#[command(subcommand)]
		command: Option<crate::crashes::CrashesCommand>,
	},
	/// Serves LeptosKit's device/devtools MCP server (`serve`, `http`) and
	/// manages your app's MCP server, plugins, diagnostics, and client installs.
	Mcp {
		#[command(subcommand)]
		command: crate::mcp::McpCommand,
	},
	/// Uploads the app to the stores `[publish]` in leptoskit.toml names,
	/// and lists what is left to do in each store's dashboard. Nothing
	/// reaches users without `--submit`.
	#[command(
		args_conflicts_with_subcommands = true,
		subcommand_precedence_over_arg = true
	)]
	Publish {
		#[command(flatten)]
		args: crate::publish::PublishArgs,
		#[command(subcommand)]
		command: Option<crate::publish::PublishCommand>,
	},
	/// Reads or installs the offline-embedded leptoskit agent skill (`list`,
	/// `show <topic>`, `install`, or full dump with no subcommand).
	Skill(crate::skill::SkillArgs),
	/// Builds and distributes a standalone command-line client for this app.
	Cli {
		#[command(subcommand)]
		command: crate::app_cli::AppCliCommand,
	},
	/// Describes the published RPC and generates clients for it.
	Rpc {
		#[command(subcommand)]
		command: RpcCommand,
	},
	/// Generates an application, sign-in screens, a runtime plugin crate, a
	/// tooling plugin program, or deployment files.
	Generate {
		#[command(subcommand)]
		kind: GenerateCommand,
	},
	/// Scaffolds a new project.
	New {
		/// The project directory; created when missing. Existing files are
		/// never overwritten.
		path: String,
		/// The default build platform. Standard projects include all six;
		/// HarmonyOS generates its experimental standalone starter.
		#[arg(long, default_value = "web")]
		platform: leptoskit_config::Platform,
		/// Select a native default, or the standalone HarmonyOS starter
		/// (requires --platform native).
		#[arg(long)]
		native_target: Option<leptoskit_config::NativeTarget>,
		/// The app name; defaults to the directory name.
		#[arg(long)]
		name: Option<String>,
		/// A local leptoskit repository whose crates the project depends on by
		/// path instead of the published release.
		#[arg(long)]
		sdk_path: Option<String>,
		/// Add a database: a crate of tables, migrations, and an example `Note`
		/// table the backend serves. Postgres unless you name SQLite.
		#[arg(
			long,
			value_name = "postgres|sqlite",
			num_args = 0..=1,
			default_missing_value = "postgres"
		)]
		db: Option<leptoskit_config::DbDialect>,
		/// Add a browser extension: the `extension` platform, a popup and a
		/// background worker in `[extension]`, and the app's entry points.
		#[arg(long)]
		extension: bool,
		/// Start with sign-in wired up: email codes, a user table, and the
		/// sign-in screens in front of the app. Adds a SQLite database unless
		/// `--db` picks one.
		#[arg(long)]
		auth: bool,
		/// Scaffold several frontend apps in one workspace. Pass values
		/// (`landing`, `app`, `admin`) or the flag alone for all three.
		/// Creates `leptoskit.workspace.toml` and `apps/<name>/`. Combines
		/// cleanly with `--db`, `--auth`, `--web-only`, and `--cloud`.
		#[arg(long, value_delimiter = ',', num_args = 0..)]
		frontends: Option<Vec<String>>,
		/// Scaffold a web-only project (`app.platforms = ["web"]`, skipping
		/// native mobile/desktop host directories).
		#[arg(long)]
		web_only: bool,
		/// Add a starter `[cloud]` table and default `--auth` to Postgres.
		#[arg(
			long,
			help = "Add a starter [cloud] table for LeptosKit Cloud and default --auth without \
			        --db to Postgres instead of SQLite"
		)]
		cloud: bool,
		/// Scaffold an official CMS template (`blog`, `docs`, `changelog`,
		/// `landing`, or `portfolio`) ready for local editing or Cloud deploy.
		#[arg(long, value_parser = crate::cloud::self_host::parse_official_template)]
		template: Option<String>,
	},
	/// Runs every platform you have set up, and rebuilds them on change.
	///
	/// By default this is every platform in `app.platforms` that this
	/// machine can run: the web app served from `dist/`, and each native app
	/// on this machine, in every booted iOS Simulator, and on every attached
	/// Android device or emulator. When no simulator or emulator is running,
	/// one is started. Native apps swap in each rebuilt guest without being
	/// reinstalled.
	///
	/// The terminal app needs this terminal to itself, so it runs alone, with
	/// `--platform tui` or as the app's default platform.
	Dev {
		/// Browser used for the extension platform.
		#[arg(long, value_enum, default_value = "chromium")]
		browser: crate::extension::browser::ExtensionBrowser,
		/// Use the existing environment instead of resolving monosecret.toml.
		#[arg(long)]
		no_secrets: bool,
		/// Open the browser after the web server starts.
		#[arg(long)]
		open: bool,
		/// Serve the web app on a different port than the configuration says.
		#[arg(long)]
		port: Option<u16>,
		/// Run only this platform; repeat it to run several. Fails when this
		/// machine cannot run a platform named here. `tui` runs alone.
		#[arg(long = "platform", value_name = "PLATFORM")]
		platforms: Vec<leptoskit_config::Platform>,
		/// Run iOS and Android only on this device: a simulator's name or
		/// UDID, or an adb serial. Repeat it for several. A named simulator
		/// that is shut down boots.
		#[arg(long = "device", value_name = "DEVICE")]
		devices: Vec<String>,
		/// Show windows for iOS simulators and Android emulators started by dev.
		#[arg(long)]
		headful: bool,
		/// Select apksim or the Android Emulator for a local Android launch.
		#[arg(long, value_name = "apksim|emulator")]
		android_runtime: Option<leptoskit_testing::control::apksim::Runtime>,
		/// Don't start the `DevTools` hub.
		#[arg(long)]
		no_devtools: bool,
		/// The port the `DevTools` hub binds; defaults to 7340.
		#[arg(long, value_name = "PORT")]
		devtools_port: Option<u16>,
		#[command(flatten)]
		led: dev::Led,
		/// Serve the database studio beside the app, as `leptoskit db studio`
		/// does.
		#[arg(long)]
		studio: bool,
		/// Print a per-phase timing breakdown for every build and rebuild.
		#[arg(long)]
		timings: bool,
		/// Serve the compiled guests on every network interface, so a phone on
		/// the same network can load the app from the printed link. The link
		/// carries a token for this run, which the server requires of every
		/// request; without the flag the guests are loopback only.
		#[arg(long)]
		expose_guests: bool,
	},
	/// Runs the app before and after a change, side by side, with a guided
	/// tour that an agent leads and a person answers.
	///
	/// Open the printed link, or scan its code with `--expose`. The other
	/// subcommands are for the agent: they follow the review that is running.
	Review(crate::review::ReviewArgs),
	/// Builds or runs a game: Rust gameplay, leptoskit menus, a wgpu picture.
	Game {
		#[command(subcommand)]
		command: crate::game::GameCommand,
	},
	/// Builds the application or selected deployment graph units.
	Build {
		/// Build in release mode.
		#[arg(long)]
		release: bool,
		/// The platform to build; defaults to the configuration's.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// How hard to optimize a release client for size, `fast` or
		/// `smallest`; defaults to `bundle.optimize`. Needs `--release`.
		#[arg(long, requires = "release")]
		optimize: Option<leptoskit_config::Optimize>,
		/// Output directory: dist for applications, .leptoskit/graph/builds
		/// for captured graph artifacts. Recipe output paths remain declared.
		#[arg(long)]
		out: Option<String>,
		/// Graph unit to build, such as frontends.docs. Repeat for several;
		/// omit to build all units. Unselected services are not rebuilt.
		#[arg(long)]
		unit: Vec<String>,
		/// Print a per-phase timing breakdown at the end of the build.
		#[arg(long)]
		timings: bool,
		#[command(flatten)]
		options: crate::native::signing::ReleaseOptions,
	},
	/// Serves the built output.
	Serve {
		/// The directory to serve; defaults to `dist/`.
		#[arg(long, default_value = "dist")]
		dir: String,
		/// Serve on a different port than the configuration says.
		#[arg(long)]
		port: Option<u16>,
	},
	/// Lists the app's services: where each comes from, its port, database,
	/// public paths, volumes, and the variables the app receives for it.
	///
	/// Resolving an installed service fetches it and pins it in
	/// `services.lock`. Tokens and credentials are never printed.
	Services {
		/// Print the listing as JSON.
		#[arg(long)]
		json: bool,
	},
	/// Writes the typed `Route` module from the routes directory.
	///
	/// Lists the routes after writing. `dev`, `build` and `native` write the
	/// module on their own; run this after adding a route file, or with
	/// `--check` in CI.
	Routes {
		/// Fail instead of writing when the committed module is out of date.
		#[arg(long)]
		check: bool,
	},
	/// Writes the typed translations module from the ARB files in the
	/// locales directory.
	///
	/// Lists every locale and message after writing. `dev` and `build` write
	/// the module on their own; run this after changing a message, or with
	/// `--check` in CI.
	L10n {
		/// Fail instead of writing when the committed module is out of date.
		#[arg(long)]
		check: bool,
	},
	/// Writes and applies database migrations from the app's `#[db::table]`
	/// structs.
	///
	/// `migration create <name>` writes a migration for what the tables changed
	/// since the latest one; `check` fails CI when they changed without one;
	/// `migrate` applies what the database still needs.
	Db {
		/// Work on the database of the service `[services.<name>]` declares,
		/// with its crate's tables and migrations, rather than the app's.
		#[arg(long, global = true, value_name = "NAME")]
		service: Option<String>,
		#[command(subcommand)]
		command: crate::db::DbCommand,
	},
	/// Lists, retries, and cancels background jobs in a database: `jobs
	/// list`, `jobs retry <id>`, and `jobs cancel <id>`.
	Jobs {
		#[command(subcommand)]
		command: crate::jobs::JobsCommand,
	},
	/// Checks sign-in's configuration, rotates its keys, adds third-party
	/// providers, and registers the apps that may sign people in with yours.
	///
	/// `auth idp client add`, `list`, and `remove` register and remove those
	/// apps, through the app's own server.
	Auth {
		#[command(subcommand)]
		command: crate::auth_command::AuthCommand,
	},
	/// Plans native store and over-the-air releases offline.
	Release {
		#[command(subcommand)]
		command: crate::release::ReleaseCommand,
	},
	/// Manages code push releases.
	Codepush {
		#[command(subcommand)]
		command: CodepushCommand,
	},
	/// Manages signed native desktop auto-updater releases, binary deltas,
	/// LeptosKit Cloud hosting, self-hosted feeds, and old-version cleanup.
	Updater {
		#[command(subcommand)]
		command: UpdaterCommand,
	},
	/// Checks the local environment for missing tooling: the tools every
	/// build uses, then each native platform the project targets; exits
	/// non-zero when a required check fails.
	Doctor {
		/// Checks every native platform this machine can build, not just the
		/// project's.
		#[arg(long)]
		all: bool,
	},
	/// Runs the caps and boot checks, and prints the build, test, lint, and
	/// workspace commands.
	Budgets,
	/// Validates a workspace and releases independently configured apps.
	Workspace {
		#[command(subcommand)]
		command: crate::workspace::WorkspaceCommand,
	},
	/// Formats Rust sources with the project's `rustfmt.toml`.
	Format(leptoskit_fmt::cli::FormatArgs),
	/// Checks the project with the leptoskit rules and clippy, side by side.
	///
	/// The rules follow the `[lint]` table of `leptoskit.toml`: components
	/// carry `#[component]`, and component trees are written the way
	/// `markup` says.
	Lint(crate::lint::LintArgs),
	/// Generates shell completions.
	Completions {
		/// The shell to generate for.
		shell: Shell,
	},
}

/// Project generators share the existing application's scaffold implementation.
#[derive(Debug, Subcommand)]
pub enum GenerateCommand {
	/// Generates an application (also available as `leptoskit new`).
	App {
		/// Destination directory.
		path: String,
		/// The default build platform. Standard projects include all six;
		/// HarmonyOS generates its experimental standalone starter.
		#[arg(long, default_value = "web")]
		platform: leptoskit_config::Platform,
		/// Select a native default, or the standalone HarmonyOS starter
		/// (requires --platform native).
		#[arg(long)]
		native_target: Option<leptoskit_config::NativeTarget>,
		/// Package name, otherwise taken from the directory.
		#[arg(long)]
		name: Option<String>,
		/// A local leptoskit repository whose crates the project depends on by
		/// path instead of the published release.
		#[arg(long)]
		sdk_path: Option<String>,
		/// Add a database: a crate of tables, migrations, and an example `Note`
		/// table the backend serves. Postgres unless you name SQLite.
		#[arg(
			long,
			value_name = "postgres|sqlite",
			num_args = 0..=1,
			default_missing_value = "postgres"
		)]
		db: Option<leptoskit_config::DbDialect>,
		/// Add a browser extension: the `extension` platform, a popup and a
		/// background worker in `[extension]`, and the app's entry points.
		#[arg(long)]
		extension: bool,
		/// Start with sign-in wired up: email codes, a user table, and the
		/// sign-in screens in front of the app. Adds a SQLite database unless
		/// `--db` picks one.
		#[arg(long)]
		auth: bool,
		/// Scaffold several frontend apps in one workspace. Pass values
		/// (`landing`, `app`, `admin`) or the flag alone for all three.
		#[arg(long, value_delimiter = ',', num_args = 0..)]
		frontends: Option<Vec<String>>,
		/// Scaffold a web-only project (`app.platforms = ["web"]`).
		#[arg(long)]
		web_only: bool,
		/// Add a starter `[cloud]` table and default `--auth` to Postgres.
		#[arg(
			long,
			help = "Add a starter [cloud] table for LeptosKit Cloud and default --auth without \
			        --db to Postgres instead of SQLite"
		)]
		cloud: bool,
	},
	/// Generates an independently publishable runtime plugin with an echo
	/// method.
	Plugin {
		/// Destination directory.
		path: String,
		/// Plugin name, otherwise taken from the directory.
		#[arg(long)]
		name: Option<String>,
		/// Local `leptoskit_bridge` crate for SDK development before
		/// publication.
		#[arg(long)]
		bridge_path: Option<String>,
	},
	/// Puts sign-in screens in this app: the drop-in sign-in screen, account
	/// page, and user button from `leptoskit::auth_ui`, mounted from
	/// `src/auth/mod.rs`, where you restyle them with Tailwind classes. They
	/// work on the web and in native apps.
	///
	/// Also adds `[auth]` to leptoskit.toml, the leptoskit features the
	/// screens use, the file router's routes when the app has one, and the
	/// server's sign-in module when it has a server and a database. Running it
	/// again changes nothing; a file you've edited is kept.
	Auth {
		/// Also the "Sign in with your app" screens: consent and entering a
		/// device's code at `/consent` and `/device`, a sign-in page that goes
		/// back to `/oauth/authorize`, and the apps someone connected in the
		/// account page, with `[auth.idp]` and the provider's builder on the
		/// server. With `--eject`, their source too.
		#[arg(long)]
		idp: bool,
		/// Write the screens' source into `src/auth/`, to change every line,
		/// in place of the drop-in screens.
		#[arg(long)]
		eject: bool,
		/// Replace files that differ from the templates.
		#[arg(long)]
		force: bool,
	},
	/// Generates a tooling plugin: a program leptoskit runs once per hook.
	ToolPlugin {
		/// Destination directory.
		path: String,
		/// Plugin name, otherwise taken from the directory.
		#[arg(long)]
		name: Option<String>,
	},
	/// Writes the files that deploy the app's server: a Dockerfile, and the
	/// target platform's own file.
	///
	/// Everything they need comes from leptoskit.toml and Cargo.toml, and
	/// they're yours to edit. Running it again changes nothing, and keeps a
	/// file you've edited unless you pass --force.
	Deploy(DeployArgs),
}

/// What `leptoskit generate deploy` writes.
#[derive(Debug, clap::Args)]
pub struct DeployArgs {
	/// Where the server runs.
	#[arg(long, value_enum)]
	pub target: crate::deploy::Target,
	/// Replace files that differ from the templates.
	#[arg(long)]
	pub force: bool,
	/// Kubernetes, on Postgres: run each role (web, live, worker, capture)
	/// as its own Deployment of the same image, rather than one Deployment
	/// running them all.
	#[arg(long)]
	pub split_roles: bool,
}

/// Code push subcommands.
#[derive(Debug, Subcommand)]
pub enum CodepushCommand {
	/// Packs a directory into a versioned release signed with the publisher
	/// key.
	Release {
		/// The directory to release; defaults to `dist/`.
		#[arg(long, default_value = "dist")]
		from: String,
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The release channel. Defaults to the flavor's `codepush.channel`
		/// when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform; native releases use a platform-specific
		/// channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// Whether the release is mandatory for clients.
		#[arg(long)]
		mandatory: bool,
		/// The file holding the publisher signing key. Without it, the key is
		/// read from the `LEPTOSKIT_CODEPUSH_SIGNING_KEY` environment variable.
		#[arg(long, value_name = "PATH")]
		signing_key: Option<String>,
		/// Also emit compact `LKD2` binary deltas (`.lkdelta`) alongside JSON
		/// deltas for faster desktop and mobile patching.
		#[arg(long)]
		binary_deltas: bool,
	},
	/// Signs a rollout for the latest local release. Run `publish` to update a bucket.
	Rollout(codepush::RolloutArgs),
	/// Creates a publisher signing key for `codepush.public_keys`, or an
	/// approver key with `--approver`, and prints its public key.
	Keygen {
		/// Where to write the secret key; never overwritten. Keep it out of
		/// version control.
		#[arg(long, value_name = "PATH")]
		out: String,
		/// Creates an approver key instead, whose public key goes in
		/// `codepush.provenance.approvers`.
		#[arg(long)]
		approver: bool,
	},
	/// Signs a source approval for a release you rebuilt yourself from a
	/// public commit, after checking that every file matches.
	///
	/// Unpacks the release and compares it with the directory you built from
	/// `--repository` at `--commit`: the same file paths, byte for byte.
	/// Nothing is signed when any file differs, is missing, or is extra. An
	/// approval says you rebuilt identical files from that commit; it is not
	/// a review of the code.
	// `--version` names the release here, so the auto-generated `--version`
	// flag that `propagate_version` adds must step aside.
	#[command(disable_version_flag = true)]
	#[command(group(clap::ArgGroup::new("target").required(true).args(["release", "version"])))]
	Approve {
		/// The release container to approve, such as a downloaded
		/// `release.lkb`.
		#[arg(long, value_name = "PATH")]
		release: Option<String>,
		/// The release store holding the release named by `--version` and
		/// `--build`; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The release channel, with `--version`. Defaults to the flavor's
		/// `codepush.channel` when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform, with `--version`; native releases use a
		/// platform-specific channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// The version of the release in the store to approve.
		#[arg(long, requires = "build")]
		version: Option<String>,
		/// The build of the release in the store to approve.
		#[arg(long, requires = "version")]
		build: Option<u64>,
		/// The directory you built yourself, such as the `--out` of
		/// `leptoskit native bundle`.
		#[arg(long, value_name = "DIR")]
		rebuilt: String,
		/// The public GitHub repository you built from,
		/// `https://github.com/<owner>/<repo>`.
		#[arg(long, value_name = "URL")]
		repository: String,
		/// The full Git commit id you built.
		#[arg(long, value_name = "SHA")]
		commit: String,
		/// The file holding your approver key. Without it, the key is read
		/// from the `LEPTOSKIT_CODEPUSH_APPROVER_KEY` environment variable.
		#[arg(long, value_name = "PATH")]
		approver_key: Option<String>,
		/// Where to write the signed approval.
		#[arg(long, value_name = "PATH")]
		out: String,
	},
	/// Attaches signed source approvals to the releases they approve, so
	/// `publish` and `serve` hand them to devices.
	///
	/// The releases and their publisher signatures don't change. Each
	/// approval must verify and name a release in the store. When
	/// `codepush.provenance` is set, an approval from a key it doesn't list,
	/// or for another repository, is refused, since no app would count it.
	Attach {
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The approval files `leptoskit codepush approve` wrote.
		#[arg(required = true, value_name = "APPROVAL")]
		approvals: Vec<String>,
	},
	/// Uploads a channel's releases to LeptosKit Cloud (`--cloud`) or an
	/// S3-compatible bucket (Backblaze B2, Cloudflare R2, AWS S3), so a CDN
	/// can serve updates with no server.
	///
	/// For S3 buckets, credentials come from `AWS_ACCESS_KEY_ID`,
	/// `AWS_SECRET_ACCESS_KEY`, and optionally `AWS_SESSION_TOKEN`. Release
	/// files are uploaded before the channel's `index.json`, so devices never
	/// see a half-published release.
	Publish {
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The channel to publish. Defaults to the flavor's `codepush.channel`
		/// when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform; native releases use a platform-specific
		/// channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// Publish directly to LeptosKit Cloud instead of an S3 bucket.
		#[arg(long)]
		cloud: bool,
		/// LeptosKit Cloud organization slug (with `--cloud`).
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug (with `--cloud`).
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (with `--cloud`; defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override (with `--cloud`).
		#[arg(long, value_name = "URL")]
		url: Option<String>,
		/// The S3 API endpoint, such as
		/// `https://<account id>.r2.cloudflarestorage.com` or
		/// `https://s3.us-west-004.backblazeb2.com`.
		#[arg(long, value_name = "URL", required_unless_present = "cloud")]
		endpoint: Option<String>,
		/// The bucket name.
		#[arg(long, required_unless_present = "cloud")]
		bucket: Option<String>,
		/// The bucket's region; `auto` suits R2.
		#[arg(long, default_value = "auto")]
		region: String,
		/// A key prefix inside the bucket, so one bucket can hold more than the
		/// registry.
		#[arg(long)]
		prefix: Option<String>,
		/// Addresses the bucket by path (`<endpoint>/<bucket>`) instead of by
		/// subdomain, for `MinIO` and other local servers.
		#[arg(long)]
		path_style: bool,
	},
	/// Copies a channel's newest release from an S3-compatible bucket into
	/// the store, verified against `codepush.public_keys`, so `release` can
	/// number the next build and delta from it on a runner that starts empty.
	///
	/// Uses the same credentials as `publish`.
	Pull {
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The channel to pull. Defaults to the flavor's `codepush.channel`
		/// when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform; native releases use a platform-specific
		/// channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		#[command(flatten)]
		location: S3Location,
	},
	/// Serves a release store for clients to update from, on the configured
	/// `serve.address`.
	Serve {
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The static directory served next to the update API.
		#[arg(long, default_value = "dist")]
		dir: String,
		/// The port to serve on; defaults to 4100.
		#[arg(long)]
		port: Option<u16>,
	},
	/// Checks for updates against a store, like a client would.
	// `--version` names the client's version here, so the auto-generated
	// `--version` flag that `propagate_version` adds must step aside.
	#[command(disable_version_flag = true)]
	Check {
		/// The release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The channel to check. Defaults to the flavor's `codepush.channel`
		/// when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform; native releases use a platform-specific
		/// channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// The version a hypothetical client runs.
		#[arg(long, default_value = "0.1.0")]
		version: String,
		/// The build number a hypothetical client runs.
		#[arg(long, default_value_t = 1)]
		build: u64,
	},
	/// Cleans up older CodePush releases locally or on LeptosKit Cloud,
	/// keeping the active release plus `--keep-previous` older versions.
	#[allow(clippy::doc_markdown)]
	Prune {
		/// The local release store directory; defaults to `releases/`.
		#[arg(long, default_value = "releases")]
		store: String,
		/// The channel to prune. Defaults to the flavor's `codepush.channel`
		/// when a flavor is active, otherwise `production`.
		#[arg(long)]
		channel: Option<String>,
		/// Application platform; native releases use a platform-specific
		/// channel.
		#[arg(long)]
		platform: Option<leptoskit_config::Platform>,
		/// Number of previous releases to retain for rollback.
		#[arg(long, default_value_t = 2)]
		keep_previous: u32,
		/// Prune hosted CodePush releases on LeptosKit Cloud instead of the
		/// local store.
		#[arg(long)]
		cloud: bool,
		/// LeptosKit Cloud organization slug (with `--cloud`).
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug (with `--cloud`).
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (with `--cloud`; defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override (with `--cloud`).
		#[arg(long, value_name = "URL")]
		url: Option<String>,
	},
}

/// Subcommands for full native desktop auto-updates (macOS, Windows, Linux).
#[derive(Debug, Subcommand)]
#[allow(clippy::doc_markdown)]
pub enum UpdaterCommand {
	/// One-step setup for macOS, Windows, and Linux auto-updates (and optional
	/// desktop CodePush): generates Ed25519 keys outside the repo, configures
	/// `[updater]` (and `[cloud]` / `[codepush]`) in `leptoskit.toml`, wires
	/// desktop host Cargo dependencies, and scaffolds an `UpdateBanner` component.
	Init {
		/// LeptosKit Cloud organization slug (defaults to `[cloud].organization`).
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug (defaults to `[cloud].project` or `app.name`).
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (defaults to `production`).
		#[arg(long, short = 'e', alias = "env", default_value = "production")]
		environment: String,
		/// Custom self-hosted update server base URL instead of LeptosKit Cloud.
		#[arg(long, value_name = "URL")]
		server: Option<String>,
		/// GitHub repository (`owner/repo`) whose GitHub Releases host desktop
		/// artifacts for free zero-egress LeptosKit Cloud download forwarding.
		#[arg(long, value_name = "OWNER/REPO")]
		github_repo: Option<String>,
		/// Release channel (defaults to `stable`).
		#[arg(long, default_value = "stable")]
		channel: String,
		/// Update mode (`prompt`, `force-background`, or `install-on-quit`).
		#[arg(long, default_value = "prompt")]
		mode: String,
		/// Previous app backups to retain on disk for automatic rollback.
		#[arg(long, default_value_t = 2)]
		retain: usize,
		/// Where to write (or read an existing) Ed25519 updater secret key;
		/// defaults to `~/.config/leptoskit/<app>-updater.key`.
		#[arg(long, value_name = "PATH")]
		key_out: Option<String>,
		/// Also configure desktop CodePush (`in-app` hot refresh without
		/// restarting, `direct` distribution, automatic cleanup).
		#[arg(long)]
		with_codepush: bool,
		/// Where to write (or read an existing) Ed25519 CodePush secret key
		/// (with `--with-codepush`); defaults to
		/// `~/.config/leptoskit/<app>-codepush.key`.
		#[arg(long, value_name = "PATH")]
		codepush_key_out: Option<String>,
		/// Skip generating the starter `UpdateBanner` component in the app crate.
		#[arg(long)]
		no_ui: bool,
	},
	/// Generates an Ed25519 signing keypair for `[updater].public_keys`.
	Keygen {
		/// Where to write the secret key; never overwritten.
		#[arg(long, value_name = "PATH")]
		out: String,
	},
	/// Signs a native desktop artifact, generates `LKD2` binary deltas against
	/// the previous release, and stages it in a local release store.
	#[command(disable_version_flag = true)]
	Release {
		/// Release SemVer version (defaults to `app.version` in `leptoskit.toml`).
		#[arg(long)]
		version: Option<String>,
		/// Release channel (for example `stable`, `beta`, `canary`).
		#[arg(long, default_value = "stable")]
		channel: String,
		/// Desktop target key (`macos-aarch64`, `macos-x86_64`,
		/// `macos-universal`, `windows-x86_64`, `windows-aarch64`,
		/// `linux-x86_64`, `linux-aarch64`). Defaults to the current host.
		#[arg(long)]
		target: Option<String>,
		/// Path to the packaged artifact (`.tar.gz`, `.zip`, `.dmg`, `.exe`,
		/// `.msi`, `.AppImage`, or standalone executable).
		#[arg(long, value_name = "FILE")]
		artifact: String,
		/// Local release store directory; defaults to `updater-releases/`.
		#[arg(long, default_value = "updater-releases")]
		store: String,
		/// Public feed base URL embedded in the signed manifest.
		#[arg(long, value_name = "URL")]
		public_url: Option<String>,
		/// Derive `--public-url` automatically for LeptosKit Cloud hosting.
		#[arg(long)]
		cloud: bool,
		/// LeptosKit Cloud organization slug (with `--cloud`).
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug (with `--cloud`).
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (with `--cloud`; defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override (with `--cloud`).
		#[arg(long, value_name = "URL")]
		url: Option<String>,
		/// Optional human-readable release notes shown in update prompts.
		#[arg(long)]
		notes: Option<String>,
		/// Mark the release mandatory so clients download in the background
		/// and restart into the new version automatically.
		#[arg(long)]
		mandatory: bool,
		/// Optional minimum version; older installations treat this release
		/// as mandatory.
		#[arg(long)]
		minimum_version: Option<String>,
		/// Staged rollout percentage (`0..=100`).
		#[arg(long, default_value_t = 100)]
		rollout: u8,
		/// File holding the Ed25519 signing key; falls back to
		/// `LEPTOSKIT_UPDATER_SIGNING_KEY`.
		#[arg(long, value_name = "PATH")]
		signing_key: Option<String>,
		/// Mark the artifact as already signed by the OS toolchain (`codesign`
		/// / notarization on macOS, Authenticode on Windows).
		#[arg(long)]
		os_signed: bool,
		/// Allow staging an unsigned release (permitted on Linux by default;
		/// macOS and Windows require signed releases by default).
		#[arg(long)]
		allow_unsigned: bool,
		/// Immediately publish to LeptosKit Cloud after staging (one-command release).
		#[arg(long)]
		publish: bool,
		/// Forward Cloud downloads to a GitHub release (`owner/repo@tag` or
		/// `owner/repo` using `v<version>`) with zero Cloud storage or egress.
		#[arg(long, value_name = "OWNER/REPO[@TAG]")]
		github_release: Option<String>,
		/// Forward Cloud downloads to GitHub Releases using `[updater].github_repo`
		/// and tag `v<version>` with zero Cloud storage or egress.
		#[arg(long)]
		from_github: bool,
		/// Forward Cloud downloads to a custom external HTTPS base URL
		/// (`<URL>/<filename>`) instead of uploading artifacts to Cloud storage.
		#[arg(long, value_name = "URL")]
		external_base_url: Option<String>,
	},
	/// Publishes a staged native desktop release (signed manifest, artifacts,
	/// and `LKD2` binary deltas) to LeptosKit Cloud, either uploading binaries
	/// to Cloud storage or forwarding downloads to GitHub Releases for free.
	#[command(disable_version_flag = true)]
	Publish {
		/// Local release store directory; defaults to `updater-releases/`.
		#[arg(long, default_value = "updater-releases")]
		store: String,
		/// Release channel to publish.
		#[arg(long, default_value = "stable")]
		channel: String,
		/// Specific version to publish (defaults to the channel's latest).
		#[arg(long)]
		version: Option<String>,
		/// LeptosKit Cloud organization slug.
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug.
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override.
		#[arg(long, value_name = "URL")]
		url: Option<String>,
		/// Forward downloads to a GitHub release (`owner/repo@tag` or
		/// `owner/repo` using `v<version>`) with zero Cloud storage or egress.
		#[arg(long, value_name = "OWNER/REPO[@TAG]")]
		github_release: Option<String>,
		/// Forward downloads to GitHub Releases using `[updater].github_repo`
		/// and tag `v<version>` with zero Cloud storage or egress.
		#[arg(long)]
		from_github: bool,
		/// Forward downloads to a custom external HTTPS base URL
		/// (`<URL>/<filename>`) instead of uploading binaries to Cloud storage.
		#[arg(long, value_name = "URL")]
		external_base_url: Option<String>,
	},
	/// Runs a self-hosted native desktop auto-updater server with HTTP `Range`
	/// resume and `LKD2` binary delta delivery.
	Serve {
		/// Local release store directory; defaults to `updater-releases/`.
		#[arg(long, default_value = "updater-releases")]
		store: String,
		/// Bind address; defaults to `127.0.0.1`.
		#[arg(long, default_value = "127.0.0.1")]
		address: String,
		/// TCP port to listen on; defaults to 4200.
		#[arg(long, default_value_t = crate::updater::DEFAULT_UPDATER_PORT)]
		port: u16,
	},
	/// Checks a live LeptosKit Cloud or custom update server and verifies the
	/// manifest signature.
	#[command(disable_version_flag = true)]
	Check {
		/// Feed base URL (defaults to `[updater].server` in `leptoskit.toml`).
		#[arg(long, value_name = "URL")]
		server: Option<String>,
		/// Release channel to query.
		#[arg(long, default_value = "stable")]
		channel: String,
		/// Desktop target key to inspect (defaults to the current host).
		#[arg(long)]
		target: Option<String>,
		/// Installed SemVer version to compare against.
		#[arg(long)]
		version: Option<String>,
		/// Trusted Ed25519 hex public key (defaults to `[updater].public_keys`).
		#[arg(long)]
		public_key: Option<String>,
		/// Allow plaintext HTTP for local development servers.
		#[arg(long)]
		allow_http: bool,
	},
	/// Cleans up old native desktop releases locally or on LeptosKit Cloud.
	Prune {
		/// Local release store directory; defaults to `updater-releases/`.
		#[arg(long, default_value = "updater-releases")]
		store: String,
		/// Release channel to prune.
		#[arg(long, default_value = "stable")]
		channel: String,
		/// Previous versions to retain for rollback.
		#[arg(long, default_value_t = 2)]
		keep_previous: u32,
		/// Prune hosted native releases on LeptosKit Cloud instead of locally.
		#[arg(long)]
		cloud: bool,
		/// LeptosKit Cloud organization slug (with `--cloud`).
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug (with `--cloud`).
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (with `--cloud`; defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override (with `--cloud`).
		#[arg(long, value_name = "URL")]
		url: Option<String>,
	},
	/// Adjusts staged rollout percentage or active status for a Cloud release.
	Rollout {
		/// Native release UUID returned by `lk updater publish`.
		#[arg(long)]
		release_id: String,
		/// Rollout percentage (`0..=100`).
		#[arg(long)]
		percent: u8,
		/// Optionally activate or deactivate the release.
		#[arg(long)]
		active: Option<bool>,
		/// LeptosKit Cloud organization slug.
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug.
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override.
		#[arg(long, value_name = "URL")]
		url: Option<String>,
	},
	/// Inspects or updates automatic old-version cleanup retention on LeptosKit Cloud.
	Retention {
		/// Previous CodePush releases retained per `(app, channel)`.
		#[arg(long)]
		codepush_keep: Option<u32>,
		/// Previous native desktop releases retained per channel.
		#[arg(long)]
		native_keep: Option<u32>,
		/// LeptosKit Cloud organization slug.
		#[arg(long)]
		org: Option<String>,
		/// LeptosKit Cloud project slug.
		#[arg(long)]
		project: Option<String>,
		/// LeptosKit Cloud environment name (defaults to `production`).
		#[arg(long, short = 'e', alias = "env")]
		environment: Option<String>,
		/// LeptosKit Cloud origin override.
		#[arg(long, value_name = "URL")]
		url: Option<String>,
	},
}

/// The binary entry point, shared by the `leptoskit` and `lk` targets: both
/// are one-line wrappers over this.
pub fn main() {
	let arguments: Vec<String> = std::env::args().skip(1).collect();

	if arguments
		.first()
		.is_some_and(|argument| crate::plugin_command::matches(argument))
		&& (arguments
			.last()
			.is_none_or(|argument| argument != "--snapshot")
			|| arguments.iter().any(|argument| argument == "--"))
	{
		if let Err(error) = crate::plugin_command::run(&arguments) {
			crate::ui::error(&error);
			std::process::exit(1);
		}

		return;
	}
	let Some(cli) = cli_snapshot::parse::<Cli>("snapshot", |command| {
		// Offline verification and workspace inspection must not execute project
		// plugins merely to add their commands to the help text.
		if arguments
			.first()
			.is_none_or(|argument| !matches!(argument.as_str(), "verify" | "workspace" | "release"))
			&& !arguments.iter().any(|argument| argument == "--preflight")
			&& let Some(root) = std::env::current_dir().ok()
			&& let Some(plugins) = crate::plugin_command::help_section(&root)
		{
			command.after_help(format!("{ROOT_AFTER_HELP}\n\n{plugins}"))
		} else {
			command
		}
	}) else {
		return;
	};

	let env_lookup = |key: &str| std::env::var(key).ok();
	let active_flavor = effective_flavor(&cli, &env_lookup);

	if let Err(error) = refuse_flavor_for_command(&cli.command, active_flavor.as_deref()) {
		crate::ui::error(&error);
		std::process::exit(1);
	}

	let missing_env = match child_env_overrides(&cli, active_flavor.as_deref(), &env_lookup) {
		Ok(overrides) => overrides,
		Err(error) => {
			crate::ui::error(&error);
			std::process::exit(1);
		}
	};

	match reexec_with_env(&missing_env) {
		Ok(Some(code)) => std::process::exit(code),
		Ok(None) => {}
		Err(error) => {
			crate::ui::error(&error);
			std::process::exit(1);
		}
	}

	if std::env::var_os(crate::secrets::RESOLVED).is_none()
		&& let Some(flavor) = active_flavor.as_deref()
		&& let Ok((config, _)) = leptoskit_config::LeptoskitConfig::load()
	{
		eprintln!("flavor: {flavor} ({})", config.native.package_id);
	}

	if let Command::Dev { no_secrets, .. } = &cli.command {
		match crate::secrets::development(&arguments, *no_secrets) {
			Ok(Some(code)) => std::process::exit(code),
			Ok(None) => {}
			Err(error) => {
				crate::ui::error(&error);
				std::process::exit(1);
			}
		}
	}

	if let Err(error) = run(cli) {
		crate::ui::error(&error);
		std::process::exit(1);
	}
}

fn command_refuses_flavor(command: &Command) -> Option<&'static str> {
	match command {
		Command::Cloud(_) => Some("cloud"),
		Command::Infra { .. } => Some("infra"),
		Command::Deploy(_) => Some("deploy"),
		Command::Console { .. } => Some("console"),
		Command::Admin { .. } => Some("admin"),
		Command::Release { .. } => Some("release"),
		Command::Verify { .. } => Some("verify"),
		Command::Workspace { .. } => Some("workspace"),
		_ => None,
	}
}

pub(crate) fn refuse_flavor_for_command(
	command: &Command,
	flavor: Option<&str>,
) -> anyhow::Result<()> {
	let Some(flavor) = flavor.filter(|name| !name.is_empty()) else {
		return Ok(());
	};

	if let Some(name) = command_refuses_flavor(command) {
		anyhow::bail!(
			"`leptoskit {name}` does not accept flavor `{flavor}`: flavors are for the app \
			 people install, not server or remote-build commands. Stage servers with Cloud \
			 environments (for example `lk cloud deploy -e {flavor}`), and set \
			 `LEPTOSKIT_FLAVOR={flavor}` on the server at run time if it serves app associations."
		);
	}

	Ok(())
}

fn effective_flavor(cli: &Cli, env_lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
	if let Some(flavor) = &cli.flavor {
		return Some(flavor.clone());
	}

	if let Some(flavor) = env_lookup(leptoskit_config::FLAVOR_ENV).filter(|v| !v.is_empty()) {
		return Some(flavor);
	}

	if matches!(cli.command, Command::Dev { .. })
		&& let Ok(root) = leptoskit_config::LeptoskitConfig::find_root()
		&& let Ok(config) = leptoskit_config::LeptoskitConfig::load_from_with_flavor(&root, None)
		&& config.flavors.contains_key("dev")
	{
		return Some("dev".to_owned());
	}
	None
}

pub(crate) fn child_env_overrides(
	cli: &Cli,
	active_flavor: Option<&str>,
	env_lookup: &dyn Fn(&str) -> Option<String>,
) -> anyhow::Result<Vec<(String, String)>> {
	let root = leptoskit_config::LeptoskitConfig::find_root().ok();
	child_env_overrides_from(cli, active_flavor, root.as_deref(), env_lookup)
}

pub(crate) fn child_env_overrides_from(
	cli: &Cli,
	active_flavor: Option<&str>,
	root: Option<&Path>,
	env_lookup: &dyn Fn(&str) -> Option<String>,
) -> anyhow::Result<Vec<(String, String)>> {
	let current_target = env_lookup(leptoskit_config::APP_TARGET_ENV);
	let current_flavor = env_lookup(leptoskit_config::FLAVOR_ENV);
	let desired_target = cli.app_target.as_deref();

	let mut overrides = Vec::new();

	if let Some(target) = desired_target
		&& current_target.as_deref() != Some(target)
	{
		overrides.push((
			leptoskit_config::APP_TARGET_ENV.to_owned(),
			target.to_owned(),
		));
	}

	if let Some(flavor) = active_flavor
		&& current_flavor.as_deref() != Some(flavor)
	{
		overrides.push((leptoskit_config::FLAVOR_ENV.to_owned(), flavor.to_owned()));
	}

	let Some(root) = root else {
		return Ok(overrides);
	};

	let loaded = leptoskit_config::LeptoskitConfig::load_from_with_flavor(root, active_flavor);

	let config = match loaded {
		Ok(config) => config,
		Err(error) => {
			if cli.flavor.is_some() || active_flavor.is_some() {
				return Err(error.into());
			}
			return Ok(overrides);
		}
	};

	let target_name = desired_target.or(current_target.as_deref());

	let resolved = match config.resolve_target(target_name) {
		Ok(resolved) => resolved,
		Err(error) => {
			if cli.flavor.is_some() || active_flavor.is_some() {
				return Err(error.into());
			}
			return Ok(overrides);
		}
	};

	for (key, value) in &resolved.env {
		if env_lookup(key).is_none() {
			overrides.push((key.clone(), value.clone()));
		}
	}

	Ok(overrides)
}

fn reexec_with_env(missing_env: &[(String, String)]) -> anyhow::Result<Option<i32>> {
	if missing_env.is_empty() {
		return Ok(None);
	}

	let mut command = std::process::Command::new(std::env::current_exe()?);
	command.args(std::env::args_os().skip(1));

	for (key, value) in missing_env {
		command.env(key, value);
	}

	let status = command.status()?;
	Ok(Some(status.code().unwrap_or(1)))
}

/// Runs a parsed command.
///
/// # Errors
///
/// Returns an error when any step of the command fails.
#[allow(clippy::too_many_lines)]
pub fn run(cli: Cli) -> anyhow::Result<()> {
	let env_lookup = |key: &str| std::env::var(key).ok();
	let active_flavor = effective_flavor(&cli, &env_lookup);
	refuse_flavor_for_command(&cli.command, active_flavor.as_deref())?;

	// Re-exec with a child-only environment. All nested loaders and Cargo
	// subprocesses then agree on the target, flavor, and `[env]` without
	// mutating process globals.
	let missing_env = child_env_overrides(&cli, active_flavor.as_deref(), &env_lookup)?;

	if let Some(code) = reexec_with_env(&missing_env)? {
		anyhow::ensure!(code == 0, "command exited with status {code}");

		return Ok(());
	}

	match cli.command {
		Command::Targets => {
			let root = leptoskit_config::LeptoskitConfig::find_root()?;
			let config = leptoskit_config::LeptoskitConfig::load_from(&root)?;
			for (name, target) in &config.targets {
				println!(
					"{name}\t{}\t{}\t{}",
					target.platform,
					target.frontend.as_deref().unwrap_or("server"),
					target.unavailable.as_deref().unwrap_or("available")
				);
			}

			Ok(())
		}
		Command::Console { command } => crate::console::run(command),
		Command::Cloud(args) => crate::cloud::run(&args),
		Command::Admin { args } => crate::admin::run(&args),
		Command::Infra { command } => crate::console::infra(command),
		Command::Deploy(args) => crate::console::deploy(&args),
		Command::Verify { command } => crate::verify::run(command),
		Command::Cms { command } => crate::cms::run(command),
		Command::Migrate {
			file,
			dry_run,
			check,
		} => crate::migrate::run(file.as_deref(), dry_run, check),
		Command::Native { command } => crate::native::run(command),
		Command::Test { command } => crate::testing::run(command),
		Command::Device { command } => crate::device::run(command),
		Command::Devtools {
			command: DevtoolsCommand::Fetch { force },
		} => crate::devtools::fetch::run(force),
		Command::Debug { command } => crate::debug::run(command),
		Command::Crashes { command } => crate::crashes::run(command),
		Command::Mcp { command } => crate::mcp::run(command),
		Command::Cli { command } => crate::app_cli::run(command),
		Command::Rpc { command } => rpc::run(command),

		Command::Publish { args, command } => match command {
			Some(crate::publish::PublishCommand::Apple(delivery)) => delivery.run(),
			Some(crate::publish::PublishCommand::ApplePush(setup)) => setup.run(),
			Some(crate::publish::PublishCommand::PlayArtifact(args)) => args.run(),
			Some(crate::publish::PublishCommand::SolanaArtifact(delivery)) => delivery.run(),
			None => crate::publish::run(&args),
		},

		Command::Skill(args) => crate::skill::run(&args),
		Command::Generate { kind } => generate_command(kind),
		Command::New {
			path,
			name,
			template: Some(template),
			..
		} => scaffold_new_template(&template, Path::new(&path), name.as_deref()),
		Command::New {
			path,
			platform,
			native_target,
			name,
			sdk_path,
			db,
			extension,
			auth,
			frontends,
			web_only,
			cloud,
			template: None,
		} => run(Cli {
			app_target: None,
			flavor: None,
			command: Command::Generate {
				kind: GenerateCommand::App {
					path,
					platform,
					native_target,
					name,
					sdk_path,
					db,
					extension,
					auth,
					frontends,
					web_only,
					cloud,
				},
			},
		}),
		Command::Dev {
			browser,
			no_secrets: _,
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
			timings,
			expose_guests,
		} => {
			build::set_timings(timings);
			dev::run(dev::Options {
				open,
				port,
				platforms: &platforms,
				devices: &devices,
				headful,
				android_runtime,
				no_devtools,
				devtools_port,
				led: &led,
				studio,
				expose_guests,
				browser,
			})
		}
		Command::Review(arguments) => crate::review::run(&arguments),
		Command::Game { command } => crate::game::run(command),
		Command::Build {
			release,
			platform,
			optimize,
			out,
			unit,
			timings,
			options,
		} => {
			build::set_timings(timings);
			build::command_selected(release, platform, optimize, out.as_deref(), &unit, options)
		}
		Command::Serve { dir, port } => serve_cmd::run(&dir, port),
		Command::Services { json } => crate::services::command(json),
		Command::Routes { check } => routes::command(check),
		Command::L10n { check } => l10n::command(check),
		Command::Db { service, command } => crate::db::run(command, service.as_deref()),
		Command::Jobs { command } => crate::jobs::run(command),
		Command::Auth { command } => crate::auth_command::run(command),
		Command::Release { command } => crate::release::run(command),
		Command::Codepush { command } => codepush::run(command),
		Command::Updater { command } => crate::updater::run(command),
		Command::Doctor { all } => doctor::run(all),
		Command::Budgets => crate::budgets::run(),
		Command::Workspace { command } => crate::workspace::run(command),

		Command::Format(args) => format(&args),
		Command::Lint(args) => crate::lint::run(&args),
		Command::Completions { shell } => {
			completions(shell);
			Ok(())
		}
	}
}

fn scaffold_new_template(template: &str, path: &Path, name: Option<&str>) -> anyhow::Result<()> {
	let report = crate::cloud::self_host::scaffold_cms_template_project(
		template, path, name, None, None, false,
	)?;
	println!(
		"Scaffolded CMS `{}` template project `{}` in {}",
		report.template, report.package_name, report.target_dir
	);
	println!(
		"Next: cd {} && lk cms audit --deny-warnings && lk dev",
		report.target_dir
	);
	Ok(())
}

fn format(args: &leptoskit_fmt::cli::FormatArgs) -> anyhow::Result<()> {
	match leptoskit_fmt::cli::execute(args) {
		Outcome::Formatted => Ok(()),
		Outcome::WouldFormat(files) => {
			anyhow::bail!(
				"{files} file(s) would be reformatted; run `{} format`",
				invoked_name()
			)
		}
		Outcome::Failed => anyhow::bail!("formatting failed"),
	}
}

fn generate_command(kind: GenerateCommand) -> anyhow::Result<()> {
	match kind {
		GenerateCommand::App {
			path,
			platform,
			native_target,
			name,
			sdk_path,
			db,
			extension,
			auth,
			frontends,
			web_only,
			cloud,
		} => {
			if let Some(frontends) = frontends {
				anyhow::ensure!(
					native_target.is_none() && !extension,
					"--frontends cannot combine with --native-target or --extension"
				);
				anyhow::ensure!(
					platform == leptoskit_config::Platform::Web,
					"--frontends scaffolds web frontends; leave --platform at its web default"
				);
				return new_project::run_frontends_with_options(
					&path,
					&frontends,
					name.as_deref(),
					sdk_path.as_deref(),
					db,
					auth,
					web_only,
					cloud,
				);
			}

			if let Some(target) = native_target {
				anyhow::ensure!(
					platform == leptoskit_config::Platform::Native,
					"--native-target requires --platform native"
				);
				anyhow::ensure!(
					db.is_none() && !auth,
					"--db and --auth need the standard project; leave out --native-target"
				);
				anyhow::ensure!(
					!extension,
					"--extension needs the standard project; leave out --native-target"
				);
				return crate::native::scaffold::run_for_target(
					&path,
					name.as_deref(),
					sdk_path.as_deref(),
					Some(target),
				);
			}

			new_project::run_configured(new_project::NewAppOptions {
				path: &path,
				platform,
				name: name.as_deref(),
				sdk: sdk_path.as_deref(),
				database: db,
				extension,
				auth,
				cloud,
				platforms: web_only.then(|| vec![leptoskit_config::Platform::Web]),
				serve_port: None,
				quiet: false,
			})
		}
		GenerateCommand::Auth { idp, eject, force } => {
			crate::auth_pages::run(crate::auth_pages::Options { idp, eject, force })
		}
		GenerateCommand::Plugin {
			path,
			name,
			bridge_path,
		} => generate::plugin(&path, name.as_deref(), bridge_path.as_deref()),
		GenerateCommand::ToolPlugin { path, name } => generate::tool_plugin(&path, name.as_deref()),
		GenerateCommand::Deploy(args) => crate::deploy::run(&args),
	}
}

fn completions(shell: Shell) {
	let mut command = cli_snapshot::command(Cli::command(), "snapshot");
	// Completions follow the invoked name, so `lk completions zsh`
	// completes `lk` rather than the canonical command.
	let name = invoked_name().to_owned();
	clap_complete::generate(shell, &mut command, name, &mut std::io::stdout());
}

/// The name the user invoked the binary as: `lk` when run through the alias
/// binary, `leptoskit` otherwise (including library callers, whose `argv[0]`
/// is some test binary). Output that echoes the command — completion scripts,
/// the scaffold's next-step hint — uses it so it matches what the user typed;
/// clap already derives usage strings from `argv[0]` on its own.
pub fn invoked_name() -> &'static str {
	static INVOKED: LazyLock<&'static str> = LazyLock::new(|| {
		let invoked_as_lk = std::env::args_os()
			.next()
			.as_deref()
			.and_then(|argv0| Path::new(argv0).file_stem())
			.is_some_and(|stem| stem == OsStr::new("lk"));
		if invoked_as_lk { "lk" } else { "leptoskit" }
	});
	&INVOKED
}

/// The debounce window for rebuilds in `leptoskit dev`.
pub const REBUILD_DEBOUNCE: Duration = Duration::from_millis(150);

use clap::CommandFactory;

#[cfg(test)]
mod flavor_tests {
	use super::*;

	#[test]
	fn flavour_alias_parses_as_flavor() {
		let cli = Cli::try_parse_from(["leptoskit", "--flavour", "staging", "targets"]).unwrap();
		assert_eq!(cli.flavor.as_deref(), Some("staging"));
	}

	#[test]
	fn refuses_server_and_remote_commands_by_flag_and_env() {
		let refused_args: [&[&str]; 8] = [
			&["leptoskit", "cloud", "status"],
			&["leptoskit", "infra", "graph"],
			&["leptoskit", "deploy"],
			&["leptoskit", "console", "serve", "--project", "."],
			&["leptoskit", "admin", "serve"],
			&[
				"leptoskit",
				"release",
				"evidence",
				"--input",
				"release.json",
				"--data",
				"data.json",
				"--out",
				"out",
			],
			&["leptoskit", "verify", "keygen", "--out", "key.pem"],
			&["leptoskit", "workspace", "check"],
		];

		for args in refused_args {
			// By flag
			let mut with_flag = vec![args[0], "--flavor", "staging"];
			with_flag.extend_from_slice(&args[1..]);
			let cli = Cli::try_parse_from(&with_flag).unwrap();
			let err = refuse_flavor_for_command(&cli.command, cli.flavor.as_deref())
				.unwrap_err()
				.to_string();
			assert!(err.contains("staging"), "{err}");
			assert!(err.contains("LEPTOSKIT_FLAVOR"), "{err}");

			// By environment variable
			let cli = Cli::try_parse_from(args).unwrap();
			let err = refuse_flavor_for_command(&cli.command, Some("staging"))
				.unwrap_err()
				.to_string();
			assert!(err.contains("staging"), "{err}");
			assert!(err.contains("LEPTOSKIT_FLAVOR"), "{err}");
		}

		// Allowed command succeeds.
		let build = Cli::try_parse_from(["leptoskit", "--flavor", "staging", "build"]).unwrap();
		assert!(refuse_flavor_for_command(&build.command, build.flavor.as_deref()).is_ok());
	}

	#[test]
	fn child_env_overrides_respects_existing_env_and_is_idempotent() {
		let temp = tempfile::tempdir().unwrap();
		std::fs::write(
			temp.path().join("leptoskit.toml"),
			r#"
[app]
name = "water"

[env]
API_URL = "https://water.example"
LOG_LEVEL = "info"

[flavors.staging]
env.API_URL = "https://staging.water.example"
"#,
		)
		.unwrap();

		let cli = Cli::try_parse_from(["leptoskit", "--flavor", "staging", "targets"]).unwrap();

		let result =
			child_env_overrides_from(&cli, Some("staging"), Some(temp.path()), &|key| match key {
				"LOG_LEVEL" => Some("debug".to_owned()),
				_ => None,
			});

		let second =
			child_env_overrides_from(&cli, Some("staging"), Some(temp.path()), &|key| match key {
				"LEPTOSKIT_FLAVOR" => Some("staging".to_owned()),
				"API_URL" => Some("https://staging.water.example".to_owned()),
				"LOG_LEVEL" => Some("debug".to_owned()),
				_ => None,
			});

		let overrides = result.unwrap();
		assert!(overrides.contains(&("LEPTOSKIT_FLAVOR".to_owned(), "staging".to_owned())));
		assert!(overrides.contains(&(
			"API_URL".to_owned(),
			"https://staging.water.example".to_owned()
		)));
		// Already set env var wins and is not overridden.
		assert!(!overrides.iter().any(|(k, _)| k == "LOG_LEVEL"));
		// Second pass finds nothing to do.
		assert!(second.unwrap().is_empty());
	}
}
