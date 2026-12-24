use std::os::unix::fs::PermissionsExt as _;

use super::*;

fn summary(code: u64, state: &str) -> Value {
	json!({
		"track": "production", "releaseName": if code == 42 { "1.4.0" } else { "1.3.0" },
		"activeArtifacts": [{"versionCode": code}],
		"releaseLifecycleState": format!("RELEASE_LIFECYCLE_STATE_{state}")
	})
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
	Review,
	AlreadyPublished,
	PublishedOnCommit,
	CommitLost,
	InReviewConflict,
	UploadLost,
	TrackLost,
	NoApp,
	Partial,
	Halted,
	WrongHash,
	SharedWearCode,
	NotVisible,
	Rejected,
	Draft,
	NotSent,
	WrongTrack,
	WrongName,
	RepeatedPage,
	Duplicate,
}

impl Case {
	fn server(self, package: &str) -> (String, StoreServer) {
		let app = format!("/androidpublisher/v3/applications/{package}");
		let committed = AtomicBool::new(false);
		store(Box::new(move |request, _| {
			self.respond(request, &app, &committed)
		}))
	}

	// Lifecycle reads use the application URL. Only bundle uploads use the upload URL.
	fn respond(self, request: &Seen, app: &str, committed: &AtomicBool) -> Response {
		let path = request.path.as_str();

		match (request.method.as_str(), path) {
			("POST", "/token") => reply(json!({"access_token":"mock-token"})),

			("GET", _) if path == format!("{app}/tracks/production/releases") => {
				self.releases(committed.load(Ordering::SeqCst), &request.query)
			}

			("POST", _) if path == format!("{app}/edits") => reply(json!({"id":"edit-1"})),

			("GET", _) if path.ends_with("/edits/edit-1/tracks") => self.tracks(),

			("GET", _) if path.ends_with("/edits/edit-1/bundles") => self.bundles(),

			("POST", _) if path == format!("/upload{app}/edits/edit-1/bundles") => self.upload(),

			("PUT", _) if path == format!("{app}/edits/edit-1/tracks/production") => {
				self.update_track(&request.body)
			}

			("POST", _) if path == format!("{app}/edits/edit-1:commit") => self.commit(committed),
			("DELETE", _) => StatusCode::NO_CONTENT.into_response(),
			_ => StatusCode::NOT_FOUND.into_response(),
		}
	}

	fn releases(self, sent: bool, query: &str) -> Response {
		if self == Self::AlreadyPublished || (sent && self == Self::PublishedOnCommit) {
			return reply(json!({"releases":[summary(42,"PUBLISHED")]}));
		}

		if self == Self::NoApp {
			return reply(json!({"releases":[]}));
		}

		if !sent || self == Self::NotVisible {
			return reply(json!({"releases":[summary(40,"PUBLISHED")]}));
		}

		if query.is_empty() {
			return reply(json!({"releases":[summary(40,"PUBLISHED")],"nextPageToken":"a+b&c"}));
		}

		assert_eq!(query, "pageToken=a%2Bb%26c");

		self.second_page()
	}

	fn second_page(self) -> Response {
		let mut release = summary(
			42,
			match self {
				Self::Rejected => "NOT_APPROVED",
				Self::Draft => "DRAFT",
				Self::NotSent => "NOT_SENT_FOR_REVIEW",
				Self::CommitLost => "APPROVED_NOT_PUBLISHED",
				_ => "IN_REVIEW",
			},
		);

		match self {
			Self::WrongTrack => release["track"] = json!("internal"),
			Self::WrongName => release["releaseName"] = json!("1.4.1"),
			Self::RepeatedPage => {
				return reply(json!({"releases":[release],"nextPageToken":"a+b&c"}));
			}
			_ => {}
		}

		let mut releases = vec![release.clone()];

		if self == Self::Duplicate {
			releases.push(release);
		}

		reply(json!({"releases":releases}))
	}

	fn tracks(self) -> Response {
		let status = match self {
			Self::Partial => "inProgress",
			Self::Halted => "halted",
			_ => "completed",
		};
		let code = if self == Self::AlreadyPublished {
			"42"
		} else {
			"40"
		};
		let wear = if self == Self::SharedWearCode {
			"42"
		} else {
			"41"
		};

		reply(json!({"tracks":[
			{"track":"production","releases":[{"status":status,"versionCodes":[code]}]},
			{"track":"wear:production","releases":[{"status":"completed","versionCodes":[wear]}]}
		]}))
	}

	fn bundles(self) -> Response {
		let mut bundles = vec![json!({"versionCode":40,"sha256":"0".repeat(64)})];

		if self == Self::AlreadyPublished {
			bundles.push(bundle());
		}

		reply(json!({"bundles":bundles}))
	}

	fn upload(self) -> Response {
		match self {
			Self::UploadLost => StatusCode::BAD_GATEWAY.into_response(),
			Self::WrongHash => reply(json!({"versionCode":42,"sha256":"0".repeat(64)})),
			_ => reply(bundle()),
		}
	}

	fn update_track(self, body: &[u8]) -> Response {
		if self == Self::TrackLost {
			return StatusCode::BAD_GATEWAY.into_response();
		}

		reply(serde_json::from_slice(body).unwrap())
	}

	fn commit(self, committed: &AtomicBool) -> Response {
		if self == Self::InReviewConflict {
			return StatusCode::BAD_REQUEST.into_response();
		}

		// A review conflict leaves the edit uncommitted. A lost response follows a successful commit.
		committed.store(true, Ordering::SeqCst);

		if self == Self::CommitLost {
			return StatusCode::BAD_GATEWAY.into_response();
		}

		reply(json!({"id":"edit-1"}))
	}
}

fn check_receipt(path: &Path, args: &Args, observed: Option<&str>) {
	assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
	let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
	assert!(!saved.to_string().contains("mock-token"));

	if let Some(status) = observed {
		assert_eq!(
			saved,
			json!({
				"package": args.bundle_id, "track": "production", "version": "1.4.0",
				"build": 42, "sha256": args.sha256, "edit": "edit-1",
				"confirming": true, "observed": status
			})
		);
	} else {
		assert!(saved.get("observed").is_none());
	}
}

fn check_cached_status(
	path: &Path,
	args: &Args,
	submit: impl Fn(&Args) -> Result<&'static str>,
	seen: &StoreServer,
) {
	let original: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
	for (field, invalid) in [
		("confirming", json!(false)),
		("edit", json!("")),
		("track", json!("internal")),
		("version", json!("1.5.0")),
		("package", json!("other.app")),
		("build", json!(43)),
		("sha256", json!("0".repeat(64))),
		("observed", json!("UNKNOWN")),
	] {
		let mut changed = original.clone();
		changed[field] = invalid;
		fs::write(path, changed.to_string()).unwrap();
		let count = seen.lock().unwrap().len();
		assert!(submit(args).is_err(), "{field}");
		assert_eq!(seen.lock().unwrap().len(), count);
	}
	let mut stale = original;
	stale["observed"] = json!("PUBLISHED");
	fs::write(path, stale.to_string()).unwrap();
	let count = seen.lock().unwrap().len();
	assert_eq!(submit(args).unwrap(), "IN_REVIEW");
	assert!(seen.lock().unwrap().len() > count);

	check_receipt(path, args, Some("IN_REVIEW"));
}

fn pilot_config(root: &Path, package: &str) -> LeptoskitConfig {
	LeptoskitConfig::from_toml(
		&format!(
			r#"
		[app]
		name = "Pilot"
		version = "1.4.0"
		platforms = ["web", "android"]
		[native]
		package_id = "{package}"
		[publish.play]
		track = "internal"
	"#
		),
		root,
	)
	.unwrap()
}

// Even an ambiguous write must leave enough evidence to reconcile with GETs alone.
fn run(case: Case, package: &str, account: &Secret) {
	let dir = tempfile::tempdir().unwrap();
	let root = dir.path();
	let state = root.join("private");
	let mut args = parse("42", SUBMIT).unwrap();
	args.bundle_id = package.to_owned();
	args.artifact = root.join("app.aab");
	args.state_dir = Some(state.clone());

	fs::write(&args.artifact, bundle_bytes()).unwrap();
	fs::write(root.join("build.json"), r#"{"build":42}"#).unwrap();
	let config = pilot_config(root, package);
	let (base, seen) = case.server(package);
	let http = Http::direct();
	let client =
		play::Play::connect(&http, &base, &format!("{base}/token"), account, package).unwrap();
	let submit = |args: &Args| {
		let bytes = args.verify(root, &config, |path| {
			assert_eq!(fs::read(path)?, bundle_bytes());
			Ok(MANIFEST.replace("com.example.notes", package))
		})?;
		args.submit_review(&client, root, bytes)
	};

	let initial = submit(&args);

	match case {
		Case::Review => assert_eq!(initial.unwrap(), "IN_REVIEW"),
		Case::AlreadyPublished => assert_eq!(initial.unwrap(), "PUBLISHED"),
		Case::NoApp => {
			assert_eq!(
				initial.unwrap_err().to_string(),
				"managed review requires an already published production app. For a first publication, set up Closed testing manually in Play Console"
			);
			check_no_app_requests(package, &seen.lock().unwrap());
		}
		Case::PublishedOnCommit => assert!(
			initial
				.unwrap_err()
				.to_string()
				.contains("PUBLISHED immediately")
		),
		_ => assert!(initial.is_err(), "{case:?}"),
	}

	let count = seen.lock().unwrap().len();

	if case != Case::NoApp {
		assert!(submit(&args).is_err());
		assert_eq!(seen.lock().unwrap().len(), count);
		let receipt = state.join(format!("{package}-production-42.json"));
		assert_eq!(
			state.metadata().unwrap().permissions().mode() & 0o777,
			0o700
		);

		let observed = match case {
			Case::Review => Some("IN_REVIEW"),
			Case::AlreadyPublished | Case::PublishedOnCommit => Some("PUBLISHED"),
			_ => None,
		};

		check_receipt(&receipt, &args, observed);
		args.resume = true;
		let resumed = submit(&args);
		// A lost commit has the legacy receipt shape without an observation.
		let expected = if case == Case::CommitLost {
			Some("APPROVED_NOT_PUBLISHED")
		} else {
			observed
		};

		if let Some(status) = expected {
			assert_eq!(resumed.unwrap(), status);
			assert!(seen.lock().unwrap().len() > count);
		} else {
			assert!(resumed.is_err(), "{case:?}");
		}

		check_receipt(&receipt, &args, expected);

		if case == Case::Review {
			check_cached_status(&receipt, &args, submit, &seen);
		}

		assert!(
			seen.lock().unwrap()[count..]
				.iter()
				.all(|request| request.method == "GET")
		);

		if case == Case::CommitLost {
			args.sha256 = "0".repeat(64);
			assert!(args.submit_review(&client, root, bundle_bytes()).is_err());
			fs::set_permissions(&receipt, fs::Permissions::from_mode(0o644)).unwrap();
			args.sha256 = hex::encode(Sha256::digest(bundle_bytes()));
			assert!(submit(&args).is_err());
		}
	}

	check_requests(case, &seen.lock().unwrap());
}

fn check_no_app_requests(package: &str, requests: &[Seen]) {
	let [auth, history] = requests else {
		panic!("expected only authentication and a production history read for {package}");
	};
	assert_eq!(auth.method, "POST");
	assert_eq!(auth.path, "/token");
	assert_eq!(history.method, "GET");
	assert_eq!(
		history.path,
		format!("/androidpublisher/v3/applications/{package}/tracks/production/releases")
	);
	assert!(history.query.is_empty() && history.body.is_empty());
}

fn check_requests(case: Case, requests: &[Seen]) {
	let mut writes = Vec::new();

	for request in requests.iter().skip(1) {
		assert!(!request.path.contains("internal"));

		if request.path.starts_with("/upload/") {
			assert_eq!(request.body, bundle_bytes());
			writes.push("upload");
		} else if request.method == "PUT" {
			assert_eq!(
				serde_json::from_slice::<Value>(&request.body).unwrap(),
				json!({"track":"production","releases":[{"name":"1.4.0","versionCodes":["42"],"status":"completed"}]})
			);

			writes.push("track");
		} else if request.path.ends_with(":commit") {
			assert_eq!(request.query, "changesInReviewBehavior=ERROR_IF_IN_REVIEW");
			writes.push("commit");
		}
	}

	let expected: &[&str] = match case {
		Case::AlreadyPublished
		| Case::Partial
		| Case::Halted
		| Case::SharedWearCode
		| Case::NoApp => &[],
		Case::UploadLost | Case::WrongHash => &["upload"],
		Case::TrackLost => &["upload", "track"],
		_ => &["upload", "track", "commit"],
	};

	assert_eq!(writes, expected, "{case:?}");
}

#[test]
fn pilots_submit_production_for_review_and_reconcile_without_replaying_writes() {
	let account = checked_account(&google_account()).unwrap();

	for package in ["dev.leptoskit.quant", "com.openbudget.app"] {
		for case in [
			Case::Review,
			Case::CommitLost,
			Case::AlreadyPublished,
			Case::PublishedOnCommit,
			Case::NoApp,
		] {
			run(case, package, &account);
		}
	}
	for case in [
		Case::InReviewConflict,
		Case::UploadLost,
		Case::TrackLost,
		Case::Partial,
		Case::Halted,
		Case::WrongHash,
		Case::SharedWearCode,
		Case::NotVisible,
		Case::Rejected,
		Case::Draft,
		Case::NotSent,
		Case::WrongTrack,
		Case::WrongName,
		Case::RepeatedPage,
		Case::Duplicate,
	] {
		run(case, "dev.leptoskit.quant", &account);
	}
}
