use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use axum::response::Response;
use clap::Parser as _;
use serde_json::json;

use super::*;
use crate::cli::Cli;
use crate::cli::Command;
use crate::publish::PublishCommand;
use crate::publish::tests::Seen;
use crate::publish::tests::apple_key;
use crate::publish::tests::json;
use crate::publish::tests::store;
use crate::publish::tools::Recorder;

const TEAM: &str = "ABCDE12345";

fn delivery(platform: StorePlatform) -> Delivery {
	Delivery {
		app_id: "123".into(),
		bundle_id: "com.example.demo".into(),
		team_id: Some(TEAM.into()),
		platform,
		marketing_version: "1.2.3".into(),
		build_number: 42,

		artifact: match platform {
			StorePlatform::Ios => "Demo.ipa",
			StorePlatform::Macos => "Demo.pkg",
		}
		.into(),
		sha256: hex::encode(Sha256::digest(b"signed")),
		submit: true,
		declarations_confirmed: true,
		preflight: false,
		resume: false,
		credentials: None,
	}
}

#[test]
fn apple_requires_explicit_submission_and_declarations_and_keeps_developer_id_separate() {
	let args = [
		"lk",
		"publish",
		"apple",
		"--app-id",
		"123",
		"--platform",
		"macos",
		"--bundle-id",
		"com.example.demo",
		"--marketing-version",
		"1.2.3",
		"--build-number",
		"42",
		"--artifact",
		"Demo.pkg",
		"--sha256",
		"abc",
	];
	let parse = |extra: &[&str]| Cli::try_parse_from(args.iter().chain(extra));
	assert!(parse(&[]).is_err());
	assert!(parse(&["--submit"]).is_err());
	assert!(parse(&["--preflight", "--submit", "--declarations-confirmed"]).is_err());
	assert!(parse(&["--preflight", "--credentials", "bad"]).is_err());
	assert!(parse(&["--preflight"]).is_ok());
	let command = parse(&["--submit", "--declarations-confirmed", "--resume"])
		.unwrap()
		.command;

	assert!(
		matches!(command, Command::Publish { command: Some(PublishCommand::Apple(d)), .. } if d.resume && d.platform == StorePlatform::Macos)
	);

	for store in ["macos", "app_store", "play"] {
		let cli = Cli::try_parse_from(["lk", "publish", store, "--submit"]).unwrap();
		assert!(
			matches!(cli.command, Command::Publish { args, command: None } if args.stores == [store] && args.submit)
		);
	}

	assert!(Cli::try_parse_from(["lk", "publish", "--preflight", "app_store", "play"]).is_ok());
}

#[test]
fn artifact_pins_and_export_declaration_are_checked_before_delivery() {
	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let mut d = delivery(platform);
		let root = tempfile::tempdir().unwrap();
		d.artifact = root.path().join(&d.artifact);
		fs::write(&d.artifact, b"signed").unwrap();
		let runner = signed(root.path(), platform);

		let (path, os) = match platform {
			StorePlatform::Ios => ("expanded/Payload/Demo.app/Info.plist", "iPhoneOS"),
			StorePlatform::Macos => (
				"expanded/A.pkg/Payload/Demo.app/Contents/Info.plist",
				"MacOSX",
			),
		};

		let plist = root.path().join(path);
		fs::create_dir_all(plist.parent().unwrap()).unwrap();
		let info = json!({"CFBundleIdentifier":"com.example.demo","CFBundleVersion":"42",
			"CFBundleShortVersionString":"1.2.3","CFBundleSupportedPlatforms":[os],
			"ITSAppUsesNonExemptEncryption":false});
		plist::to_file_binary(&plist, &info).unwrap();
		d.verify(root.path(), &runner, TEAM).unwrap();

		{
			let resources = if platform == StorePlatform::Macos {
				plist.parent().unwrap().join("Resources")
			} else {
				plist.parent().unwrap().to_owned()
			};

			fs::create_dir_all(&resources).unwrap();
			let runtime = resources.join("codepush.json");
			fs::write(&runtime, r#"{"enabled":true}"#).unwrap();
			assert!(
				d.verify(root.path(), &runner, TEAM)
					.unwrap_err()
					.to_string()
					.contains("CodePush")
			);
			fs::write(&runtime, r#"{"enabled":false}"#).unwrap();
			d.verify(root.path(), &runner, TEAM).unwrap();
		}
		for field in [
			"CFBundleIdentifier",
			"CFBundleVersion",
			"CFBundleShortVersionString",
			"CFBundleSupportedPlatforms",
			"ITSAppUsesNonExemptEncryption",
		] {
			let mut invalid = info.clone();
			invalid[field] = json!("wrong");
			plist::to_file_binary(&plist, &invalid).unwrap();
			assert!(d.verify(root.path(), &runner, TEAM).is_err(), "{field}");
		}

		if platform == StorePlatform::Macos {
			let dev = Recorder {
				answer: Box::new(|_| "1. Developer ID Installer: Example".into()),
				..Recorder::default()
			};
			assert!(
				d.verify(root.path(), &dev, TEAM)
					.unwrap_err()
					.to_string()
					.contains("installer signature")
			);
		}

		d.sha256 = "wrong".into();
		assert!(
			d.verify(root.path(), &runner, TEAM)
				.unwrap_err()
				.to_string()
				.contains("SHA-256")
		);
	}
}

#[test]
fn screenshots_are_selected_and_checked_per_platform() {
	let root = images::tests::project(&[("mac/01.png", images::tests::png(1280, 800, 255))]);
	let root = root.path();
	let mut config = LeptoskitConfig::from_toml("[app]\nname='demo'\nversion='1.2.3'\nplatforms=['web','ios','macos']\n[native]\npackage_id='com.example.demo'", root).unwrap();
	fs::create_dir_all(root.join("store/en-US")).unwrap();
	fs::write(root.join("store/listing.toml"), "keywords=['books']\nprivacy_policy='https://example.com/privacy'\nsupport='https://example.com/help'").unwrap();

	for name in ["description", "release_notes"] {
		fs::write(root.join(format!("store/en-US/{name}.md")), "Books").unwrap();
	}

	let mac = delivery(StorePlatform::Macos);
	let ios = delivery(StorePlatform::Ios);

	config.codepush.enabled = true;
	assert!(
		ios.metadata(&config, root)
			.err()
			.unwrap()
			.to_string()
			.contains("codepush.enabled")
	);
	assert!(
		mac.metadata(&config, root)
			.err()
			.unwrap()
			.to_string()
			.contains("codepush.enabled")
	);
	config.codepush.enabled = false;
	let metadata = mac.metadata(&config, root).unwrap();
	assert_eq!(metadata.screenshots[0].target.kind, "APP_DESKTOP");
	assert!(ios.metadata(&config, root).is_err());

	fs::create_dir_all(root.join("store/screenshots/iphone-6.9")).unwrap();
	fs::write(
		root.join("store/screenshots/iphone-6.9/01.png"),
		images::tests::png(1320, 2868, 255),
	)
	.unwrap();
	let sets = ios.metadata(&config, root).unwrap().screenshots;
	assert_eq!(sets.len(), 1);
	assert_eq!(sets[0].target.kind, "APP_IPHONE_67");
	fs::write(root.join("build.json"), r#"{"build":41}"#).unwrap();
	assert!(mac.metadata(&config, root).is_err());
}

fn builds(platform: &str, state: &str) -> Value {
	json!({"data":[{"id":"b","attributes":{"version":"42","processingState":state,
		"usesNonExemptEncryption":false,"expired":false,"buildAudienceType":"APP_STORE_ELIGIBLE"},
		"relationships":{"app":{"data":{"id":"123"}},"preReleaseVersion":{"data":{"id":"p"}}}}],
		"included":[{"type":"preReleaseVersions","id":"p","attributes":{"version":"1.2.3","platform":platform}}]})
}

fn uploads(platform: &str) -> Value {
	json!({"data":[{"id":"u","attributes":{"cfBundleVersion":"42","platform":platform,
		"cfBundleShortVersionString":"1.2.3","state":{"state":"COMPLETE"}},
		"relationships":{"build":{"data":{"id":"b"}},"assetFile":{"data":{"id":"a"}}}}],
		"included":[{"type":"buildUploadFiles","id":"a","attributes":{"sourceFileChecksums":{
			"file":{"algorithm":"SHA_256","hash":hex::encode(Sha256::digest(b"signed"))}}}}]})
}

fn app() -> Value {
	json!({"data":{"id":"123","attributes":{"bundleId":"com.example.demo"}}})
}

fn processing_build(request: &Seen, os: &str, polls: &AtomicUsize) -> Response {
	match request.path.as_str() {
		"/v1/apps/123" => json(app()),
		// The first poll precedes the upload. Subsequent polls observe processing and completion.
		"/v1/builds" => match polls.fetch_add(1, SeqCst) {
			0 => json(json!({"data":[]})),
			1 => json(builds(os, "PROCESSING")),
			_ => json(builds(os, "VALID")),
		},
		"/v1/apps/123/buildUploads" if polls.load(SeqCst) == 1 => json(json!({"data":[]})),
		"/v1/apps/123/buildUploads" => json(uploads(os)),
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

#[test]
fn both_artifacts_upload_once_and_resume_processing_and_verified_builds() {
	let key = apple_key().expect("test key");

	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let delivery = delivery(platform);
		let os = platform.api();
		let polls = AtomicUsize::new(0);
		let (base, seen) = store(Box::new(move |request, _| {
			processing_build(request, os, &polls)
		}));

		let runner = Recorder::default();
		let http = Http::default();
		let client = AppStore::new(&http, &base, &key);
		let tmp = tempfile::tempdir().unwrap();
		let artifact = tmp.path().join(&delivery.artifact);

		for _ in 0..2 {
			assert_eq!(delivery.deliver(&client, &artifact, &runner).unwrap(), "b");
		}

		let tools = runner.seen.borrow();
		assert_eq!(tools.len(), 1);
		assert_eq!(tools[0].program, "xcrun");
		assert_eq!(
			&tools[0].args[..8],
			[
				"altool",
				"--upload-package",
				artifact.to_str().unwrap(),
				"--api-key",
				"KEY123",
				"--api-issuer",
				"issuer-1",
				"--p8-file-path"
			]
		);
		assert!(!Path::new(&tools[0].args[8]).exists());
		let requests = seen.lock().unwrap();
		assert!(
			requests
				.iter()
				.all(|r| r.method == "GET" && r.authorization.starts_with("Bearer "))
		);
		let query = &requests[1].query;

		for part in [
			"app%5D=123",
			"version%5D=42",
			"preReleaseVersion.version%5D=1.2.3",
			&format!("preReleaseVersion.platform%5D={os}"),
		] {
			assert!(query.contains(part), "{query}");
		}
	}
}

fn incoming_build(request: &Seen, count: usize, resume: bool) -> Response {
	match request.path.as_str() {
		"/v1/apps/123" => json(app()),
		"/v1/builds" if count == 1 => json(json!({"data":[]})),
		"/v1/apps/123/buildUploads" if resume && count == 2 => json(json!({"data":[]})),
		"/v1/apps/123/buildUploads" => json(uploads("IOS")),
		"/v1/builds" => json(builds("IOS", "VALID")),
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

#[test]
fn never_upload_over_an_incoming_or_unconfirmed_build() {
	let key = apple_key().expect("test key");

	for resume in [false, true] {
		let mut delivery = delivery(StorePlatform::Ios);
		delivery.resume = resume;
		let (base, _seen) = store(Box::new(move |request, count| {
			incoming_build(request, count, resume)
		}));
		let runner = Recorder::default();
		let http = Http::default();
		assert_eq!(
			delivery
				.deliver(
					&AppStore::new(&http, &base, &key),
					&delivery.artifact,
					&runner
				)
				.unwrap(),
			"b"
		);

		assert!(runner.seen.borrow().is_empty());
	}
}

#[test]
fn ambiguous_failed_or_mismatched_builds_stop_before_writes() {
	let key = apple_key().expect("test key");
	let d = delivery(StorePlatform::Ios);
	let valid = builds("IOS", "VALID");
	let mut two = valid.clone();
	two["data"]
		.as_array_mut()
		.unwrap()
		.push(valid["data"][0].clone());
	let mut missing = valid.clone();
	missing["data"][0]["attributes"]["usesNonExemptEncryption"] = Value::Null;

	let mut wrong = uploads("IOS");
	wrong["included"][0]["attributes"]["sourceFileChecksums"]["file"]["hash"] = json!("other");
	let mut weak = uploads("IOS");
	weak["included"][0]["attributes"]["sourceFileChecksums"]["file"]["algorithm"] = json!("MD5");
	let mut absent = uploads("IOS");
	absent["included"][0]["attributes"]["sourceFileChecksums"] = Value::Null;
	for (result, upload) in [
		(two, uploads("IOS")),
		(missing, uploads("IOS")),
		(builds("MAC_OS", "VALID"), uploads("IOS")),
		(builds("IOS", "FAILED"), uploads("IOS")),
		(builds("IOS", "INVALID"), uploads("IOS")),
		(valid.clone(), weak),
		(valid.clone(), absent),
		(valid.clone(), json!({"data":[]})),
		(valid, wrong),
	] {
		let (base, seen) = store(Box::new(move |request, _| match request.path.as_str() {
			"/v1/apps/123" => json(app()),
			"/v1/builds" => json(result.clone()),
			"/v1/apps/123/buildUploads" => json(upload.clone()),
			_ => StatusCode::NOT_FOUND.into_response(),
		}));

		let runner = Recorder::default();
		let http = Http::default();
		assert!(
			d.deliver(&AppStore::new(&http, &base, &key), &d.artifact, &runner)
				.is_err()
		);
		assert!(runner.seen.borrow().is_empty());
		assert!(seen.lock().unwrap().iter().all(|r| r.method == "GET"));
	}
}

fn version(platform: &str, state: &str, release: &str, build: &str) -> Value {
	json!({"id":"v","attributes":{"appVersionState":state,"releaseType":release,
		"versionString":"1.2.3","platform":platform,"reviewType":"APP_STORE"},
		"relationships":{"app":{"data":{"id":"123"}},"build":{"data":{"id":build}}}})
}

fn metadata() -> Metadata {
	let mut store = Store {
		description: Some("Books".into()),
		release_notes: Some("Bug fixes".into()),
		..Store::default()
	};
	store.listing.privacy_policy = Some("https://example.com/privacy".into());
	Metadata {
		store,
		screenshots: vec![],
	}
}

fn draft(platform: &str) -> Value {
	json!({"data":[{"id":"s","attributes":{"state":"READY_FOR_REVIEW","platform":platform}}]})
}

fn item(version: &str) -> Value {
	json!({"data":[{"id":"i","attributes":{"state":"READY_FOR_REVIEW"},
		"relationships":{"appStoreVersion":{"data":{"id":version}}}}]})
}

fn manual_submission(request: &Seen, os: &str, stage: &AtomicUsize) -> Response {
	const ITEM_ATTACHED: usize = 1;
	const SUBMITTED: usize = 2;

	match (request.method.as_str(), request.path.as_str()) {
		("GET", "/v1/apps/123/appStoreVersions") if request.query.contains("versionString") => {
			match stage.load(SeqCst) {
				SUBMITTED => {
					json(json!({"data":[version(os, "WAITING_FOR_REVIEW", "MANUAL", "b")]}))
				}
				_ => json(json!({"data":[]})),
			}
		}

		("GET", "/v1/apps/123/appStoreVersions") => json(json!({"data":[{"id":"v"},{"id":"old"}]})),
		("POST", "/v1/appStoreVersions") => json(json!({"data":{"id":"v"}})),
		("GET", "/v1/appStoreVersions/v/appStoreVersionLocalizations") => json(json!({"data":[]})),
		("POST", "/v1/appStoreVersionLocalizations") => json(json!({"data":{"id":"l"}})),
		("GET", "/v1/apps/123/appInfos") => {
			json(json!({"data":[{"id":"info","attributes":{"state":"PREPARE_FOR_SUBMISSION"}}]}))
		}
		("GET", "/v1/appInfos/info/appInfoLocalizations") => {
			json(json!({"data":[{"id":"l","attributes":{"locale":"en-US"}}]}))
		}
		("PATCH", "/v1/appInfoLocalizations/l" | "/v1/appStoreVersions/v/relationships/build") => {
			StatusCode::NO_CONTENT.into_response()
		}

		("GET", "/v1/reviewSubmissions") if stage.load(SeqCst) == 0 => json(json!({"data":[]})),
		("GET", "/v1/reviewSubmissions") => json(draft(os)),
		("POST", "/v1/reviewSubmissions") => json(json!({"data":{"id":"s"}})),
		("POST", "/v1/reviewSubmissionItems") => {
			stage.store(ITEM_ATTACHED, SeqCst);
			json(json!({"data":{"id":"i"}}))
		}
		("GET", "/v1/reviewSubmissions/s/items") => json(item("v")),
		("GET", "/v1/appStoreVersions/v") => {
			json(json!({"data":version(os,"READY_FOR_REVIEW","MANUAL","b")}))
		}
		("PATCH", "/v1/reviewSubmissions/s") => {
			// Apple accepted the submission before the gateway lost its response.
			stage.store(SUBMITTED, SeqCst);
			StatusCode::BAD_GATEWAY.into_response()
		}
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

#[test]
fn creates_manual_versions_attaches_exact_build_and_recovers_lost_submission_response() {
	let key = apple_key().expect("test key");

	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let os = platform.api();
		let delivery = delivery(platform);
		let stage = AtomicUsize::new(0);
		let (base, seen) = store(Box::new(move |request, _| {
			manual_submission(request, os, &stage)
		}));
		let http = Http::default();
		let client = AppStore::new(&http, &base, &key);

		assert!(
			delivery
				.review(&client, "b", &metadata())
				.unwrap_err()
				.to_string()
				.contains("502")
		);
		assert_eq!(
			delivery.review(&client, "b", &metadata()).unwrap(),
			"WAITING_FOR_REVIEW"
		);
		let requests = seen.lock().unwrap();
		let body = |path: &str| {
			let writes: Vec<_> = requests
				.iter()
				.filter(|r| r.path == path && r.method != "GET")
				.collect();
			assert_eq!(writes.len(), 1, "{path}");
			serde_json::from_slice::<Value>(&writes[0].body).unwrap()["data"].clone()
		};
		let attrs = body("/v1/appStoreVersions")["attributes"].clone();
		assert_eq!(attrs["platform"], os);
		assert_eq!(attrs["releaseType"], "MANUAL");
		assert_eq!(
			body("/v1/appStoreVersionLocalizations")["attributes"]["whatsNew"],
			"Bug fixes"
		);

		assert_eq!(
			body("/v1/appStoreVersions/v/relationships/build")["id"],
			"b"
		);
		assert_eq!(body("/v1/reviewSubmissions")["attributes"]["platform"], os);
		assert_eq!(
			body("/v1/reviewSubmissionItems")["relationships"]["appStoreVersion"]["data"]["id"],
			"v"
		);
		assert_eq!(
			body("/v1/reviewSubmissions/s")["attributes"],
			json!({"submitted":true})
		);
		assert_eq!(requests.last().unwrap().method, "GET");
	}
}

fn existing_submission(request: &Seen, item_id: &str, release: &str, build: &str) -> Response {
	match (request.method.as_str(), request.path.as_str()) {
		("GET", "/v1/apps/123/appStoreVersions") => {
			json(json!({"data":[version("MAC_OS","READY_FOR_REVIEW","SCHEDULED","b")]}))
		}
		("GET", "/v1/reviewSubmissions") => json(draft("MAC_OS")),
		("GET", "/v1/reviewSubmissions/s/items") => json(item(item_id)),
		("GET", "/v1/apps/123/appInfos") => {
			json(json!({"data":[{"id":"live","attributes":{"state":"READY_FOR_DISTRIBUTION"}}]}))
		}
		("GET", "/v1/appInfos/live/appInfoLocalizations") => {
			json(json!({"data":[{"id":"l","attributes":{
			"locale":"en-US","privacyPolicyUrl":"https://example.com/privacy"
			}}]}))
		}
		("PATCH", "/v1/appStoreVersions/v") => json(json!({})),
		("GET", "/v1/appStoreVersions/v") => {
			json(json!({"data":version("MAC_OS","READY_FOR_REVIEW",release,build)}))
		}
		("PATCH", "/v1/reviewSubmissions/s") => {
			json(json!({"data":{"id":"s","attributes":{"platform":"MAC_OS","state":"IN_REVIEW"}}}))
		}
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

#[test]
fn resumes_a_single_matching_item_but_never_submits_an_unverified_release() {
	let key = apple_key().expect("test key");
	let delivery = delivery(StorePlatform::Macos);
	for (item_id, release, build, ok) in [
		("v", "MANUAL", "b", true),
		("other", "MANUAL", "b", false),
		("v", "AFTER_APPROVAL", "b", false),
		("v", "MANUAL", "other", false),
	] {
		let (base, seen) = store(Box::new(move |request, _| {
			existing_submission(request, item_id, release, build)
		}));
		let http = Http::default();
		let result = delivery.review(&AppStore::new(&http, &base, &key), "b", &metadata());
		assert_eq!(result.is_ok(), ok, "{result:?}");
		let requests = seen.lock().unwrap();
		assert!(!requests.iter().any(|r| r.method == "POST"));
		assert_eq!(
			requests
				.iter()
				.filter(|r| r.path == "/v1/reviewSubmissions/s")
				.count(),
			usize::from(ok)
		);

		if item_id == "v" {
			let patch = requests
				.iter()
				.find(|r| r.path == "/v1/appStoreVersions/v" && r.method == "PATCH")
				.unwrap();
			assert_eq!(
				serde_json::from_slice::<Value>(&patch.body).unwrap()["data"]["attributes"]["releaseType"],
				"MANUAL"
			);
		}
	}
}

#[test]
fn submitted_versions_must_still_be_manual_and_exact() {
	let key = apple_key().expect("test key");
	let d = delivery(StorePlatform::Ios);
	for (release, build, ok) in [
		("MANUAL", "b", true),
		("AFTER_APPROVAL", "b", false),
		("MANUAL", "other", false),
	] {
		let (base, seen) = store(Box::new(move |_, _| {
			json(json!({"data":[version("IOS","PENDING_DEVELOPER_RELEASE",release,build)]}))
		}));
		let http = Http::default();
		assert_eq!(
			d.review(&AppStore::new(&http, &base, &key), "b", &metadata())
				.is_ok(),
			ok
		);
		let requests = seen.lock().unwrap();
		assert_eq!(requests.len(), 1);
		assert_eq!(requests[0].method, "GET");
	}
}

#[test]
fn resume_times_out_without_uploading_when_apple_has_no_record() {
	let key = apple_key().expect("test key");
	let mut d = delivery(StorePlatform::Ios);
	d.resume = true;
	let (base, seen) = store(Box::new(|request, _| match request.path.as_str() {
		"/v1/apps/123" => json(app()),
		"/v1/builds" | "/v1/apps/123/buildUploads" => json(json!({"data":[]})),
		_ => StatusCode::NOT_FOUND.into_response(),
	}));

	let runner = Recorder::default();
	let http = Http::default();
	let error = d
		.deliver(&AppStore::new(&http, &base, &key), &d.artifact, &runner)
		.unwrap_err();
	assert!(error.to_string().contains("didn't finish"));

	assert!(runner.seen.borrow().is_empty());
	assert_eq!(
		seen.lock()
			.unwrap()
			.iter()
			.filter(|r| r.path == "/v1/builds")
			.count(),
		121
	);
}

// Files the recorded codesign and security commands would write. No real
// app, provisioning profile, identity, or signing key is used.
fn signed(dir: &Path, platform: StorePlatform) -> Recorder {
	let (name, key) = match platform {
		StorePlatform::Ios => ("iOS", "application-identifier"),
		StorePlatform::Macos => ("OSX", "com.apple.application-identifier"),
	};

	let entitlements = json!({(key):format!("{TEAM}.com.example.demo"),
		"com.apple.developer.team-identifier":TEAM,"com.apple.security.app-sandbox":true});
	plist::to_file_xml(dir.join("entitlements.plist"), &entitlements).unwrap();
	let mut profile = plist::to_value(&json!({"Platform":[name],"Entitlements":entitlements,
		"TeamIdentifier":[TEAM],"ApplicationIdentifierPrefix":[TEAM]}))
	.unwrap();
	let attrs = profile.as_dictionary_mut().unwrap();
	attrs.insert(
		"ExpirationDate".into(),
		plist::Value::Date(plist::Date::from_xml_format("2100-01-01T00:00:00Z").unwrap()),
	);
	attrs.insert(
		"DeveloperCertificates".into(),
		plist::Value::Array(vec![plist::Value::Data(vec![1, 2, 3])]),
	);
	profile.to_file_binary(dir.join("profile.plist")).unwrap();

	fs::write(dir.join("certificate0"), [1, 2, 3]).unwrap();
	Recorder {
		answer: Box::new(|tool| match tool.program.as_str() {
			"/usr/sbin/pkgutil" => {
				format!("    1. 3rd Party Mac Developer Installer: Example ({TEAM})")
			}
			"/usr/bin/codesign" if tool.read_stderr => format!(
				"Identifier=com.example.demo\nAuthority=Apple Distribution: Example ({TEAM})\nTeamIdentifier={TEAM}"
			),
			_ => panic!("unexpected output command {tool:?}"),
		}),
		..Recorder::default()
	}
}

#[test]
fn verifies_the_distribution_signature_and_rejects_debug_or_mismatched_identities() {
	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let dir = tempfile::tempdir().unwrap();
		let dir = dir.path();
		let d = delivery(platform);
		let mut runner = signed(dir, platform);
		let app = dir.join("Demo.app");
		d.verify_signing(&app, dir, &runner, TEAM).unwrap();

		{
			let tools = runner.seen.borrow();
			assert_eq!(tools[0].program, "/usr/bin/codesign");
			assert_eq!(
				&tools[0].args[..5],
				[
					"--verify",
					"--deep",
					"--strict",
					"-R",
					"=anchor apple generic"
				]
			);
			assert_eq!(tools[2].program, "/usr/bin/security");
			assert!(
				tools[2].args[3].ends_with(if platform == StorePlatform::Ios {
					"embedded.mobileprovision"
				} else {
					"embedded.provisionprofile"
				})
			);
		}

		assert!(d.verify_signing(&app, dir, &runner, "OTHER12345").is_err());
		for signing in [
			"Signature=adhoc",
			"Authority=Apple Development: Example (ABCDE12345)",
			"Authority=Developer ID Application: Example (ABCDE12345)",
			"Authority=Apple Distribution: Example (OTHER12345)",
		] {
			runner.answer = Box::new(move |_| {
				format!("Identifier=com.example.demo\n{signing}\nTeamIdentifier={TEAM}")
			});
			assert!(d.verify_signing(&app, dir, &runner, TEAM).is_err());
		}
	}
}

#[test]
fn profile_and_signed_entitlements_must_authorize_the_same_store_app() {
	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let tmp = tempfile::tempdir().unwrap();
		let dir = tmp.path();
		let d = delivery(platform);
		let runner = signed(dir, platform);
		let app = dir.join("Demo.app");
		let path = dir.join("profile.plist");
		let profile = plist::Value::from_file(&path).unwrap();

		let debug = if platform == StorePlatform::Ios {
			"get-task-allow"
		} else {
			"com.apple.security.get-task-allow"
		};
		for (key, value) in [
			("ProvisionedDevices", plist::Value::Array(vec![])),
			("ProvisionsAllDevices", true.into()),
			(
				"TeamIdentifier",
				plist::Value::Array(vec!["OTHER12345".into()]),
			),
			("Platform", plist::Value::Array(vec!["other".into()])),
			(
				"ExpirationDate",
				plist::Value::Date(plist::Date::from_xml_format("2000-01-01T00:00:00Z").unwrap()),
			),
			(
				"DeveloperCertificates",
				plist::Value::Array(vec![plist::Value::Data(vec![4])]),
			),
		] {
			let mut modified = profile.clone();
			modified
				.as_dictionary_mut()
				.unwrap()
				.insert(key.into(), value);
			modified.to_file_binary(&path).unwrap();
			assert!(d.verify_signing(&app, dir, &runner, TEAM).is_err(), "{key}");
		}
		let mut modified = profile.clone();
		modified
			.as_dictionary_mut()
			.unwrap()
			.get_mut("Entitlements")
			.unwrap()
			.as_dictionary_mut()
			.unwrap()
			.insert(debug.into(), true.into());
		modified.to_file_binary(&path).unwrap();
		assert!(d.verify_signing(&app, dir, &runner, TEAM).is_err());
		profile.to_file_binary(&path).unwrap();

		let ents = dir.join("entitlements.plist");
		let signed = plist::Value::from_file(&ents).unwrap();
		let app_key = if platform == StorePlatform::Ios {
			"application-identifier"
		} else {
			"com.apple.application-identifier"
		};
		for (key, value) in [
			(debug, true.into()),
			(app_key, "ABCDE12345.com.example.other".into()),
			("com.apple.developer.team-identifier", "OTHER12345".into()),
		] {
			let mut modified = signed.clone();
			modified
				.as_dictionary_mut()
				.unwrap()
				.insert(key.into(), value);
			modified.to_file_xml(&ents).unwrap();
			assert!(d.verify_signing(&app, dir, &runner, TEAM).is_err(), "{key}");
		}

		if platform == StorePlatform::Macos {
			let mut modified = signed;
			modified
				.as_dictionary_mut()
				.unwrap()
				.remove("com.apple.security.app-sandbox");
			modified.to_file_xml(&ents).unwrap();
			assert!(d.verify_signing(&app, dir, &runner, TEAM).is_err());
		}
	}
}

fn privacy_response(request: &Seen, data: &Value, current: &str) -> Response {
	let localization = |id: &str| {
		json(json!({"data":[{"id":id,"attributes":{"locale":"en-US","privacyPolicyUrl":current}}]}))
	};

	match (request.method.as_str(), request.path.as_str()) {
		("GET", "/v1/apps/123/appInfos") => json(json!({"data":data})),
		("GET", "/v1/appInfos/live/appInfoLocalizations") => localization("public"),
		("GET", "/v1/appInfos/draft/appInfoLocalizations") => localization("next"),
		("PATCH", "/v1/appInfoLocalizations/next") => StatusCode::NO_CONTENT.into_response(),
		_ => StatusCode::NOT_FOUND.into_response(),
	}
}

#[test]
fn privacy_writes_only_one_editable_localization_and_leaves_live_info_untouched() {
	let key = apple_key().expect("test key");
	let delivery = delivery(StorePlatform::Ios);
	let live = json!({"id":"live","attributes":{"state":"READY_FOR_DISTRIBUTION"}});
	let draft = json!({"id":"draft","attributes":{"state":"PREPARE_FOR_SUBMISSION"}});
	let policy = "https://example.com/privacy";
	for (data, current, ok, patch) in [
		(json!([live]), policy, true, false),
		(json!([live]), "old", false, false),
		(json!([live, draft]), "old", true, true),
		(json!([draft, draft]), "old", false, false),
		(json!([{"id":"unknown"}]), "old", false, false),
		(json!([]), "old", false, false),
	] {
		let (base, seen) = store(Box::new(move |request, _| {
			privacy_response(request, &data, current)
		}));
		let http = Http::default();
		let result = delivery.privacy(&AppStore::new(&http, &base, &key), policy);
		assert_eq!(result.is_ok(), ok, "{result:?}");
		let seen = seen.lock().unwrap();
		let writes: Vec<_> = seen.iter().filter(|r| r.method != "GET").collect();
		assert_eq!(writes.len(), usize::from(patch));

		if patch {
			assert_eq!(writes[0].path, "/v1/appInfoLocalizations/next");
		}
	}
}

#[test]
fn signing_team_must_be_pinned_and_agree_with_the_project() {
	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let mut d = delivery(platform);
		let mut config = LeptoskitConfig::default();
		assert_eq!(d.team(&config).unwrap(), TEAM);
		d.team_id = None;
		assert!(d.team(&config).is_err());
		config.native.apple_team_id = Some(TEAM.into());
		assert_eq!(d.team(&config).unwrap(), TEAM);

		d.team_id = Some("OTHER12345".into());
		assert!(d.team(&config).is_err());
	}
}

#[test]
fn a_failed_signature_check_stops_before_reading_entitlements() {
	struct Invalid;
	impl Runner for Invalid {
		fn run(&self, tool: &Tool) -> Result<()> {
			assert_eq!(tool.args[0], "--verify");
			anyhow::bail!("invalid signature")
		}

		fn output(&self, _: &Tool) -> Result<String> {
			panic!("must not inspect an unverified signature")
		}
	}

	for platform in [StorePlatform::Ios, StorePlatform::Macos] {
		let error = delivery(platform)
			.verify_signing(Path::new("Demo.app"), Path::new("."), &Invalid, TEAM)
			.unwrap_err();
		assert!(error.to_string().contains("invalid Apple app signature"));
	}
}
