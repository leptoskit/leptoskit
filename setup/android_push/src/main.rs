//! Does Google Play services still deliver a push to a closed Android app
//! that has no Firebase project? Google documents this route for browsers
//! only, so this asks it every week: LeptosKit's own notifications service
//! sends, Google delivers, and an emulator receives.
//!
//! `android_push <serial> <app.apk> <out-folder>`

mod phone;
mod server;

use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use phone::Phone;
use serde_json::Value;
use serde_json::json;
use server::Server;

const APP: &str = "dev.leptoskit.pushcheck";
const ROUTE: &str = "/check/tapped";

/// A phone that has only just started doesn't always answer the first time.
const REGISTER_TRIES: usize = 8;
const BETWEEN_TRIES: Duration = Duration::from_secs(10);
/// Longer than the plugin waits for Play services before it answers.
const REGISTER_LIMIT: Duration = Duration::from_secs(25);
const ARRIVAL_LIMIT: Duration = Duration::from_secs(60);
const TAP_LIMIT: Duration = Duration::from_secs(8);
const TAPS: usize = 3;

/// Google refuses some new addresses for up to about ten seconds. The
/// notifications service's rule: a 404 or 410 for an address that has never
/// taken a push is tried again after these waits.
const NEW_ADDRESS_WAITS: [u64; 5] = [2, 4, 8, 16, 30];

/// What the plugin answers when it has an address, and when Play services
/// said nothing in time.
const WEB_PUSH: i64 = 5;
const UNCONFIRMED: i64 = 3;

type Outcome = Result<String, String>;

struct Check {
	phone: Phone,
	server: Server,
}

async fn rest(seconds: u64) {
	tokio::time::sleep(Duration::from_secs(seconds)).await;
}

impl Check {
	/// Asks the plugin for an address, or with `replace` for a new one, and
	/// answers it as the subscription a server is given.
	async fn ask_for_an_address(&self, replace: bool) -> Result<Value, String> {
		let mut why = "the app didn't start".to_owned();

		for _ in 0..REGISTER_TRIES {
			let mark = self.phone.mark();
			self.phone.shell(&format!(
				"am start -W -n {APP}/.MainActivity --ez replace {replace} --es vapid {}",
				self.server.vapid_public
			));
			let answer = self
				.phone
				.wait(mark, REGISTER_LIMIT, |line| line["event"] == "registered")
				.await
				.unwrap_or_default();

			match (answer["state"].as_i64(), answer["said"].as_str()) {
				(Some(WEB_PUSH), Some(endpoint)) => {
					return Ok(json!({
						"endpoint": endpoint,
						"keys": { "p256dh": answer["p256dh"], "auth": answer["auth"] },
					}));
				}
				(Some(UNCONFIRMED), _) => "Play services didn't answer".clone_into(&mut why),
				(_, Some(said)) => said.clone_into(&mut why),
				_ => {}
			}

			tokio::time::sleep(BETWEEN_TRIES).await;
		}

		Err(format!(
			"{REGISTER_TRIES} tries gave no address; the last: {why}"
		))
	}

	/// Registers, enrolls, and sends until Google takes one.
	async fn register(&self, replace: bool) -> Outcome {
		let subscription = self.ask_for_an_address(replace).await?;
		let mut waited = 0;

		for wait in [0].into_iter().chain(NEW_ADDRESS_WAITS) {
			rest(wait).await;
			waited += wait;
			// Enrolling again brings back an address the service has given
			// up on.
			self.server.enroll(&subscription).await?;
			let said = self.server.send("Registered", ROUTE).await?;

			if said.accepted() {
				return Ok(format!(
					"Google took the first push {waited} s after registering"
				));
			}

			if !said.gone() {
				return Err(format!("Google refused a push to the new address: {said}"));
			}
		}

		Err(format!(
			"Google still refuses the new address after {waited} s"
		))
	}

	/// Closes the app, sends, and wants the push to arrive. An address that
	/// has gone dead is replaced once, as an app does when it next opens.
	async fn arrives_after(&self, title: &str, close: impl AsyncFn() -> Outcome) -> Outcome {
		let closed = close().await?;
		let said = self.server.send(title, ROUTE).await?;

		let closed = if said.gone() {
			self.register(true).await?;
			let closed = close().await?;
			let said = self.server.send(title, ROUTE).await?;

			if !said.accepted() {
				return Err(format!("Google refused a push twice: {said}"));
			}

			closed + ", after a new address"
		} else if said.accepted() {
			closed
		} else {
			return Err(format!("Google refused the push: {said}"));
		};

		if self.phone.shows(title, ARRIVAL_LIMIT).await {
			Ok(closed)
		} else {
			Err("Google took the push, and no notification appeared in 60 s".into())
		}
	}

	fn open(&self) {
		self.phone
			.shell(&format!("am start -W -n {APP}/.MainActivity"));
	}

	async fn swiped_away(&self) -> Outcome {
		self.open();
		self.phone.swipe_away(APP).await;

		if self.phone.lists(APP) {
			return Err("the test couldn't swipe the app away".into());
		}

		self.killed().await
	}

	/// Ends the app's process, as Android does when it wants the memory. Not
	/// a force-stop, after which no app gets pushes.
	async fn killed(&self) -> Outcome {
		for _ in 0..20 {
			self.phone.shell("input keyevent KEYCODE_HOME");
			rest(1).await;
			self.phone.shell(&format!("am kill {APP}"));

			if !self.phone.is_running(APP) {
				return Ok("the app wasn't running".into());
			}
		}

		Err("the test couldn't end the app's process".into())
	}

	async fn opens_when_tapped(&self) -> Outcome {
		let title = "Tap me";
		// The app clears its notifications when it opens. Android folds a
		// pile of them into one, and a tap would only unfold it.
		self.open();
		self.arrives_after(title, || self.killed()).await?;
		self.killed().await?;
		let mark = self.phone.mark();

		// A shade that is still moving swallows a tap, so look again.
		for _ in 0..TAPS {
			let Some(place) = self.phone.find_notification(title).await else {
				return Err("the notification isn't on the screen".into());
			};

			self.phone.tap(place);
			let opened = self
				.phone
				.wait(mark, TAP_LIMIT, |line| line["event"] == "opened")
				.await;

			if let Some(opened) = opened {
				return match opened["route"].as_str() {
					Some(ROUTE) => Ok(format!("it opened {ROUTE}")),
					other => Err(format!("it opened {other:?}, not {ROUTE}")),
				};
			}
		}

		Err(format!("{TAPS} taps on the notification opened nothing"))
	}
}

/// What each step found, for the terminal and the run's summary.
struct Report {
	play_services: String,
	android: String,
	steps: Vec<(&'static str, Outcome)>,
	out: PathBuf,
}

impl Report {
	/// Keeps a step's outcome, and answers whether it passed.
	fn add(&mut self, check: &Check, step: &'static str, outcome: Outcome) -> bool {
		let passed = outcome.is_ok();

		match &outcome {
			Ok(told) => println!("ok      {step}: {told}"),
			Err(why) => {
				println!("BROKEN  {step}: {why}");
				check.phone.screenshot("broken");
			}
		}

		self.steps.push((step, outcome));
		self.save();
		check.phone.save_log();
		passed
	}

	fn save(&self) {
		let mut page = String::from("## Android push without Firebase\n\n");
		let broken = self.steps.iter().find(|(_, outcome)| outcome.is_err());

		if let Some((step, Err(why))) = broken {
			let _ = writeln!(page, "**Broken: {step}.** {why}.\n");
		}

		let _ = writeln!(
			page,
			"Google Play services **{}** on Android {}.\n\n| Step | Result |\n| --- | --- |",
			self.play_services, self.android
		);

		for (step, outcome) in &self.steps {
			let (mark, told) = match outcome {
				Ok(told) => ("✅", told),
				Err(why) => ("❌", why),
			};
			let _ = writeln!(page, "| {step} | {mark} {told} |");
		}

		let _ = std::fs::write(self.out.join("summary.md"), page);
	}
}

/// Runs the steps in order. Without an address nothing else can be asked;
/// the others don't depend on each other.
async fn run(check: &Check, report: &mut Report) -> bool {
	let registered = check.register(false).await;

	if !report.add(
		check,
		"An app registers with no Firebase project",
		registered,
	) {
		return false;
	}

	let swiped = check
		.arrives_after("Swiped away", || check.swiped_away())
		.await;
	let swiped = report.add(check, "A push arrives after the app is swiped away", swiped);
	let killed = check.arrives_after("Killed", || check.killed()).await;
	let killed = report.add(
		check,
		"A push arrives after the app's process is killed",
		killed,
	);
	let tapped = check.opens_when_tapped().await;
	let tapped = report.add(
		check,
		"Tapping the notification opens the right screen",
		tapped,
	);

	swiped && killed && tapped
}

fn install(phone: &Phone, apk: &str) -> Result<(), String> {
	let said = phone.adb(&["install", "-r", apk]);

	if !said.contains("Success") {
		return Err(said);
	}

	phone.shell(&format!(
		"pm grant {APP} android.permission.POST_NOTIFICATIONS"
	));
	// "System isn't responding" is a slow computer talking, and it covers
	// the screen.
	phone.shell("settings put global hide_error_dialogs 1");
	Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let [serial, apk, out] = args.as_slice() else {
		eprintln!("usage: android_push <serial> <app.apk> <out-folder>");
		return ExitCode::from(2);
	};
	let out = Path::new(out).to_path_buf();
	let check = Check {
		phone: Phone::new(serial.clone(), out.clone()),
		server: Server::start().await,
	};

	if let Err(why) = install(&check.phone, apk) {
		eprintln!("The test app didn't install, so nothing was learned about Google: {why}");
		return ExitCode::from(2);
	}

	let mut report = Report {
		play_services: check.phone.play_services(),
		android: check.phone.shell("getprop ro.build.version.release"),
		steps: Vec::new(),
		out,
	};
	println!("Google Play services {}", report.play_services);

	if run(&check, &mut report).await {
		ExitCode::SUCCESS
	} else {
		ExitCode::FAILURE
	}
}
