use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use axum::response::Response;
use clap::Parser as _;
use serde_json::json;

use super::*;
use crate::cli::Cli;
use crate::publish::PublishCommand;
use crate::publish::tests::Seen;
use crate::publish::tests::StoreServer;
use crate::publish::tests::google_account;
use crate::publish::tests::json as reply;
use crate::publish::tests::store;

#[cfg(unix)]
mod review;

const RUNTIME: &str = "base/assets/codepush.json";

fn bundle_bytes() -> Vec<u8> {
	crate::extension::zip::archive(&[(RUNTIME.into(), br#"{"enabled":false}"#.to_vec())]).unwrap()
}

#[test]
fn runtime_must_be_one_regular_entry_with_an_explicit_disabled_boolean() {
	use crate::extension::zip::archive;

	let valid = (RUNTIME.to_owned(), br#"{"enabled":false}"#.to_vec());
	AndroidArtifact::Aab
		.verify_runtime(&bundle_bytes())
		.unwrap();
	let compressed = |size| {
		let value = json!({"enabled":false, "app":"a".repeat(size)});
		archive(&[(RUNTIME.into(), value.to_string().into_bytes())]).unwrap()
	};
	AndroidArtifact::Aab
		.verify_runtime(&compressed(1024))
		.unwrap();
	assert!(
		AndroidArtifact::Aab
			.verify_runtime(&compressed(1024 * 1024))
			.is_err()
	);
	for json in [
		"{}",
		"null",
		"[false]",
		"{",
		r#"{"enabled":false}{}"#,
		r#"{"enabled":true}"#,
		r#"{"enabled":"false"}"#,
		r#"{"enabled":0}"#,
		r#"{"enabled":null}"#,
		r#"{"enabled":true,"enabled":false}"#,
		r#"{"enabled":false,"enabled":false}"#,
	] {
		let bytes = archive(&[(RUNTIME.into(), json.as_bytes().to_vec())]).unwrap();
		assert!(
			AndroidArtifact::Aab.verify_runtime(&bytes).is_err(),
			"{json}"
		);
	}
	assert!(
		AndroidArtifact::Aab
			.verify_runtime(&archive(&[]).unwrap())
			.is_err()
	);
	assert!(
		AndroidArtifact::Aab
			.verify_runtime(b"not an archive")
			.is_err()
	);

	for name in [
		RUNTIME,
		"feature/assets/codepush.json",
		"base/assets/CODEPUSH.json",
		"base/assets/../assets/codepush.json",
		"/base/assets/codepush.json",
		"base/assets/./codepush.json",
		"base/assets//codepush.json",
		r"base\assets\codepush.json",
		"base/assets/codepush.json/",
		"base/assets/codepush.json\0extra",
	] {
		let bytes = archive(&[valid.clone(), (name.to_owned(), valid.1.clone())]).unwrap();
		assert!(
			AndroidArtifact::Aab.verify_runtime(&bytes).is_err(),
			"{name}"
		);
	}
	let mut mismatch = bundle_bytes();
	// Mutate only the local filename. The central directory still has the expected name.
	mismatch[30] = b'x';
	assert!(AndroidArtifact::Aab.verify_runtime(&mismatch).is_err());
	let mut symlink = bundle_bytes();
	let central = symlink.windows(4).position(|m| m == b"PK\x01\x02").unwrap();
	symlink[central + 40..central + 42].copy_from_slice(&0o120_777_u16.to_le_bytes());
	assert!(AndroidArtifact::Aab.verify_runtime(&symlink).is_err());
}

#[test]
fn signed_runtime_overrides_cannot_bypass_the_project_check_for_either_pilot() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	fs::write(root.join("build.json"), r#"{"build":42}"#).unwrap();
	let bytes =
		crate::extension::zip::archive(&[(RUNTIME.into(), br#"{"enabled":true}"#.to_vec())])
			.unwrap();
	let path = root.join("pilot.aab");
	fs::write(&path, &bytes).unwrap();

	for package in ["dev.leptoskit.quant", "com.openbudget.app"] {
		let mut config = LeptoskitConfig::default();
		config.native.package_id = package.into();
		config.app.version = "1.4.0".parse().unwrap();
		config.app.platforms = vec![Platform::Android];
		config.codepush.enabled = false;
		for flags in [
			&["--preflight"][..],
			&["--upload-draft", "--declarations-confirmed"],
			SUBMIT,
		] {
			let mut args = parse("42", flags).unwrap();
			args.bundle_id = package.into();
			args.artifact = path.clone();
			args.sha256 = hex::encode(Sha256::digest(&bytes));
			let error = args.verify(root, &config, |_| unreachable!()).unwrap_err();
			assert!(format!("{error:#}").contains("the signed AAB must disable CodePush"));
		}
	}
}
const MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"
	package="com.example.notes" android:versionCode="42" android:versionName="1.4.0">
	<application android:debuggable="false"/></manifest>"#;

fn parse(number: &str, flags: &[&str]) -> Result<Args> {
	let digest = hex::encode(Sha256::digest(bundle_bytes()));
	let cli = Cli::try_parse_from(
		[
			"lk",
			"publish",
			"play-artifact",
			"--artifact",
			"notes.aab",
			"--sha256",
			&digest,
			"--bundle-id",
			"com.example.notes",
			"--marketing-version",
			"1.4.0",
			"--build-number",
			number,
		]
		.into_iter()
		.chain(flags.iter().copied()),
	)?;
	let crate::cli::Command::Publish {
		command: Some(PublishCommand::PlayArtifact(args)),
		..
	} = cli.command
	else {
		panic!()
	};
	Ok(*args)
}

#[test]
fn requires_exactly_one_mode_and_explicit_readiness_for_upload() {
	assert!(parse("42", &["--preflight"]).unwrap().preflight);
	assert!(
		parse("42", &["--upload-draft", "--declarations-confirmed"])
			.unwrap()
			.upload_draft
	);
	for flags in [
		&[][..],
		&["--upload-draft"],
		&["--declarations-confirmed"],
		&["--preflight", "--credentials", "keys"],
		&["--upload-draft", "--declarations-confirmed", "--preflight"],
		&["--upload-draft", "--declarations-confirmed", "--submit"],
		&["--preflight", "--dry-run"],
	] {
		assert!(parse("42", flags).is_err(), "{flags:?}");
	}

	for number in ["0", "-1", "2100000001", "auto"] {
		assert!(parse(number, &["--preflight"]).is_err());
	}

	assert!(Cli::try_parse_from(["lk", "publish", "--preflight", "app_store", "play"]).is_ok());
	assert!(Cli::try_parse_from(["lk", "publish", "play", "--submit"]).is_ok());
}

const SUBMIT: &[&str] = &[
	"--submit",
	"--track",
	"production",
	"--declarations-confirmed",
	"--managed-publishing-confirmed",
];

#[test]
fn review_needs_both_confirmations_and_an_explicit_production_track() {
	assert!(parse("42", SUBMIT).unwrap().submit);
	assert!(parse("42", &["--preflight", "--track", "production"]).is_ok());

	for omit in 0..SUBMIT.len() {
		let mut flags = SUBMIT.to_vec();
		flags.remove(omit);
		assert!(parse("42", &flags).is_err(), "{flags:?}");
	}
	for other in [
		"internal",
		"alpha",
		"beta",
		"wear:production",
		"production/../internal",
	] {
		let mut flags = SUBMIT.to_vec();
		flags[2] = other;
		assert!(parse("42", &flags).is_err());
	}

	assert!(parse("42", &["--preflight", "--resume"]).is_err());
	assert!(
		parse(
			"42",
			&["--upload-draft", "--declarations-confirmed", "--resume"]
		)
		.is_err()
	);
}

#[test]
fn all_modes_require_android_and_disabled_codepush_before_inspection() {
	let dir = tempfile::tempdir().unwrap();
	let mut config = LeptoskitConfig::default();
	for flags in [
		&["--preflight"][..],
		&["--upload-draft", "--declarations-confirmed"],
		SUBMIT,
	] {
		let args = parse("42", flags).unwrap();
		let reason = |config: &LeptoskitConfig| {
			args.verify(dir.path(), config, |_| unreachable!())
				.unwrap_err()
				.to_string()
		};
		config.app.platforms = vec![Platform::Web];
		config.codepush.enabled = false;
		assert!(reason(&config).contains("android in app.platforms"));
		config.app.platforms.push(Platform::Android);
		config.codepush.enabled = true;
		assert!(reason(&config).contains("codepush.enabled = false"));
	}
}

#[test]
fn rejects_non_google_token_uris_and_pins_the_checked_file_contents() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("account.json");
	let path = Secret::new(file.display().to_string());
	for uri in [
		json!("https://oauth2.googleapis.com.evil.invalid/token"),
		json!("https://oauth2.googleapis.com@evil.invalid/token"),
		json!("http://oauth2.googleapis.com/token"),
		json!("https://oauth2.googleapis.com/token?private=value"),
		json!(null),
	] {
		let key = json!({"token_uri":uri,"private_key":"mock-private-value"}).to_string();
		fs::write(&file, &key).unwrap();

		for input in [&Secret::new(key), &path] {
			let error = checked_account(input).unwrap_err().to_string();
			assert!(error.contains("token_uri"));
			assert!(!error.contains("private"));
		}
	}

	let key = json!({"token_uri":"https://oauth2.googleapis.com/token","client_email":"mock"});
	fs::write(&file, key.to_string()).unwrap();
	let checked = checked_account(&path).unwrap();
	fs::write(&file, "{}").unwrap();
	assert_eq!(
		serde_json::from_str::<Value>(checked.expose()).unwrap(),
		key
	);
	assert!(checked_account(&google_account()).is_ok());
}

#[test]
fn does_not_follow_a_redirect_when_exchanging_the_service_account_assertion() {
	let (destination, redirected) = store(Box::new(|_, _| reply(json!({"access_token":"wrong"}))));
	let (base, seen) = store(Box::new(move |_, _| {
		(
			StatusCode::TEMPORARY_REDIRECT,
			[("location", destination.clone())],
		)
			.into_response()
	}));
	let http = Http::direct();
	let account = checked_account(&google_account()).unwrap();
	let client = play::Play::connect(
		&http,
		&base,
		&format!("{base}/token"),
		&account,
		"com.example.notes",
	);
	assert!(client.is_err());
	assert_eq!(seen.lock().unwrap().len(), 1);
	assert!(redirected.lock().unwrap().is_empty());
}

#[test]
fn checks_the_signed_snapshot_against_the_project_and_counter() {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	let config = LeptoskitConfig::from_toml(
		r#"
		[app]
		name = "Notes"
		version = "1.4.0"
		platforms = ["web", "android"]
		[native]
		package_id = "com.example.notes"
		[publish.play]
	"#,
		root,
	)
	.unwrap();
	let mut args = parse("42", &["--preflight"]).unwrap();
	args.artifact = root.join("notes.aab");
	fs::write(&args.artifact, bundle_bytes()).unwrap();
	let counter = root.join("build.json");
	assert!(args.verify(root, &config, |_| unreachable!()).is_err());
	for bad in [
		"{}",
		"null",
		r#"{"build":0}"#,
		r#"{"build":41}"#,
		r#"{"build":"42"}"#,
	] {
		fs::write(&counter, bad).unwrap();
		assert!(args.verify(root, &config, |_| unreachable!()).is_err());
	}
	fs::write(&counter, r#"{"build":42}"#).unwrap();
	for bad in [
		Args {
			bundle_id: "other.app".into(),
			..args.clone()
		},
		Args {
			marketing_version: "1.4.1".into(),
			..args.clone()
		},
		Args {
			sha256: "0".repeat(64),
			..args.clone()
		},
		Args {
			artifact: root.join("notes.apk"),
			..args.clone()
		},
	] {
		assert!(bad.verify(root, &config, |_| unreachable!()).is_err());
	}

	assert!(
		args.verify(root, &config, |_| anyhow::bail!("unsigned"))
			.is_err()
	);
	for bad in [
		MANIFEST.replace("com.example.notes", "other.app"),
		MANIFEST.replace("1.4.0", "1.4.1"),
		MANIFEST.replace("42", "43"),
		MANIFEST.replace("false", "true"),
		"not XML".into(),
	] {
		assert!(args.verify(root, &config, |_| Ok(bad)).is_err());
	}
	let bytes = args
		.verify(root, &config, |path| {
			fs::write(&args.artifact, "replacement")?;
			assert_eq!(fs::read(path)?, bundle_bytes());
			Ok(MANIFEST.into())
		})
		.unwrap();
	assert_eq!(bytes, bundle_bytes());
	assert_eq!(fs::read_to_string(counter).unwrap(), r#"{"build":42}"#);
}

#[test]
fn only_self_signed_upload_key_warnings_are_allowed() {
	let signed = "jar verified, with signer errors.\n\nError: \nThis jar contains entries whose certificate chain is invalid. Reason: PKIX path building failed: untrusted\nThis jar contains entries whose signer certificate is self-signed.";
	assert!(self_signed_only(signed));
	assert!(!self_signed_only("jar is unsigned."));
	assert!(!self_signed_only(&format!(
		"{signed}\nThis jar contains entries whose signer certificate has expired."
	)));
}

fn draft() -> Value {
	json!({"name":"1.4.0", "status":"draft", "versionCodes":["42"]})
}

fn bundle() -> Value {
	json!({"versionCode":42,"sha256":hex::encode(Sha256::digest(bundle_bytes()))})
}

#[test]
fn blocks_collisions_malformed_state_and_partial_retries() {
	let args = parse("42", &["--upload-draft", "--declarations-confirmed"]).unwrap();
	let old = json!({"versionCode":41,"sha256":"0".repeat(64)});
	let empty = json!({"track":"internal"});
	let exact = json!({"track":"internal","releases":[draft()]});
	for (tracks, bundles) in [
		(json!([]), json!([old])),
		(json!([empty]), json!([])),
		(json!([empty]), json!([bundle()])),
		(
			json!([empty]),
			json!([{"versionCode":43,"sha256":"0".repeat(64)}]),
		),
		(json!([empty]), json!([{"versionCode":"invalid"}])),
		(json!([exact]), json!([old])),
		(
			json!([exact]),
			json!([{"versionCode":42,"sha256":"0".repeat(64)}]),
		),
		(json!([exact]), json!([{"versionCode":42}])),
		(json!([exact, empty]), json!([bundle()])),
		(
			json!([{"track":"internal","releases":[draft(),draft()]}]),
			json!([bundle()]),
		),
		(
			json!([{"track":"internal","releases":[{"status":"completed","versionCodes":["41"]}]}]),
			json!([old]),
		),
		(
			json!([{"track":"internal","releases":[{"status":"draft","versionCodes":["42"],"name":"other"}]}]),
			json!([bundle()]),
		),
		(
			json!([empty,{"track":"wear:production","releases":[{"status":"completed","versionCodes":["43"]}]}]),
			json!([old]),
		),
		(
			json!([exact,{"track":"wear:beta","releases":[{"status":"draft","versionCodes":["42"]}]}]),
			json!([bundle()]),
		),
		(
			json!([empty,{"track":"beta","releases":[{"status":"unexpected","versionCodes":["1"]}]}]),
			json!([old]),
		),
	] {
		assert!(
			args.already_present(
				"internal",
				&draft(),
				json!({"tracks": tracks}),
				json!({"bundles": bundles})
			)
			.is_err(),
			"{tracks} {bundles}"
		);
	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Scenario {
	Success,
	LostCommit,
	Review,
	NoApp,
	WrongHash,
	WrongCode,
	WrongStatus,
}

impl Scenario {
	fn server(self) -> (String, StoreServer) {
		let committed = AtomicBool::new(false);
		store(Box::new(move |request, _| {
			self.respond(request, &committed)
		}))
	}

	// The draft becomes visible to both list endpoints only after the edit commits.
	fn respond(self, request: &Seen, committed: &AtomicBool) -> Response {
		let present = committed.load(Ordering::SeqCst);

		match (request.method.as_str(), request.path.as_str()) {
			("POST", "/token") => reply(json!({"access_token":"mock-token"})),

			("POST", "/androidpublisher/v3/applications/com.example.notes/edits") => match self {
				Self::NoApp => StatusCode::NOT_FOUND.into_response(),
				_ => reply(json!({"id":"1"})),
			},

			("GET", path) if path.ends_with("/tracks") => draft_tracks(present),

			("GET", path) if path.ends_with("/bundles") => draft_bundles(present),

			("POST", path) if path.ends_with("/bundles") => self.upload(),

			("PUT", path) if path.ends_with("/tracks/internal") => self.update_track(&request.body),

			("POST", path) if path.ends_with(":commit") => self.commit(committed),
			("DELETE", _) => StatusCode::NO_CONTENT.into_response(),
			_ => StatusCode::NOT_FOUND.into_response(),
		}
	}

	fn upload(self) -> Response {
		let mut uploaded = bundle();

		match self {
			Self::WrongCode => uploaded["versionCode"] = json!(41),
			Self::WrongHash => uploaded["sha256"] = json!("0".repeat(64)),
			_ => {}
		}

		reply(uploaded)
	}

	fn update_track(self, body: &[u8]) -> Response {
		let mut track: Value = serde_json::from_slice(body).unwrap();

		if self == Self::WrongStatus {
			track["releases"][0]["status"] = json!("completed");
		}

		reply(track)
	}

	fn commit(self, committed: &AtomicBool) -> Response {
		if self == Self::Review {
			return StatusCode::BAD_REQUEST.into_response();
		}

		// A lost response still leaves a visible draft for the next edit.
		committed.store(true, Ordering::SeqCst);

		if self == Self::LostCommit {
			return StatusCode::BAD_GATEWAY.into_response();
		}

		reply(json!({"id":"1"}))
	}
}

fn check_draft_requests(scenario: Scenario, requests: &[Seen]) {
	let methods: Vec<_> = requests
		.iter()
		.skip(1)
		.map(|request| request.method.as_str())
		.collect();

	let expected: &[&str] = match scenario {
		Scenario::Success => &["POST", "GET", "GET", "POST", "PUT", "POST"],
		Scenario::LostCommit => &[
			"POST", "GET", "GET", "POST", "PUT", "POST", "DELETE", "POST", "GET", "GET", "DELETE",
		],
		Scenario::NoApp => &["POST"],
		Scenario::Review => &["POST", "GET", "GET", "POST", "PUT", "POST", "DELETE"],
		Scenario::WrongHash | Scenario::WrongCode => &["POST", "GET", "GET", "POST", "DELETE"],
		Scenario::WrongStatus => &["POST", "GET", "GET", "POST", "PUT", "DELETE"],
	};

	assert_eq!(methods, expected, "{scenario:?}");

	for request in requests.iter().skip(1) {
		assert_eq!(request.authorization, "Bearer mock-token");

		if request.method == "PUT" {
			assert_eq!(
				serde_json::from_slice::<Value>(&request.body).unwrap(),
				json!({"track":"internal","releases":[draft()]})
			);
		} else if request.path.ends_with(":commit") {
			assert_eq!(request.query, "changesInReviewBehavior=ERROR_IF_IN_REVIEW");
			assert!(request.body.is_empty());
		} else if request.path.starts_with("/upload/") {
			assert_eq!(request.body, bundle_bytes());
		}
	}
}

fn draft_tracks(present: bool) -> Response {
	let releases = if present { vec![draft()] } else { vec![] };
	reply(json!({"tracks":[{"track":"internal","releases":releases}]}))
}

fn draft_bundles(present: bool) -> Response {
	let mut bundles = vec![json!({"versionCode":40,"sha256":"1".repeat(64)})];

	if present {
		bundles.push(bundle());
	}

	reply(json!({"bundles":bundles}))
}

#[test]
fn play_uploads_only_a_draft_and_reconciles_an_ambiguous_commit() {
	let args = parse("42", &["--upload-draft", "--declarations-confirmed"]).unwrap();
	let account = google_account();
	let http = Http::direct();
	for scenario in [
		Scenario::Success,
		Scenario::LostCommit,
		Scenario::Review,
		Scenario::NoApp,
		Scenario::WrongHash,
		Scenario::WrongCode,
		Scenario::WrongStatus,
	] {
		let (base, seen) = scenario.server();
		let client = play::Play::connect(
			&http,
			&base,
			&format!("{base}/token"),
			&account,
			&args.bundle_id,
		)
		.unwrap();
		let upload = || args.publish(&client, "internal", bundle_bytes());
		let result = upload();

		if scenario == Scenario::Success {
			assert_eq!(result.unwrap(), "draft created");
		} else {
			assert!(result.is_err(), "{scenario:?}");
		}

		if scenario == Scenario::LostCommit {
			assert_eq!(upload().unwrap(), "draft already present");
		}

		check_draft_requests(scenario, &seen.lock().unwrap());
	}
}
