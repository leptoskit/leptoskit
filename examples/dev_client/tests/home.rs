//! The join screen accepts a local dev address and refuses anything else.

use std::sync::Arc;
use std::sync::Mutex;

use dev_client::home::Session;
use dev_client::home::home;
use leptoskit::prelude::RwSignal;
use leptoskit_plugin_dev_client::Error;
use leptoskit_router::Routable;
use leptoskit_testing::Finder;
use leptoskit_testing::Queries;
use leptoskit_testing::WidgetTester;

/// A phone that can't read a code.
const NO_READER: Result<&str, Error> = Err(Error::Unavailable);

fn open(
	initial: &str,
	connected: &Arc<Mutex<Vec<String>>>,
	scanned: Result<&'static str, Error>,
) -> WidgetTester {
	let address = RwSignal::new(initial.to_owned());
	let status = RwSignal::new(String::new());
	let connected = Arc::clone(connected);
	WidgetTester::new(
		move || {
			let connected = Arc::clone(&connected);
			home(Session {
				platform: "android",
				address,
				status,
				connect: Arc::new(move |url| connected.lock().unwrap().push(url)),
				scan: Arc::new(move || scanned.map(str::to_owned)),
			})
		},
		390.0,
		844.0,
	)
	.unwrap()
}

#[test]
fn connecting_an_empty_field_explains_what_to_enter() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open("", &connected, NO_READER);
	tester.tap(&Finder::text("Connect")).unwrap();
	tester
		.get_by_text("Enter the address from leptoskit dev")
		.unwrap();
	assert!(connected.lock().unwrap().is_empty());
}

#[test]
fn connecting_a_local_address_waits_for_the_guest() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open(
		"http://192.168.1.20:43123/_leptoskit/dev/run-token",
		&connected,
		NO_READER,
	);
	tester.tap(&Finder::text("Connect")).unwrap();
	tester.get_by_text("Waiting for the app…").unwrap();
	assert_eq!(
		connected.lock().unwrap().as_slice(),
		["http://192.168.1.20:43123/_leptoskit/dev/run-token/android/guest"]
	);
}

#[test]
fn a_public_address_without_https_is_refused() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open(
		"http://8.8.8.8:43123/_leptoskit/dev/run-token",
		&connected,
		NO_READER,
	);
	tester.tap(&Finder::text("Connect")).unwrap();
	tester
		.get_by_text("The address must be on this network, or start with https://")
		.unwrap();
	assert!(connected.lock().unwrap().is_empty());
}

#[test]
fn scanning_a_code_connects_with_its_address() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open(
		"",
		&connected,
		Ok("http://10.0.2.2:9/_leptoskit/dev/run-token"),
	);
	tester.tap(&Finder::text("Scan")).unwrap();
	assert_eq!(
		connected.lock().unwrap().as_slice(),
		["http://10.0.2.2:9/_leptoskit/dev/run-token/android/guest"]
	);
}

#[test]
fn an_app_from_the_internet_opens_only_when_the_person_says_so() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open(
		"",
		&connected,
		Ok("https://r-a.example.com/_leptoskit/dev/run-token"),
	);
	tester.tap(&Finder::text("Scan")).unwrap();
	assert!(connected.lock().unwrap().is_empty());
	tester
		.get_by_text(
			"This app comes from r-a.example.com, over the internet. Press Connect if you trust \
			 whoever sent it.",
		)
		.unwrap();

	tester.tap(&Finder::text("Connect")).unwrap();
	assert_eq!(
		connected.lock().unwrap().as_slice(),
		["https://r-a.example.com:443/_leptoskit/dev/run-token/android/guest"]
	);
}

#[test]
fn scanning_without_a_reader_asks_for_the_address() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open("", &connected, NO_READER);
	tester.tap(&Finder::text("Scan")).unwrap();
	tester
		.get_by_text("Paste the address from the terminal.")
		.unwrap();
}

#[test]
fn scanning_without_the_camera_says_where_to_allow_it() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open("", &connected, Err(Error::PermissionDenied));
	tester.tap(&Finder::text("Scan")).unwrap();
	tester
		.get_by_text(
			"LeptosKit can't use the camera. Allow it in the Settings app, or paste the address.",
		)
		.unwrap();
}

#[test]
fn going_back_from_the_camera_says_nothing() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open("", &connected, Err(Error::Cancelled));
	tester.tap(&Finder::text("Scan")).unwrap();
	assert!(
		tester
			.get_by_text("Paste the address from the terminal.")
			.is_err()
	);
	assert!(connected.lock().unwrap().is_empty());
}

#[test]
fn typing_an_address_and_connecting_uses_the_current_field() {
	let connected = Arc::new(Mutex::new(Vec::new()));
	let mut tester = open("", &connected, NO_READER);
	tester
		.enter_text(
			&Finder::label("Development address"),
			"http://192.168.1.20:43123/_leptoskit/dev/run-token",
		)
		.unwrap();
	tester.tap(&Finder::text("Connect")).unwrap();
	assert_eq!(
		connected.lock().unwrap().as_slice(),
		["http://192.168.1.20:43123/_leptoskit/dev/run-token/android/guest"]
	);
}

#[test]
fn an_unknown_route_renders_its_not_found_page_in_the_layout() {
	let tester = WidgetTester::new(
		|| {
			let route = dev_client::routes::Route::parse("/missing").expect("fallback route");
			dev_client::routes::Navigation::new(route).render()
		},
		320.0,
		568.0,
	)
	.unwrap();
	tester.get_by_text("Not found").unwrap();
}
