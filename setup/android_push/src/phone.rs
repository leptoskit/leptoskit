//! The phone, over `adb`, and what the test app says in its log.

use std::collections::HashSet;
use std::io::BufRead as _;
use std::io::BufReader;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;

/// Between losing the phone's log and asking for it again.
const RECONNECT: Duration = Duration::from_millis(500);
const BETWEEN_LOOKS: Duration = Duration::from_millis(50);
/// How long the screen takes to settle after it is touched or opened.
const SETTLE: Duration = Duration::from_secs(2);
const SHADE_LOOKS: usize = 10;

pub struct Phone {
	serial: String,
	events: Arc<Mutex<Vec<Value>>>,
	out: PathBuf,
}

/// Reads the app's log for as long as this process lives. `logcat` ends when
/// the connection drops, so it is started again, and lines it repeats are
/// dropped.
fn follow(serial: &str, events: &Mutex<Vec<Value>>) {
	let mut known = HashSet::new();

	loop {
		let child = Command::new("adb")
			.args(["-s", serial, "logcat", "-v", "raw", "-s", "PUSHCHECK:I"])
			.stdout(Stdio::piped())
			.stderr(Stdio::null())
			.spawn();
		let Ok(mut child) = child else {
			return;
		};

		if let Some(output) = child.stdout.take() {
			for line in BufReader::new(output).lines().map_while(Result::ok) {
				let Ok(event) = serde_json::from_str(&line) else {
					continue;
				};

				if known.insert(line) {
					events.lock().expect("no one panics here").push(event);
				}
			}
		}

		let _ = child.wait();
		std::thread::sleep(RECONNECT);
	}
}

impl Phone {
	pub fn new(serial: String, out: PathBuf) -> Self {
		let events = Arc::new(Mutex::new(Vec::new()));
		let (phone, heard) = (serial.clone(), events.clone());

		std::thread::spawn(move || follow(&phone, &heard));
		Self {
			serial,
			events,
			out,
		}
	}

	/// Runs `adb`, answering its output, error text included.
	pub fn adb(&self, args: &[&str]) -> String {
		let output = Command::new("adb")
			.args(["-s", &self.serial])
			.args(args)
			.stdin(Stdio::null())
			.output()
			.expect("adb runs");
		let (said, wrong) = (&output.stdout, &output.stderr);
		let text = String::from_utf8_lossy(said) + String::from_utf8_lossy(wrong);

		text.replace('\r', "").trim().to_owned()
	}

	pub fn shell(&self, command: &str) -> String {
		self.adb(&["shell", command])
	}

	/// The Google Play services version, which is what this check is about.
	pub fn play_services(&self) -> String {
		self.shell("dumpsys package com.google.android.gms")
			.split_whitespace()
			.find_map(|word| word.strip_prefix("versionName="))
			.unwrap_or("none")
			.to_owned()
	}

	pub fn is_running(&self, app: &str) -> bool {
		!self.shell(&format!("pidof {app}")).is_empty()
	}

	/// Where the log is now, for [`Phone::wait`] to look after.
	pub fn mark(&self) -> usize {
		self.events.lock().expect("no one panics here").len()
	}

	/// Waits for an event after `mark` that `wanted` takes.
	pub async fn wait(
		&self,
		mark: usize,
		limit: Duration,
		wanted: impl Fn(&Value) -> bool,
	) -> Option<Value> {
		let deadline = Instant::now() + limit;

		loop {
			let found = self.events.lock().expect("no one panics here")[mark..]
				.iter()
				.find(|event| wanted(event))
				.cloned();

			if found.is_some() || Instant::now() >= deadline {
				return found;
			}

			tokio::time::sleep(BETWEEN_LOOKS).await;
		}
	}

	/// Waits for a notification with this title. The system's own list says,
	/// so nothing in the app has to.
	pub async fn shows(&self, title: &str, limit: Duration) -> bool {
		let deadline = Instant::now() + limit;
		let wanted = format!("android.title=String ({title})");

		loop {
			if self
				.shell("dumpsys notification --noredact")
				.contains(&wanted)
			{
				return true;
			}

			if Instant::now() >= deadline {
				return false;
			}

			tokio::time::sleep(BETWEEN_LOOKS).await;
		}
	}

	pub fn screenshot(&self, name: &str) {
		let picture = Command::new("adb")
			.args(["-s", &self.serial, "exec-out", "screencap", "-p"])
			.output();

		if let Ok(picture) = picture {
			let _ = std::fs::write(self.out.join(format!("{name}.png")), picture.stdout);
		}
	}

	/// The middle of the first thing on screen whose text is `text`.
	fn find(&self, text: &str) -> Option<(i32, i32)> {
		self.shell("uiautomator dump /sdcard/ui.xml");
		let page = self.shell("cat /sdcard/ui.xml");
		let node = page
			.split("<node")
			.find(|node| node.contains(&format!("text=\"{text}\"")))?;
		let bounds = node.split("bounds=\"").nth(1)?.split('"').next()?;

		match numbers(bounds)[..] {
			[left, top, right, bottom] => {
				Some((i32::midpoint(left, right), i32::midpoint(top, bottom)))
			}
			_ => None,
		}
	}

	/// Opens the notification shade and finds `text` in it. A phone that is
	/// still busy takes a few tries.
	pub async fn find_notification(&self, text: &str) -> Option<(i32, i32)> {
		for _ in 0..SHADE_LOOKS {
			self.shell("cmd statusbar expand-notifications");
			tokio::time::sleep(SETTLE).await;

			if let Some(place) = self.find(text) {
				return Some(place);
			}
		}

		None
	}

	pub fn tap(&self, (x, y): (i32, i32)) {
		self.shell(&format!("input tap {x} {y}"));
	}

	/// Whether the recent apps list has `app` in it.
	pub fn lists(&self, app: &str) -> bool {
		self.recent_task(app).is_some()
	}

	fn recent_task(&self, app: &str) -> Option<String> {
		self.shell("dumpsys activity recents")
			.lines()
			.find(|line| line.contains("* Recent #") && line.contains(app))
			.map(str::to_owned)
	}

	/// Swipes `app` out of the recent apps list. When the swipe misses, its
	/// task is removed by number, which is what the swipe does.
	pub async fn swipe_away(&self, app: &str) {
		self.shell("input keyevent KEYCODE_APP_SWITCH");
		tokio::time::sleep(SETTLE).await;
		let size = numbers(&self.shell("wm size"));

		if let [width, height, ..] = size[..] {
			let (middle, half, top) = (width / 2, height / 2, height / 20);
			self.shell(&format!("input swipe {middle} {half} {middle} {top} 150"));
			tokio::time::sleep(SETTLE).await;
		}

		if let Some(task) = self.recent_task(app) {
			let id = task
				.split('#')
				.nth(2)
				.and_then(|rest| rest.split(' ').next());
			self.shell(&format!("am stack remove {}", id.unwrap_or_default()));
			tokio::time::sleep(SETTLE).await;
		}
	}

	/// Saves what the app logged, with addresses and keys taken out.
	pub fn save_log(&self) {
		let mut events = self.events.lock().expect("no one panics here").clone();

		for event in &mut events {
			if event["p256dh"].is_string() {
				for secret in ["said", "p256dh", "auth"] {
					event[secret] = "<removed>".into();
				}
			}
		}

		let lines: Vec<_> = events.iter().map(Value::to_string).collect();
		let _ = std::fs::write(self.out.join("app-events.jsonl"), lines.join("\n"));
	}
}

fn numbers(text: &str) -> Vec<i32> {
	text.split(|c: char| !c.is_ascii_digit())
		.filter_map(|part| part.parse().ok())
		.collect()
}
