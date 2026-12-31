//! `lk cloud deploy` giving a project without a logo the app's icon, and
//! never letting the logo change how a deploy goes.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_config::LeptoskitConfig;

use super::*;

/// What the cloud was asked, in order.
type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// How the test cloud answers what a deploy asks about the logo.
#[derive(Clone, Copy)]
enum Cloud {
	/// The project has no logo, and keeps the one it's offered.
	Keeps,
	/// The project has a logo.
	HasOne,
	/// A cloud from before `suggest_project_picture`.
	Older,
	/// A cloud that fails whatever it's asked about the project.
	Failing,
}

/// The deployment the cloud queued.
fn queued() -> Value {
	json!({
		"id": "00000000-0000-0000-0000-000000000003",
		"project": "notes",
		"environment": "production",
		"number": 4,
		"state": { "state": "queued" },
		"source": { "kind": "upload", "archive": format!("sha256:{}", "0".repeat(64)) },
		"rollback_of": null,
		"signer": {
			"by": {
				"kind": "token",
				"token": "00000000-0000-0000-0000-000000000004",
				"name": "ci",
				"prefix": "lkc_1234",
				"created_by": "00000000-0000-0000-0000-000000000005",
			},
			"via": "cli",
			"host": null,
		},
		"unknown": false,
		"created_at": "2026-12-29T12:00:00Z",
		"updated_at": "2026-12-29T12:00:00Z",
	})
}

/// The project, with `picture` when it has one.
fn project(picture: Option<&str>) -> Value {
	let mut project = json!({
		"id": "00000000-0000-0000-0000-000000000002",
		"slug": "notes",
		"name": "Notes",
		"region": "eu-central",
		"role": "admin",
		"created_at": "2026-12-29T12:00:00Z",
	});

	if let Some(picture) = picture {
		project["picture"] = json!(picture);
	}

	project
}

/// A test cloud that answers as `cloud` says, writing down every call.
fn test_cloud(cloud: Cloud, calls: &Calls) -> Server {
	let seen = Arc::clone(calls);
	server(move |path, _, body| {
		let body: Value = serde_json::from_str(body).unwrap_or_default();
		seen.lock().unwrap().push((path.to_owned(), body.clone()));

		match (path, cloud) {
			("/rpc/begin_upload", _) => json_response(json!({ "status": "stored", "archive": {
				"digest": body["digest"],
				"size": 1,
				"verified_at": "2026-12-29T12:00:00Z",
				"expires_at": "2026-12-30T12:00:00Z",
			}})),
			("/rpc/deploy", _) => json_response(queued()),
			("/rpc/project" | "/rpc/suggest_project_picture", Cloud::Failing) => (
				axum::http::StatusCode::INTERNAL_SERVER_ERROR,
				"ServerError|internal",
			)
				.into_response(),
			("/rpc/project", Cloud::HasOne) => json_response(json!({
				"project": project(Some("/_leptoskit/picture/00000000-0000-7000-8000-000000000009")),
				"environments": [],
				"detected": {},
			})),
			("/rpc/project", _) => json_response(json!({
				"project": project(None),
				"environments": [],
				"detected": {},
			})),
			("/rpc/suggest_project_picture", Cloud::Older) => {
				(axum::http::StatusCode::NOT_FOUND, "ServerError|not_found").into_response()
			}
			("/rpc/suggest_project_picture", _) => json_response(json!({
				"used": true,
				"project": project(Some("/_leptoskit/picture/00000000-0000-7000-8000-000000000010")),
			})),
			(other, _) => panic!("unexpected {other}"),
		}
	})
}

/// An app with `files`, by name, beside its `leptoskit.toml` of `toml`.
fn app_with(toml: &str, files: &[(&str, &[u8])]) -> tempfile::TempDir {
	let project = tempfile::tempdir().unwrap();
	std::fs::write(
		project.path().join("leptoskit.toml"),
		format!("[app]\nname = \"notes\"\n{toml}"),
	)
	.unwrap();
	std::fs::create_dir(project.path().join("src")).unwrap();
	std::fs::write(project.path().join("src/main.rs"), "fn main() {}\n").unwrap();

	for (name, bytes) in files {
		let path = project.path().join(name);
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, bytes).unwrap();
	}

	project
}

const ICON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"><rect width="64" height="32" fill="#2a6"/></svg>"##;

/// `lk cloud --json deploy --detach` of `app` against `cloud`: its answer,
/// and what the cloud was asked.
fn deployed(app: &tempfile::TempDir, cloud: Cloud) -> (Value, Vec<(String, Value)>) {
	let calls = Calls::default();
	let server = test_cloud(cloud, &calls);
	let directory = private_directory();
	let context = signed_in(&server, &directory, Some(app.path().join("leptoskit.toml")));
	let answer = execute(&parsed(&["--json", "deploy", "--detach"]), &context)
		.unwrap_or_else(|error| panic!("{error:#} after {:?}", calls.lock().unwrap().last()));
	let calls = calls.lock().unwrap().clone();
	(answer, calls)
}

/// The paths of `calls`, in order.
fn paths(calls: &[(String, Value)]) -> Vec<&str> {
	calls.iter().map(|(path, _)| path.as_str()).collect()
}

#[test]
fn a_project_without_a_logo_is_offered_the_apps_icon_once_the_deployment_is_accepted() {
	let app = app_with("", &[("assets/icon.svg", ICON)]);
	let (answer, calls) = deployed(&app, Cloud::Keeps);
	assert_eq!(
		paths(&calls),
		[
			"/rpc/begin_upload",
			"/rpc/deploy",
			"/rpc/project",
			"/rpc/suggest_project_picture"
		]
	);
	let offered = &calls[3].1;
	assert_eq!(offered["organization"], "team");
	assert_eq!(offered["project"], "notes");
	let png = BASE64.decode(offered["png"].as_str().unwrap()).unwrap();
	assert_eq!(leptoskit_cloud::pictures::check(&png), Ok(256));
	// Wider than tall: drawn whole, with clear space above.
	let image = image::load_from_memory(&png).unwrap().to_rgba8();
	assert_eq!(image.get_pixel(128, 10)[3], 0);
	assert_eq!(image.get_pixel(128, 128)[3], 255);

	// What `--json` prints is the deployment, as it is without a logo.
	assert_eq!(answer, deployed(&app_with("", &[]), Cloud::HasOne).0);
	assert_eq!(answer["number"], 4);
}

#[test]
fn what_the_person_is_told_is_one_line() {
	let app = app_with("", &[("assets/icon.svg", ICON)]);
	let calls = Calls::default();
	let server = test_cloud(Cloud::Keeps, &calls);
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let config = LeptoskitConfig::load_from(app.path()).unwrap();
	assert_eq!(
		crate::cloud::logo::offer(
			&context.client,
			app.path(),
			app.path(),
			&config,
			"team",
			"notes"
		),
		["Used assets/icon.svg as the project's logo. Change it in the project's settings."]
	);

	// A configured icon that can't be used says why, and nothing else is
	// said when nothing is used.
	let broken = app_with(
		"icon = \"brand/icon.png\"\n",
		&[("brand/icon.png", b"oops")],
	);
	let config = LeptoskitConfig::load_from(broken.path()).unwrap();
	assert_eq!(
		crate::cloud::logo::offer(
			&context.client,
			broken.path(),
			broken.path(),
			&config,
			"team",
			"notes"
		),
		["The app's icon brand/icon.png can't be the project's logo: it isn't a PNG or an SVG."]
	);
	let bare = app_with("", &[]);
	let config = LeptoskitConfig::load_from(bare.path()).unwrap();
	assert!(
		crate::cloud::logo::offer(
			&context.client,
			bare.path(),
			bare.path(),
			&config,
			"team",
			"notes"
		)
		.is_empty()
	);

	// Nor when the cloud says no.
	let older = test_cloud(Cloud::Older, &calls);
	let older_directory = private_directory();
	let older_context = signed_in(&older, &older_directory, None);
	let config = LeptoskitConfig::load_from(app.path()).unwrap();
	assert!(
		crate::cloud::logo::offer(
			&older_context.client,
			app.path(),
			app.path(),
			&config,
			"team",
			"notes"
		)
		.is_empty()
	);
}

#[test]
fn a_project_with_a_logo_is_left_alone() {
	let app = app_with("", &[("assets/icon.svg", ICON)]);
	let (answer, calls) = deployed(&app, Cloud::HasOne);
	assert_eq!(
		paths(&calls),
		["/rpc/begin_upload", "/rpc/deploy", "/rpc/project"]
	);
	assert_eq!(answer["number"], 4);
}

#[test]
fn no_icon_a_broken_one_an_older_cloud_or_a_failing_one_changes_nothing_about_the_deploy() {
	let icon = app_with("", &[("assets/icon.svg", ICON)]);
	let broken = app_with(
		"icon = \"assets/icon.png\"\n",
		&[("assets/icon.png", b"\x89PNG\r\n\x1a\nnot really")],
	);
	let bare = app_with("", &[]);
	let (shipped, _) = deployed(&bare, Cloud::HasOne);

	for (app, cloud, offered) in [
		(&bare, Cloud::Keeps, false),
		(&broken, Cloud::Keeps, false),
		(&icon, Cloud::Older, true),
		(&icon, Cloud::Failing, false),
	] {
		let (answer, calls) = deployed(app, cloud);
		assert_eq!(answer, shipped);
		assert_eq!(
			paths(&calls).contains(&"/rpc/suggest_project_picture"),
			offered,
			"{:?}",
			paths(&calls)
		);
	}
}

#[test]
fn a_deploy_that_isnt_accepted_offers_nothing() {
	let app = app_with("", &[("assets/icon.svg", ICON)]);
	let calls = Calls::default();
	let seen = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		seen.lock().unwrap().push((path.to_owned(), Value::Null));
		let body: Value = serde_json::from_str(body).unwrap_or_default();

		match path {
			"/rpc/begin_upload" => json_response(json!({ "status": "stored", "archive": {
				"digest": body["digest"],
				"size": 1,
				"verified_at": "2026-12-29T12:00:00Z",
				"expires_at": "2026-12-30T12:00:00Z",
			}})),
			_ => (
				axum::http::StatusCode::FORBIDDEN,
				"ServerError|insufficient_role",
			)
				.into_response(),
		}
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, Some(app.path().join("leptoskit.toml")));
	execute(&parsed(&["--json", "deploy", "--detach"]), &context).unwrap_err();
	assert_eq!(
		paths(&calls.lock().unwrap()),
		["/rpc/begin_upload", "/rpc/deploy"]
	);
}
