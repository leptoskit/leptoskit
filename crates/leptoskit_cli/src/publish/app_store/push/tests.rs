//! Every test here talks to a fake Apple on this machine. None reaches
//! App Store Connect, and the command's real address is never used.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;

use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use clap::Parser as _;
use serde_json::json;

use super::*;
use crate::cli::Cli;
use crate::cli::Command;
use crate::publish::PublishCommand;
use crate::publish::tests::Seen;
use crate::publish::tests::StoreServer;
use crate::publish::tests::apple_key;
use crate::publish::tests::json;
use crate::publish::tests::store;

const BUNDLE: &str = "com.example.demo";

/// What the new profile's file holds.
const NEW_FILE: &[u8] = b"the new profile";

/// What the fake Apple has.
struct Apple {
	push: bool,
	profiles: Vec<Value>,
	/// The certificates each profile was made with.
	certificates: Vec<&'static str>,
}

fn profile(id: &str, name: &str, kind: &str, state: &str) -> Value {
	json!({
		"type": "profiles",
		"id": id,
		"attributes": {
			"name": name,
			"uuid": format!("{id}-0000-0000-0000-000000000000"),
			"profileType": kind,
			"profileState": state,
			"expirationDate": "2027-05-01T10:00:00.000+00:00",
		},
	})
}

impl Apple {
	/// An app as it is before push: the capability off, and one profile
	/// of each kind.
	fn before_push() -> Self {
		Self {
			push: false,
			profiles: vec![
				profile("P1", "Demo App Store", "IOS_APP_STORE", ACTIVE),
				profile("P2", "Demo Ad Hoc", "IOS_APP_ADHOC", ACTIVE),
			],
			certificates: vec!["C1"],
		}
	}

	fn answer(&mut self, request: &Seen) -> axum::response::Response {
		let ids = |ids: &[&str]| {
			json(json!({
				"data": ids.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>(),
			}))
		};

		match (request.method.as_str(), request.path.as_str()) {
			// Apple's filter answers every ID that starts with the one asked for.
			("GET", "/v1/bundleIds") => json(json!({ "data": [
				{ "id": "B2", "attributes": { "identifier": format!("{BUNDLE}.widget"), "platform": "IOS" } },
				{ "id": "B3", "attributes": { "identifier": BUNDLE, "platform": "MAC_OS" } },
				{ "id": "B1", "attributes": { "identifier": BUNDLE, "platform": "IOS" } },
			]})),

			("GET", "/v1/bundleIds/B1/bundleIdCapabilities") => {
				let mut capabilities =
					vec![json!({ "attributes": { "capabilityType": "IN_APP_PURCHASE" } })];

				if self.push {
					capabilities.push(json!({ "attributes": { "capabilityType": PUSH } }));
				}

				json(json!({ "data": capabilities }))
			}

			("GET", "/v1/bundleIds/B1/profiles") => json(json!({ "data": self.profiles })),
			("GET", "/v1/profiles/P1/certificates") => ids(&self.certificates),
			("GET", "/v1/profiles/P2/certificates") => ids(&["C1", "C2"]),
			("GET", "/v1/profiles/P2/devices") => ids(&["D1", "D2", "D3"]),

			("POST", "/v1/bundleIdCapabilities") => {
				self.push = true;

				for profile in &mut self.profiles {
					profile["attributes"]["profileState"] = INVALID.into();
				}

				(
					StatusCode::CREATED,
					json(json!({ "data": { "id": "B1_PUSH" } })),
				)
					.into_response()
			}

			("POST", "/v1/profiles") => {
				let asked: Value = serde_json::from_slice(&request.body).unwrap();
				let attributes = &asked["data"]["attributes"];
				let created = profile(
					"P9",
					attributes["name"].as_str().unwrap(),
					attributes["profileType"].as_str().unwrap(),
					ACTIVE,
				);

				self.profiles.push(created.clone());
				(
					StatusCode::CREATED,
					json(json!({ "data": with_file(created) })),
				)
					.into_response()
			}

			("GET", "/v1/profiles/P9") => json(json!({
				"data": with_file(self.profiles.last().unwrap().clone()),
			})),

			_ => StatusCode::NOT_FOUND.into_response(),
		}
	}
}

fn with_file(mut profile: Value) -> Value {
	profile["attributes"]["profileContent"] = base64::engine::general_purpose::STANDARD
		.encode(NEW_FILE)
		.into();
	profile
}

/// A fake Apple that starts as `apple`, at its address.
fn serve(apple: Apple) -> (String, StoreServer, Arc<Mutex<Apple>>) {
	let apple = Arc::new(Mutex::new(apple));
	let state = Arc::clone(&apple);
	let (base, seen) = store(Box::new(move |request, _| {
		state.lock().unwrap().answer(request)
	}));

	(base, seen, apple)
}

fn setup() -> PushSetup {
	PushSetup {
		bundle_id: None,
		profile_type: ProfileKind::AppStore,
		profile: None,
		new_profile_name: None,
		out: None,
		apply: false,
		credentials: None,
	}
}

/// What `setup` prints against the Apple at `base`, with `<out>` for the
/// folder its file goes to.
fn run(setup: &PushSetup, base: &str, key: &Key) -> Result<String> {
	let root = tempfile::tempdir().unwrap();
	let http = Http::default();
	let client = AppStore::new(&http, base, key);
	let mut printed = Vec::new();

	setup.execute(&client, root.path(), BUNDLE, &mut printed)?;

	let printed = String::from_utf8(printed).unwrap();

	Ok(match setup.out.as_deref().and_then(Path::parent) {
		Some(folder) => printed.replace(
			&format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR),
			"<out>/",
		),
		None => printed,
	})
}

fn methods(seen: &StoreServer) -> Vec<String> {
	seen.lock()
		.unwrap()
		.iter()
		.map(|request| format!("{} {}", request.method, request.path))
		.collect()
}

#[test]
fn without_apply_it_lists_every_change_and_makes_none() {
	let Some(key) = apple_key() else { return };
	let (base, seen, apple) = serve(Apple::before_push());
	let out = tempfile::tempdir().unwrap();
	let file = out.path().join("demo.mobileprovision");
	let printed = run(
		&PushSetup {
			out: Some(file.clone()),
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	insta::assert_snapshot!(printed, @r#"
	com.example.demo at Apple (bundle ID B1):

	1. Turn on Push Notifications. It is off.
	   Apple then marks every provisioning profile of this bundle ID invalid:
	     - "Demo App Store" (App Store, P1-0000-0000-0000-000000000000, expires 2027-05-01)
	     - "Demo Ad Hoc" (ad hoc, P2-0000-0000-0000-000000000000, expires 2027-05-01)
	2. Create the App Store profile "Demo App Store (push)" in place of "Demo App Store", with its 1 certificate.
	   Its file is written to <out>/demo.mobileprovision.

	Nothing is deleted. A profile made invalid stays at Apple until you remove it there.
	Nothing was changed. Run this again with --apply to make these 2 changes.
	"#);

	// It only read.
	assert_eq!(
		methods(&seen),
		[
			"GET /v1/bundleIds",
			"GET /v1/bundleIds/B1/bundleIdCapabilities",
			"GET /v1/bundleIds/B1/profiles",
			"GET /v1/profiles/P1/certificates",
		]
	);
	assert!(!apple.lock().unwrap().push);
	assert_eq!(apple.lock().unwrap().profiles.len(), 2);
	assert!(!file.exists());
}

#[test]
fn apply_turns_push_on_and_makes_the_profile_that_replaces_the_old_one() {
	let Some(key) = apple_key() else { return };
	let (base, seen, apple) = serve(Apple::before_push());
	let out = tempfile::tempdir().unwrap();
	let file = out.path().join("demo.mobileprovision");
	let printed = run(
		&PushSetup {
			out: Some(file.clone()),
			apply: true,
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	insta::assert_snapshot!(printed, @r#"
	com.example.demo at Apple (bundle ID B1):

	1. Turn on Push Notifications. It is off.
	   Apple then marks every provisioning profile of this bundle ID invalid:
	     - "Demo App Store" (App Store, P1-0000-0000-0000-000000000000, expires 2027-05-01)
	     - "Demo Ad Hoc" (ad hoc, P2-0000-0000-0000-000000000000, expires 2027-05-01)
	2. Create the App Store profile "Demo App Store (push)" in place of "Demo App Store", with its 1 certificate.
	   Its file is written to <out>/demo.mobileprovision.

	Nothing is deleted. A profile made invalid stays at Apple until you remove it there.

	Turned on Push Notifications for com.example.demo.
	Created "Demo App Store (push)" (App Store, P9-0000-0000-0000-000000000000, expires 2027-05-01).
	Wrote its file to <out>/demo.mobileprovision.

	Manual signing names it with LEPTOSKIT_IOS_PROVISIONING_PROFILE=P9-0000-0000-0000-000000000000.
	"#);

	let requests = seen.lock().unwrap();
	let sent: Vec<(&str, Value)> = requests
		.iter()
		.filter(|request| request.method != "GET")
		.map(|request| {
			(
				request.path.as_str(),
				serde_json::from_slice(&request.body).unwrap(),
			)
		})
		.collect();

	// Two changes, in this order, and nothing is deleted.
	assert_eq!(
		sent,
		[
			(
				"/v1/bundleIdCapabilities",
				json!({ "data": {
					"type": "bundleIdCapabilities",
					"attributes": { "capabilityType": "PUSH_NOTIFICATIONS" },
					"relationships": {
						"bundleId": { "data": { "type": "bundleIds", "id": "B1" } },
					},
				}})
			),
			(
				"/v1/profiles",
				json!({ "data": {
					"type": "profiles",
					"attributes": { "name": "Demo App Store (push)", "profileType": "IOS_APP_STORE" },
					"relationships": {
						"bundleId": { "data": { "type": "bundleIds", "id": "B1" } },
						"certificates": { "data": [{ "type": "certificates", "id": "C1" }] },
					},
				}})
			),
		]
	);
	assert!(
		requests
			.iter()
			.all(|request| matches!(request.method.as_str(), "GET" | "POST"))
	);
	assert_eq!(apple.lock().unwrap().profiles.len(), 3);
	assert_eq!(std::fs::read(&file).unwrap(), NEW_FILE);

	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;

		assert_eq!(
			std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
			0o600
		);
	}
}

#[test]
fn a_second_run_changes_nothing_and_can_save_the_file_again() {
	let Some(key) = apple_key() else { return };
	let (base, seen, _apple) = serve(Apple::before_push());
	run(
		&PushSetup {
			apply: true,
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();
	seen.lock().unwrap().clear();

	let printed = run(&setup(), &base, &key).unwrap();

	insta::assert_snapshot!(printed, @r#"
	com.example.demo at Apple (bundle ID B1):

	Push Notifications is on, and "Demo App Store (push)" (App Store, P9-0000-0000-0000-000000000000, expires 2027-05-01) is active.
	Nothing to change at Apple.
	"#);

	let out = tempfile::tempdir().unwrap();
	let file = out.path().join("again.mobileprovision");
	let printed = run(
		&PushSetup {
			out: Some(file.clone()),
			apply: true,
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	assert!(printed.ends_with(
		"Nothing to change at Apple.\nWrote its file to <out>/again.mobileprovision.\n\nManual \
		 signing names it with \
		 LEPTOSKIT_IOS_PROVISIONING_PROFILE=P9-0000-0000-0000-000000000000.\n"
	));
	assert_eq!(std::fs::read(&file).unwrap(), NEW_FILE);
	assert!(
		seen.lock()
			.unwrap()
			.iter()
			.all(|request| request.method == "GET")
	);
}

#[test]
fn with_push_on_and_the_profile_invalid_it_only_makes_the_profile() {
	let Some(key) = apple_key() else { return };
	let (base, seen, _apple) = serve(Apple {
		push: true,
		profiles: vec![profile("P1", "Demo App Store", "IOS_APP_STORE", INVALID)],
		certificates: vec!["C1"],
	});
	let printed = run(
		&PushSetup {
			new_profile_name: Some("Demo App Store 2".into()),
			apply: true,
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	insta::assert_snapshot!(printed, @r#"
	com.example.demo at Apple (bundle ID B1):

	Push Notifications is on already.
	1. Create the App Store profile "Demo App Store 2" in place of "Demo App Store", with its 1 certificate.
	   Its file stays at Apple; pass --out to save it.

	Nothing is deleted. A profile made invalid stays at Apple until you remove it there.

	Created "Demo App Store 2" (App Store, P9-0000-0000-0000-000000000000, expires 2027-05-01).
	Its file stays at Apple. Run this again with --out to save it.

	Manual signing names it with LEPTOSKIT_IOS_PROVISIONING_PROFILE=P9-0000-0000-0000-000000000000.
	"#);
	assert_eq!(
		methods(&seen)
			.iter()
			.filter(|request| request.starts_with("POST"))
			.collect::<Vec<_>>(),
		["POST /v1/profiles"]
	);
}

#[test]
fn a_profile_for_devices_keeps_its_devices() {
	let Some(key) = apple_key() else { return };
	let (base, seen, _apple) = serve(Apple::before_push());
	let printed = run(
		&PushSetup {
			profile_type: ProfileKind::AdHoc,
			apply: true,
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	assert!(
		printed.contains(
			"2. Create the ad hoc profile \"Demo Ad Hoc (push)\" in place of \"Demo Ad Hoc\", \
			 with its 2 certificates and 3 devices."
		),
		"{printed}"
	);

	let requests = seen.lock().unwrap();
	let created: Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();

	assert_eq!(
		created["data"]["relationships"]["devices"]["data"],
		json!([
			{ "type": "devices", "id": "D1" },
			{ "type": "devices", "id": "D2" },
			{ "type": "devices", "id": "D3" },
		])
	);
	assert_eq!(
		created["data"]["relationships"]["certificates"]["data"]
			.as_array()
			.unwrap()
			.len(),
		2
	);
}

/// Why `setup` stops against `apple`, and what it had sent by then.
fn refused(setup: &PushSetup, apple: Apple) -> (String, Vec<String>) {
	let key = apple_key().unwrap();
	let (base, seen, _apple) = serve(apple);
	let error = run(setup, &base, &key).unwrap_err();

	(format!("{error:#}"), methods(&seen))
}

#[test]
fn it_stops_before_any_change_when_it_cannot_tell_what_to_replace() {
	if apple_key().is_none() {
		return;
	}

	let apply = || PushSetup {
		apply: true,
		..setup()
	};
	let unchanged = |sent: &[String]| sent.iter().all(|request| request.starts_with("GET"));

	// Two profiles of the kind: it names both and asks which.
	let mut two = Apple::before_push();
	two.profiles
		.push(profile("P3", "Demo App Store old", "IOS_APP_STORE", ACTIVE));
	let (error, sent) = refused(&apply(), two);
	insta::assert_snapshot!(error, @r#"
	`com.example.demo` has 2 active App Store provisioning profiles; say which one you mean with --profile and its name or UUID:
	  - "Demo App Store" (App Store, P1-0000-0000-0000-000000000000, expires 2027-05-01)
	  - "Demo App Store old" (App Store, P3-0000-0000-0000-000000000000, expires 2027-05-01)
	"#);
	assert!(unchanged(&sent), "{sent:?}");

	// None of the kind.
	let (error, sent) = refused(
		&PushSetup {
			profile_type: ProfileKind::Development,
			..apply()
		},
		Apple::before_push(),
	);
	assert!(
		error.starts_with(
			"`com.example.demo` has no development provisioning profile that is active"
		),
		"{error}"
	);
	assert!(unchanged(&sent), "{sent:?}");

	// A name or UUID nothing has.
	let (error, sent) = refused(
		&PushSetup {
			profile: Some("Someone else's".into()),
			..apply()
		},
		Apple::before_push(),
	);
	assert_eq!(
		error,
		"`com.example.demo` has no App Store provisioning profile with the name or UUID `Someone \
		 else's`"
	);
	assert!(unchanged(&sent), "{sent:?}");

	// The new profile's name is taken.
	let (error, sent) = refused(
		&PushSetup {
			new_profile_name: Some("Demo Ad Hoc".into()),
			..apply()
		},
		Apple::before_push(),
	);
	assert!(
		error.contains("already has a provisioning profile called \"Demo Ad Hoc\""),
		"{error}"
	);
	assert!(unchanged(&sent), "{sent:?}");

	// The old profile's certificate is gone.
	let (error, sent) = refused(
		&apply(),
		Apple {
			certificates: Vec::new(),
			..Apple::before_push()
		},
	);
	assert!(error.contains("has no certificate left"), "{error}");
	assert!(unchanged(&sent), "{sent:?}");
}

#[test]
fn a_profile_named_by_uuid_is_the_one_replaced() {
	let Some(key) = apple_key() else { return };
	let mut two = Apple::before_push();
	two.profiles
		.push(profile("P3", "Demo App Store old", "IOS_APP_STORE", ACTIVE));
	let (base, _seen, _apple) = serve(two);
	let printed = run(
		&PushSetup {
			profile: Some("P1-0000-0000-0000-000000000000".into()),
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	assert!(
		printed.contains("\"Demo App Store (push)\" in place of \"Demo App Store\","),
		"{printed}"
	);
	// The one it leaves alone is invalid afterwards all the same.
	assert!(printed.contains("- \"Demo App Store old\""), "{printed}");
}

#[test]
fn a_profile_named_by_name_is_the_one_replaced() {
	let Some(key) = apple_key() else { return };
	let mut two = Apple::before_push();
	two.profiles
		.push(profile("P3", "Demo App Store old", "IOS_APP_STORE", ACTIVE));
	let (base, _seen, _apple) = serve(two);
	let printed = run(
		&PushSetup {
			profile: Some("Demo App Store".into()),
			..setup()
		},
		&base,
		&key,
	)
	.unwrap();

	assert!(
		printed.contains("\"Demo App Store (push)\" in place of \"Demo App Store\","),
		"{printed}"
	);
}

/// Turning push on does nothing to a profile that is invalid already, so
/// the list of what it costs leaves that one out.
#[test]
fn a_profile_that_is_invalid_already_is_not_listed_as_a_cost() {
	let Some(key) = apple_key() else { return };
	let mut apple = Apple::before_push();
	apple.profiles.push(profile(
		"P3",
		"Demo App Store 2025",
		"IOS_APP_STORE",
		INVALID,
	));
	let (base, _seen, _apple) = serve(apple);
	let printed = run(&setup(), &base, &key).unwrap();

	assert!(printed.contains("- \"Demo App Store\""), "{printed}");
	assert!(printed.contains("- \"Demo Ad Hoc\""), "{printed}");
	assert!(!printed.contains("Demo App Store 2025"), "{printed}");
}

#[test]
fn only_the_exact_iphone_bundle_id_is_used() {
	let Some(key) = apple_key() else { return };
	let (base, seen, _apple) = serve(Apple::before_push());
	let http = Http::default();
	let client = AppStore::new(&http, &base, &key);
	let root = tempfile::tempdir().unwrap();
	let error = setup()
		.execute(&client, root.path(), "com.example", &mut Vec::new())
		.unwrap_err();

	assert!(
		format!("{error:#}")
			.starts_with("the Apple team of this API key has no iPhone bundle ID `com.example`"),
		"{error:#}"
	);
	assert_eq!(methods(&seen), ["GET /v1/bundleIds"]);
	assert_eq!(
		seen.lock().unwrap()[0].query,
		"filter%5Bidentifier%5D=com.example&fields%5BbundleIds%5D=identifier,platform&limit=200"
	);
}

#[test]
fn the_file_is_never_written_into_the_repository_or_over_another() {
	let Some(key) = apple_key() else { return };
	let (base, seen, _apple) = serve(Apple::before_push());
	let http = Http::default();
	let client = AppStore::new(&http, &base, &key);
	let root = tempfile::tempdir().unwrap();
	// Named through a folder that leads back in, as a relative path would.
	std::fs::create_dir(root.path().join("keys")).unwrap();
	let inside = PushSetup {
		out: Some(root.path().join("keys/../demo.mobileprovision")),
		apply: true,
		..setup()
	};
	let error = inside
		.execute(&client, root.path(), BUNDLE, &mut Vec::new())
		.unwrap_err();

	assert!(
		format!("{error:#}").starts_with("--out names a file inside the project's repository"),
		"{error:#}"
	);

	let elsewhere = tempfile::tempdir().unwrap();
	let existing = elsewhere.path().join("kept.mobileprovision");
	std::fs::write(&existing, b"the profile in use").unwrap();
	let over = PushSetup {
		out: Some(existing.clone()),
		apply: true,
		..setup()
	};
	let error = over
		.execute(&client, root.path(), BUNDLE, &mut Vec::new())
		.unwrap_err();

	assert!(
		format!("{error:#}").contains("which is there already; a file is never overwritten"),
		"{error:#}"
	);
	assert_eq!(std::fs::read(&existing).unwrap(), b"the profile in use");

	let nowhere = PushSetup {
		out: Some(elsewhere.path().join("missing/demo.mobileprovision")),
		apply: true,
		..setup()
	};
	let error = nowhere
		.execute(&client, root.path(), BUNDLE, &mut Vec::new())
		.unwrap_err();

	assert!(
		format!("{error:#}").contains("which isn't a folder that is there"),
		"{error:#}"
	);
	// All stopped before Apple was asked anything.
	assert!(methods(&seen).is_empty());
}

#[test]
fn a_long_list_is_read_page_by_page_from_apple_alone() {
	let Some(key) = apple_key() else { return };
	let address: Arc<OnceLock<String>> = Arc::default();
	let own = Arc::clone(&address);
	let (base, seen) = store(Box::new(move |request, _| {
		match (request.path.as_str(), request.query.contains("cursor=2")) {
			("/v1/bundleIds", false) => json(json!({
				"data": [{ "id": "B2", "attributes": { "identifier": "com.example.other", "platform": "IOS" } }],
				"links": { "next": format!("{}/v1/bundleIds?cursor=2", own.get().unwrap()) },
			})),

			("/v1/bundleIds", true) => json(json!({
				"data": [{ "id": "B1", "attributes": { "identifier": BUNDLE, "platform": "IOS" } }],
			})),

			// The capabilities' next page is somewhere else, at an address
			// that only starts like Apple's.
			_ => json(json!({
				"data": [],
				"links": { "next": format!(
					"{}.elsewhere.example/v1/bundleIdCapabilities?cursor=2",
					own.get().unwrap()
				) },
			})),
		}
	}));
	address.set(base.clone()).unwrap();

	let http = Http::default();
	let client = AppStore::new(&http, &base, &key);
	let root = tempfile::tempdir().unwrap();
	let error = setup()
		.execute(&client, root.path(), BUNDLE, &mut Vec::new())
		.unwrap_err();

	assert_eq!(
		format!("{error:#}"),
		"reading the bundle ID's capabilities: Apple's next page is at another address"
	);
	assert_eq!(
		methods(&seen),
		[
			"GET /v1/bundleIds",
			"GET /v1/bundleIds",
			"GET /v1/bundleIds/B1/bundleIdCapabilities",
		]
	);
}

#[test]
fn the_command_lists_unless_told_to_apply() {
	let parse = |extra: &[&str]| {
		let command = Cli::try_parse_from(["lk", "publish", "apple-push"].iter().chain(extra))
			.unwrap()
			.command;
		let Command::Publish {
			command: Some(PublishCommand::ApplePush(setup)),
			..
		} = command
		else {
			panic!("not the push setup");
		};

		setup
	};

	let listed = parse(&[]);
	assert!(!listed.apply);
	assert_eq!(listed.profile_type, ProfileKind::AppStore);
	assert_eq!(listed.bundle_id, None);

	let applied = parse(&[
		"--apply",
		"--profile-type",
		"ad-hoc",
		"--bundle-id",
		BUNDLE,
		"--out",
		"/keys/demo.mobileprovision",
	]);
	assert!(applied.apply);
	assert_eq!(applied.profile_type, ProfileKind::AdHoc);
	assert_eq!(applied.bundle_id.as_deref(), Some(BUNDLE));
}
