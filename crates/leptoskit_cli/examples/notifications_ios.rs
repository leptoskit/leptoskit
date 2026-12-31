//! Checks notifications in an app on an iOS simulator.
//! `setup/scripts/notifications_apple_check.sh` builds what this needs and runs
//! it on a Mac.
//!
//! It creates a simulator, generates an app with push on, and runs a UI test
//! from `fixtures/notifications_ios` that taps each notification:
//!
//! - By default, with the app open, in the background, and closed. The UI test
//!   asks this process for each push at the moment it needs it, and
//!   `send_apple_push` from `leptoskit_notifications` sends it with `simctl push`.
//! - With `--real-push`, with the app closed, for one push through Apple. This
//!   prints the simulator's own device token and waits for someone to push to it.
//!   It never sees the Apple key, which can be on another machine.

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::Context;
use anyhow::Result;
use axum::Router;
use axum::extract::Path as UrlPath;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use clap::Parser;
use leptoskit_config::default_package_id;

const APP: &str = "notifications_check";
const PLUGIN: &str = "leptoskit_plugin_notifications";

/// How long `--real-push` waits for the push, in seconds.
const REAL_PUSH_WAIT: u32 = 30 * 60;

#[derive(Debug, Parser)]
struct Args {
	/// The `leptoskit` CLI built from this checkout.
	#[arg(long)]
	cli: PathBuf,
	/// `leptoskit_notifications`' `send_apple_push` example, built.
	#[arg(long)]
	sender: PathBuf,
	/// A new directory for the app, the logs, and the test results.
	#[arg(long)]
	output: PathBuf,
	/// The app's bundle id. For `--real-push` it is the topic the push is sent
	/// to: one the key's team registered with Push Notifications.
	#[arg(long, default_value = "dev.leptoskit.notificationscheck")]
	bundle_id: String,
	/// Print the simulator's device token and wait for a push through Apple.
	#[arg(long)]
	real_push: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
	let args = Args::parse();
	let cli = args.cli.canonicalize().context("find the CLI")?;
	let sender = args.sender.canonicalize().context("find the sender")?;
	let sdk = Path::new(env!("CARGO_MANIFEST_DIR"))
		.join("../..")
		.canonicalize()?;
	anyhow::ensure!(
		!args.output.exists(),
		"{} already exists",
		args.output.display()
	);

	fs::create_dir_all(&args.output)?;
	let output = args.output.canonicalize()?;
	let app = output.join("app");
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
	let address = listener.local_addr()?;

	generate(&cli, &sdk, &app, &output, &args.bundle_id)?;
	write_ui_test(&app, &format!("http://{address}"))?;
	run(
		Command::new(&cli)
			.current_dir(&app)
			.args(["native", "prepare", "ios-simulator"]),
		&output.join("2-prepare.log"),
	)?;

	let simulator = Simulator::create()?;
	let requests = Router::new()
		.route("/simctl/{check}", get(push_with_simctl))
		.route("/token/{token}/{environment}", get(show_token))
		.route("/seen/{what}", get(show_seen))
		.with_state(Arc::new(Run {
			sender,
			output: output.clone(),
			udid: simulator.udid.clone(),
			bundle_id: args.bundle_id,
			real_push: args.real_push,
		}));
	let server = tokio::spawn(async move { axum::serve(listener, requests).await });
	let tested =
		tokio::task::block_in_place(|| run_ui_test(&app, &output, &simulator.udid, args.real_push));

	server.abort();
	tested?;

	if args.real_push {
		println!(
			"PASS: a push through Apple reached the closed app, and tapping it opened \
			 /checks/apple"
		);
	} else {
		println!("PASS: pushes arrive, and taps reach the app open, in the background, and closed");
	}

	Ok(())
}

/// Generates the app with the notifications plugin and the push entitlement,
/// and puts the check's guest in it.
fn generate(cli: &Path, sdk: &Path, app: &Path, output: &Path, bundle_id: &str) -> Result<()> {
	run(
		Command::new(cli)
			.args(["generate", "app"])
			.arg(app)
			.args(["--name", APP, "--platform", "ios", "--sdk-path"])
			.arg(sdk),
		&output.join("1-generate.log"),
	)?;

	edit_toml(&app.join("leptoskit.toml"), |config| {
		let native = table(config, "native")?;
		native.insert("package_id".into(), bundle_id.into());
		native
			.entry("plugins")
			.or_insert_with(|| toml::Value::Array(Vec::new()))
			.as_array_mut()
			.context("native.plugins is not an array")?
			.push("notifications".into());
		table(native, "ios")?.insert("aps-environment".into(), "development".into());

		Ok(())
	})?;

	// The generated plist spells out the id the app was generated with.
	let info = app.join("ios/Info.plist");
	let plist = fs::read_to_string(&info)?;
	let generated = format!("<string>{}</string>", default_package_id(APP));
	anyhow::ensure!(
		plist.contains(&generated),
		"{} does not name the generated bundle id",
		info.display()
	);
	fs::write(
		&info,
		plist.replace(&generated, "<string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>"),
	)?;

	let guest = app.join(format!("{APP}_app"));
	edit_toml(&guest.join("Cargo.toml"), |manifest| {
		let dependencies = table(manifest, "dependencies")?;
		dependencies.insert("serde_json".into(), "1".into());
		dependencies.insert(
			"futures".into(),
			toml::toml! {
				version = "0.3"
				features = ["executor"]
			}
			.into(),
		);

		for (package, feature) in [
			("leptoskit_bridge", "guest"),
			("leptoskit_notifications", "native"),
			(PLUGIN, "guest"),
		] {
			let mut dependency = sdk_crate(sdk, package)?;
			dependency.insert("features".into(), vec![feature].into());
			dependencies.insert(package.into(), dependency.into());
		}

		Ok(())
	})?;
	// The iOS app links the plugin's own code; the guest only calls it.
	edit_toml(&app.join("ios/Cargo.toml"), |manifest| {
		table(manifest, "dependencies")?.insert(PLUGIN.into(), sdk_crate(sdk, PLUGIN)?.into());

		Ok(())
	})?;
	fs::write(
		guest.join("src/lib.rs"),
		include_str!("../fixtures/notifications_ios/guest.rs"),
	)?;

	Ok(())
}

fn write_ui_test(app: &Path, server: &str) -> Result<()> {
	let source = include_str!("../fixtures/notifications_ios/AppUITests.swift")
		.replace("__SERVER__", server)
		.replace("__WAIT_SECONDS__", &REAL_PUSH_WAIT.to_string());
	fs::write(app.join("ios/AppUITests.swift"), source)?;

	Ok(())
}

fn run_ui_test(app: &Path, output: &Path, udid: &str, real_push: bool) -> Result<()> {
	const REAL_PUSH_TEST: &str = "testing:AppUITests/AppUITests/testRealPushWithTheAppClosed";

	run(
		Command::new("xcodebuild")
			// A nix shell's `LD` names a linker that rejects Xcode's flags.
			.env_remove("LD")
			.env_remove("LDPLUSPLUS")
			.current_dir(app)
			.args([
				"-project",
				".leptoskit/ios/Host.xcodeproj",
				"-scheme",
				"App",
				"-destination",
				&format!("platform=iOS Simulator,id={udid}"),
				"-derivedDataPath",
				utf8(&output.join("xcode"))?,
				"-resultBundlePath",
				utf8(&output.join("notifications.xcresult"))?,
				// Ad-hoc signing keeps the push entitlement, without which iOS
				// refuses to register the app for a device token.
				"CODE_SIGNING_ALLOWED=YES",
				"CODE_SIGN_IDENTITY=-",
				// The Rust library is built for Apple silicon alone.
				"ARCHS=arm64",
				&format!(
					"-{}-{REAL_PUSH_TEST}",
					if real_push { "only" } else { "skip" }
				),
				"test",
			]),
		&output.join("3-ui-test.log"),
	)
}

/// What the UI test's requests need.
struct Run {
	sender: PathBuf,
	output: PathBuf,
	udid: String,
	bundle_id: String,
	real_push: bool,
}

async fn push_with_simctl(
	State(run): State<Arc<Run>>,
	UrlPath(check): UrlPath<String>,
) -> (StatusCode, String) {
	let sent = tokio::task::block_in_place(|| {
		// `simctl push` succeeds for an app that isn't there.
		simctl(&["get_app_container", &run.udid, &run.bundle_id])?;

		Command::new(&run.sender)
			.args(["simctl", "--simulator", &run.udid])
			.args(["--bundle-id", &run.bundle_id, "--check", &check])
			.output()
			.context("run the sender")
	});

	match sent {
		Ok(sent) if sent.status.success() => (StatusCode::OK, "sent".to_owned()),
		Ok(sent) => (
			StatusCode::BAD_GATEWAY,
			String::from_utf8_lossy(&sent.stderr).into_owned(),
		),
		Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")),
	}
}

/// The app is closed and waiting: says where to push, and keeps the token in
/// `device-token` for a script that sends from this Mac.
async fn show_token(
	State(run): State<Arc<Run>>,
	UrlPath((token, environment)): UrlPath<(String, String)>,
) -> (StatusCode, String) {
	println!(
		"\nThe app is closed and waits up to {} minutes for one push.\n  device token: \
		 {token}\n  environment:  {environment}\n  topic:        {}\n",
		REAL_PUSH_WAIT / 60,
		run.bundle_id
	);

	answer(fs::write(run.output.join("device-token"), token).map_err(Into::into))
}

/// What the UI test sees, kept as a screenshot when the push is a real one.
async fn show_seen(
	State(run): State<Arc<Run>>,
	UrlPath(what): UrlPath<String>,
) -> (StatusCode, String) {
	if !run.real_push {
		return (StatusCode::OK, String::new());
	}

	let shown = tokio::task::block_in_place(|| {
		let path = run.output.join(format!("{what}.png"));
		simctl(&["io", &run.udid, "screenshot", utf8(&path)?])?;
		println!("The notification was {what}: {}", path.display());

		Ok(())
	});

	answer(shown)
}

fn answer(done: Result<()>) -> (StatusCode, String) {
	match done {
		Ok(()) => (StatusCode::OK, String::new()),
		Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")),
	}
}

/// A simulator made for this run, so the app starts with no permission granted
/// and nothing else on the Mac is replaced. It is deleted when the run ends.
struct Simulator {
	udid: String,
}

impl Simulator {
	/// Creates and boots the newest iPhone this Mac's Xcode has.
	fn create() -> Result<Self> {
		let list = simctl(&["list", "devices", "available", "--json"])?;
		let (kind, runtime) = newest_iphone(&serde_json::from_str(&list)?)
			.context("Xcode has no iPhone simulator: install an iOS platform in its settings")?;
		let udid = simctl(&["create", "LeptosKit notifications check", &kind, &runtime])?;
		let simulator = Self {
			udid: udid.trim().to_owned(),
		};
		println!(
			"Booting a new simulator: {kind}, {runtime}\nIt is deleted when this ends. If you \
			 stop this early, delete it with `xcrun simctl delete {}`.",
			simulator.udid
		);
		simctl(&["bootstatus", &simulator.udid, "-b"])?;

		Ok(simulator)
	}
}

impl Drop for Simulator {
	fn drop(&mut self) {
		let deleted =
			simctl(&["shutdown", &self.udid]).and_then(|_| simctl(&["delete", &self.udid]));

		if let Err(error) = deleted {
			eprintln!("could not delete the simulator {}: {error}", self.udid);
		}
	}
}

/// The device type and runtime of the last iPhone in the newest iOS runtime,
/// from `simctl list devices available --json`.
fn newest_iphone(list: &serde_json::Value) -> Option<(String, String)> {
	list["devices"]
		.as_object()?
		.iter()
		.filter_map(|(runtime, devices)| {
			let version: Vec<u32> = runtime
				.split_once("SimRuntime.iOS-")?
				.1
				.split('-')
				.map_while(|part| part.parse().ok())
				.collect();
			let kind = devices
				.as_array()?
				.iter()
				.filter_map(|device| device["deviceTypeIdentifier"].as_str())
				.rfind(|kind| kind.contains("iPhone"))?;

			Some((version, kind.to_owned(), runtime.clone()))
		})
		.max_by(|left, right| left.0.cmp(&right.0))
		.map(|(_, kind, runtime)| (kind, runtime))
}

fn simctl(arguments: &[&str]) -> Result<String> {
	let answered = Command::new("xcrun")
		.arg("simctl")
		.args(arguments)
		.output()
		.context("run xcrun simctl")?;
	anyhow::ensure!(
		answered.status.success(),
		"simctl {} failed: {}",
		arguments.join(" "),
		String::from_utf8_lossy(&answered.stderr)
	);

	Ok(String::from_utf8(answered.stdout)?)
}

/// Runs a step with its output in `log`, and shows the end of it on failure.
fn run(command: &mut Command, log: &Path) -> Result<()> {
	println!("Running {}", log.display());
	let file = fs::File::create(log)?;
	let status = command
		.stdout(Stdio::from(file.try_clone()?))
		.stderr(Stdio::from(file))
		.status()
		.with_context(|| format!("start {}", command.get_program().display()))?;

	if !status.success() {
		let written = String::from_utf8_lossy(&fs::read(log)?).into_owned();
		let lines: Vec<&str> = written.lines().collect();
		let end = lines[lines.len().saturating_sub(60)..].join("\n");
		anyhow::bail!("{status}; the end of {}:\n{end}", log.display());
	}

	Ok(())
}

fn edit_toml(path: &Path, edit: impl FnOnce(&mut toml::Table) -> Result<()>) -> Result<()> {
	let mut document = toml::from_str(&fs::read_to_string(path)?)?;
	edit(&mut document)?;
	fs::write(path, toml::to_string_pretty(&document)?)?;

	Ok(())
}

/// A dependency on one of this checkout's crates.
fn sdk_crate(sdk: &Path, package: &str) -> Result<toml::Table> {
	let mut dependency = toml::Table::new();
	dependency.insert(
		"path".into(),
		utf8(&sdk.join("crates").join(package))?.into(),
	);

	Ok(dependency)
}

/// The table at `name`, made when there is none.
fn table<'a>(parent: &'a mut toml::Table, name: &str) -> Result<&'a mut toml::Table> {
	parent
		.entry(name)
		.or_insert_with(|| toml::Table::new().into())
		.as_table_mut()
		.with_context(|| format!("{name} is not a table"))
}

fn utf8(path: &Path) -> Result<&str> {
	path.to_str().context("the path is not UTF-8")
}
