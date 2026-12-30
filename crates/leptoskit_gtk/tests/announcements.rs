//! What a live region says reaches a screen reader over the accessibility bus.
//! A session may have no such bus, and an app has to run there too. GTK looks
//! for the bus once in a process, so each case is a process of its own.
#![cfg(all(target_os = "linux", not(target_env = "ohos")))]

use std::cell::RefCell;
use std::ffi::OsString;
use std::process::Command;
use std::process::ExitStatus;
use std::rc::Rc;
use std::time::Duration;
use std::time::Instant;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use leptoskit_gtk::GtkBackend;
use leptoskit_gtk::gtk;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::Alert;
use leptoskit_native::components::View;

const APP: &str = "an_app_with_an_alert";
const ALERT: &str = "The budget was not saved";
const PATIENCE: Duration = Duration::from_secs(20);

/// Waits until `done`, or until patience runs out.
fn wait(mut done: impl FnMut() -> bool) {
	let start = Instant::now();

	while !done() && start.elapsed() < PATIENCE {
		std::thread::sleep(Duration::from_millis(5));
	}
}

/// [`wait`], with the main loop running. One thread at a time may.
fn run(mut done: impl FnMut() -> bool) {
	let main = glib::MainContext::default();
	wait(|| {
		main.iteration(false);
		done()
	});
}

/// Where the display is, as the environment says it. A plain `cargo test` may
/// have none, and GTK needs one.
fn display() -> Vec<(&'static str, OsString)> {
	["DISPLAY", "WAYLAND_DISPLAY"]
		.into_iter()
		.filter_map(|name| Some((name, std::env::var_os(name)?)))
		.collect()
}

/// Runs [`an_app_with_an_alert`] in a process whose accessibility bus is at
/// `bus`. With an empty address GTK looks for no other.
fn app(display: &[(&str, OsString)], bus: &str) -> ExitStatus {
	let mut app = Command::new(std::env::current_exe().unwrap())
		.args(["--exact", APP, "--ignored", "--nocapture"])
		.envs(display.iter().cloned())
		.env("AT_SPI_BUS_ADDRESS", bus)
		.env_remove("GTK_A11Y")
		.spawn()
		.unwrap();
	let mut status = None;
	wait(|| {
		status = app.try_wait().unwrap();
		status.is_some()
	});

	status.unwrap_or_else(|| {
		app.kill().unwrap();
		app.wait().unwrap()
	})
}

#[test]
#[ignore = "the other test runs it, with and without a bus"]
fn an_app_with_an_alert() {
	gtk::init().unwrap();
	let mut surface = NativeSurface::new(GtkBackend::new());
	surface.set_viewport(320.0, 200.0);
	let screen = |alert: bool| View().children(alert.then(|| Alert(ALERT)));
	surface.set_root(&screen(false));
	let root = surface.root().unwrap();
	let window = surface
		.backend()
		.open_window(root, "Alert", 320, 200)
		.unwrap();
	run(|| window.is_mapped());
	assert!(window.is_mapped());

	surface.set_root(&screen(true));
	let shown = Instant::now();
	run(|| shown.elapsed() > Duration::from_millis(500));
}

#[test]
fn an_app_announces_an_alert_and_runs_where_nobody_can_hear_it() {
	// A test bus takes the display out of this process's environment.
	let display = display();

	if display.is_empty() {
		return;
	}

	assert_eq!(heard(&display), [ALERT]);

	let status = app(&display, "");
	assert!(
		status.success(),
		"without a bus, the app ended with {status}"
	);
}

/// What the app announces on an accessibility bus.
fn heard(display: &[(&str, OsString)]) -> Vec<String> {
	let bus = gio::TestDBus::new(gio::TestDBusFlags::NONE);
	bus.up();
	let address = bus.bus_address().unwrap();
	let reader = gio::DBusConnection::for_address_sync(
		&address,
		gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
			| gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
		None,
		gio::Cancellable::NONE,
	)
	.unwrap();
	let heard = Rc::new(RefCell::new(Vec::new()));
	let said = Rc::clone(&heard);
	let subscription = reader.signal_subscribe(
		None,
		Some("org.a11y.atspi.Event.Object"),
		Some("Announcement"),
		None,
		None,
		gio::DBusSignalFlags::NONE,
		move |_, _, _, _, _, event| {
			let text = event.child_value(3).as_variant();
			said.borrow_mut()
				.extend(text.and_then(|text| text.get::<String>()));
		},
	);

	let status = app(display, &address);
	run(|| !heard.borrow().is_empty());
	reader.signal_unsubscribe(subscription);
	bus.stop();
	assert!(status.success(), "with a bus, the app ended with {status}");
	heard.take()
}
