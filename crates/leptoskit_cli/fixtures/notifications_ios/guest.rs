//! The app the iOS notification check taps: it asks for permission on a
//! button, shows the device token Apple gave it, and shows the last thing
//! `leptoskit_notifications` said the device received.
//!
//! Every push the check sends names itself in its data's `check` and links to
//! `/checks/<name>`, so each line here says which push it is about.
#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::fmt::Display;

use futures::executor::LocalPool;
use futures::task::LocalSpawnExt;
use leptoskit_notifications::native::Receiver;
use leptoskit_notifications::receive::Received;
use leptoskit_plugin_notifications::ApsEnvironment;
use leptoskit_plugin_notifications::Permission;
use leptoskit_plugin_notifications::RemoteState;
use leptoskit_plugin_notifications::guest::Notifications;

const ROOT: i64 = 1;
const PUSH: i64 = 2;
const RECEIVED: i64 = 3;
const TURN_ON: i64 = 4;

const VIEW: i32 = 0;
const TEXT: i32 = 1;
const BUTTON: i32 = 6;
const PRESSED: i32 = 0;

/// How often the app asks for a token before it says there is none. Each ask
/// waits for Apple's answer, and a new simulator takes a while to get one.
const TOKEN_ATTEMPTS: usize = 6;

#[link(wasm_import_module = "leptoskit")]
unsafe extern "C" {
	fn node_create(id: i64, kind: i32);
	fn node_set_props(id: i64, pointer: *const u8, length: usize);
	fn node_insert(parent: i64, child: i64, index: i32);
	fn commit();
}

thread_local! {
	static EXECUTOR: RefCell<LocalPool> = RefCell::new(LocalPool::new());
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	unsafe {
		node_create(ROOT, VIEW);
	}
	props(
		ROOT,
		&serde_json::json!({ "style": {
			"width": {"Percent": 1.0}, "height": {"Percent": 1.0},
			"padding": {
				"left": {"Points": 20.0}, "right": {"Points": 20.0},
				"top": {"Points": 80.0}, "bottom": {"Points": 20.0},
			},
		} }),
	);

	for (index, (node, kind)) in (0..).zip([(PUSH, TEXT), (RECEIVED, TEXT), (TURN_ON, BUTTON)]) {
		unsafe {
			node_create(node, kind);
			node_insert(ROOT, node, index);
		}
	}

	show(PUSH, "Push: off");
	show(RECEIVED, "Received: nothing");
	show(TURN_ON, "Turn on notifications");
	spawn(receive());
}

#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, _pointer: i32, _length: i32) -> i32 {
	if node != TURN_ON || kind != PRESSED {
		return 0;
	}

	spawn(turn_on());

	1
}

/// The host calls this after each plugin reply.
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_poll() {
	EXECUTOR.with_borrow_mut(LocalPool::run_until_stalled);
}

/// Shows each thing the device receives, for as long as the app runs.
async fn receive() {
	let mut receiver = Receiver::new();

	loop {
		match receiver.next().await {
			Ok(received) => show(RECEIVED, &received_line(&received)),
			Err(error) => return show(RECEIVED, &format!("Received: {error}")),
		}
	}
}

/// What was received, as the UI test compares it: the route is the app's own
/// screen for the tap, and a tap that started the app says so.
fn received_line(received: &Received) -> String {
	let check = |data: &serde_json::Map<String, serde_json::Value>| {
		data.get("check")
			.and_then(serde_json::Value::as_str)
			.unwrap_or("unnamed")
			.to_owned()
	};

	match received {
		Received::Opened(opened) => {
			format!(
				"Tapped: {} at {}{}",
				check(&opened.data),
				opened.route("/inbox"),
				if opened.launched {
					", which started the app"
				} else {
					""
				}
			)
		}
		Received::Shown(shown) => format!("Shown: {}", check(&shown.data)),
		Received::Data(message) => format!("Data: {}", check(&message.data)),
	}
}

/// Asks for permission, then for the token Apple gives this app here.
async fn turn_on() {
	show(PUSH, "Push: asking");

	let line = match token().await {
		Ok(line) => line,
		Err(error) => format!("Push: failed, {error}"),
	};

	show(PUSH, &line);
}

async fn token() -> Result<String, leptoskit_bridge::Error> {
	let notifications = Notifications::new()?;
	let permission = notifications.request_permission().await?;

	if permission != Permission::Granted {
		return Ok(format!("Push: permission is {permission:?}"));
	}

	show(PUSH, "Push: allowed");

	for _ in 0..TOKEN_ATTEMPTS {
		match notifications.register_remote().await?.state() {
			RemoteState::Token(token) => {
				let server = match notifications.aps_environment().await? {
					ApsEnvironment::Development => "sandbox",
					ApsEnvironment::Production => "production",
					ApsEnvironment::Unknown => "unknown",
				};

				return Ok(format!("Token: {} {server}", token.as_str()));
			}
			RemoteState::Failed(reason) => return Ok(format!("Push: Apple refused, {reason}")),
			RemoteState::None | RemoteState::Unconfirmed | RemoteState::FcmToken(_) => {}
		}
	}

	Ok("Push: Apple gave no token".to_owned())
}

fn spawn(task: impl Future<Output = ()> + 'static) {
	EXECUTOR.with_borrow(|executor| {
		executor
			.spawner()
			.spawn_local(task)
			.expect("the executor lives as long as the app");
	});
	leptoskit_poll();
}

fn show(node: i64, text: impl Display) {
	let text = text.to_string();
	props(
		node,
		&serde_json::json!({
			"text": text,
			"accessibility_label": text,
			"style": { "width": {"Percent": 1.0}, "height": {"Points": 80.0}, "flex_shrink": 0.0 },
		}),
	);
	unsafe {
		commit();
	}
}

fn props(node: i64, value: &serde_json::Value) {
	let bytes = serde_json::to_vec(value).expect("the properties are plain JSON");
	// The host copies these bytes before it returns.
	unsafe {
		node_set_props(node, bytes.as_ptr(), bytes.len());
	}
}
