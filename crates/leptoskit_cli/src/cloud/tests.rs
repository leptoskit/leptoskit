use std::fmt::Write as _;
use std::future::IntoFuture as _;
use std::sync::Arc;
use std::sync::Mutex;

use axum::response::IntoResponse as _;
use axum::response::Response;
use leptoskit_cloud::archive;

use super::credentials::Session;
use super::credentials::Store;
use super::*;

mod logo;
mod previews;

/// Match the private credential directory the real client creates.
fn private_directory() -> tempfile::TempDir {
	let directory = tempfile::tempdir().unwrap();
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
	}
	directory
}

/// What the test cloud answers a request with, from its method, path and
/// query, `Authorization` header, and body.
type Answer = dyn Fn(&axum::http::Method, &axum::http::Uri, &str, &str) -> Response + Send + Sync;

struct Server {
	url: String,
	stop: Option<tokio::sync::oneshot::Sender<()>>,
	thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Server {
	fn drop(&mut self) {
		if let Some(stop) = self.stop.take() {
			let _ = stop.send(());
		}

		if let Some(thread) = self.thread.take() {
			thread.join().unwrap();
		}
	}
}

fn server(answer: impl Fn(&str, &str, &str) -> Response + Send + Sync + 'static) -> Server {
	cloud(move |_, uri, authorization, body| answer(uri.path(), authorization, body))
}

/// A test cloud that sees each request whole.
fn cloud(
	answer: impl Fn(&axum::http::Method, &axum::http::Uri, &str, &str) -> Response
	+ Send
	+ Sync
	+ 'static,
) -> Server {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
	listener.set_nonblocking(true).unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	let discovery =
		json!({ "cli_client_id": "cli", "scope": "openid cloud offline_access", "rpc": "/rpc" });
	let (stop, stopped) = tokio::sync::oneshot::channel();
	let oauth = json!({"device_authorization_endpoint": format!("{url}/identity/device"), "token_endpoint": format!("{url}/identity/token"), "revocation_endpoint": format!("{url}/identity/revoke")});
	let answer: Arc<Answer> = Arc::new(answer);
	let thread = std::thread::spawn(move || {
		tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
			let router = axum::Router::new().fallback(move |method: axum::http::Method, uri: axum::http::Uri, headers: axum::http::HeaderMap, body: axum::body::Bytes| {
				let answer = Arc::clone(&answer);
				let discovery = discovery.clone();
				let oauth = oauth.clone();
				async move {
					if uri.path() == "/.well-known/leptoskit-cloud" { return axum::Json(discovery).into_response(); }
					if uri.path() == "/.well-known/openid-configuration" { return axum::Json(oauth).into_response(); }
					answer(&method, &uri, headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default(), &String::from_utf8_lossy(&body))
				}
			});
			tokio::select! {
				result = axum::serve(tokio::net::TcpListener::from_std(listener).unwrap(), router).into_future() => { result.unwrap(); },
				_ = stopped => {},
			}
		});
	});
	Server {
		url,
		stop: Some(stop),
		thread: Some(thread),
	}
}

fn json_response(value: Value) -> Response {
	axum::Json(value).into_response()
}

fn session(expires_at: u64) -> Session {
	Session {
		client_id: "cli".into(),
		access: Secret::new("known-access".into()),
		refresh: Secret::new("known-refresh".into()),
		expires_at,
	}
}

#[test]
fn cloud_origin_validation() {
	for allowed in [
		"https://cloud.example",
		"http://localhost:1234",
		"http://127.1.2.3:1234",
		"http://[::1]:1234",
	] {
		assert!(transport::origin(allowed).is_ok(), "{allowed}");
	}
	for refused in [
		"http://cloud.example",
		"https://user:secret@cloud.example",
		"https://cloud.example/path",
		"https://cloud.example?q=1",
		"https://cloud.example/#fragment",
	] {
		assert!(transport::origin(refused).is_err());
	}
}

#[test]
fn cloud_url_defaults_to_the_hosted_cloud_without_values() {
	assert_eq!(resolve_url(None, None, None).unwrap(), DEFAULT_URL);
	assert_eq!(DEFAULT_URL, leptoskit_config::cloud::DEFAULT_CLOUD_URL);
}

#[test]
fn cloud_url_precedes_flag_then_environment_then_config_and_normalizes() {
	assert_eq!(
		resolve_url(
			Some("https://flag.example/"),
			Some("https://env.example"),
			Some("https://config.example")
		)
		.unwrap(),
		"https://flag.example"
	);
	assert_eq!(
		resolve_url(
			None,
			Some("https://env.example/"),
			Some("https://config.example")
		)
		.unwrap(),
		"https://env.example"
	);
	assert_eq!(
		resolve_url(None, None, Some("https://config.example/")).unwrap(),
		"https://config.example"
	);
	assert_eq!(resolve_url(None, None, None).unwrap(), DEFAULT_URL);
}

#[test]
fn cloud_url_rejects_invalid_overrides_before_use() {
	for invalid in [
		"http://cloud.example",
		"https://cloud.example/path",
		"https://cloud.example?q=1",
		"https://cloud.example/#fragment",
		"https://user:secret@cloud.example",
	] {
		assert!(
			resolve_url(Some(invalid), None, Some("https://valid.example")).is_err(),
			"{invalid}"
		);
		assert!(
			resolve_url(None, Some(invalid), Some("https://valid.example")).is_err(),
			"{invalid}"
		);
		assert!(resolve_url(None, None, Some(invalid)).is_err(), "{invalid}");
	}
	assert_eq!(
		resolve_url(None, None, Some("https://valid.example/")).unwrap(),
		"https://valid.example"
	);
}

#[test]
fn cloud_credentials_are_scoped_per_origin() {
	let directory = private_directory();
	let hosted = Store::new(directory.path(), DEFAULT_URL);
	let self_hosted = Store::new(directory.path(), "https://cloud.example");
	hosted.save(&session(0)).unwrap();
	assert!(hosted.load().unwrap().is_some());
	assert!(self_hosted.load().unwrap().is_none());
	self_hosted.save(&session(1)).unwrap();
	assert_eq!(hosted.load().unwrap().unwrap().expires_at, 0);

	assert_eq!(self_hosted.load().unwrap().unwrap().expires_at, 1);
}

#[test]
fn cloud_refresh_is_serialized_and_rotation_is_stored() {
	let refreshes = Arc::new(Mutex::new(0));
	let recorded = Arc::clone(&refreshes);
	let server = server(move |path, authorization, body| match path {
		"/identity/token" => {
			assert!(body.contains("refresh_token=known-refresh"));
			*recorded.lock().unwrap() += 1;
			json_response(
				json!({ "access_token": "new-access", "refresh_token": "rotated-refresh", "expires_in": 3600 }),
			)
		}
		"/rpc/organizations" => {
			assert_eq!(authorization, "Bearer new-access");
			json_response(json!([]))
		}
		_ => axum::http::StatusCode::NOT_FOUND.into_response(),
	});

	let directory = private_directory();
	let store = Store::new(directory.path(), &server.url);
	// TempDir starts private, matching the real cloud directory.
	store.save(&session(0)).unwrap();
	std::thread::scope(|scope| {
		for _ in 0..2 {
			let url = &server.url;
			let directory = directory.path();
			scope.spawn(move || {
				Client::new(url, directory, None)
					.unwrap()
					.organizations(account::Organizations {})
					.unwrap();
			});
		}
	});
	assert_eq!(*refreshes.lock().unwrap(), 1);

	let stored = store.load().unwrap().unwrap();
	assert_eq!(stored.refresh.expose(), "rotated-refresh");

	for secret in ["new-access", "rotated-refresh"] {
		assert!(!format!("{stored:?}").contains(secret));
	}
}

#[test]
fn cloud_refreshes_once_after_unauthorized_and_ci_token_never_touches_storage() {
	let calls = Arc::new(Mutex::new(Vec::new()));
	let seen = Arc::clone(&calls);
	let server = server(move |path, authorization, _| {
		seen.lock()
			.unwrap()
			.push((path.to_owned(), authorization.to_owned()));
		match path {
			"/identity/token" => json_response(
				json!({"access_token": "new-access", "refresh_token": "rotated-refresh", "expires_in": 3600}),
			),
			"/rpc/organizations" if authorization == "Bearer known-access" => (
				axum::http::StatusCode::UNAUTHORIZED,
				"ServerError|sign_in_required: denied",
			)
				.into_response(),
			"/rpc/organizations" => json_response(json!([])),
			_ => axum::http::StatusCode::NOT_FOUND.into_response(),
		}
	});
	let directory = private_directory();
	let store = Store::new(directory.path(), &server.url);
	store.save(&session(u64::MAX)).unwrap();
	Client::new(&server.url, directory.path(), None)
		.unwrap()
		.organizations(account::Organizations {})
		.unwrap();
	assert_eq!(
		calls
			.lock()
			.unwrap()
			.iter()
			.filter(|(path, _)| path == "/identity/token")
			.count(),
		1
	);

	let before = std::fs::read_dir(directory.path())
		.unwrap()
		.map(|entry| entry.unwrap().path())
		.collect::<Vec<_>>();
	Client::new(
		&server.url,
		directory.path(),
		Some(Secret::new("ci-token".into())),
	)
	.unwrap()
	.organizations(account::Organizations {})
	.unwrap();
	assert_eq!(store.load().unwrap().unwrap().access.expose(), "new-access");
	assert_eq!(
		before.len(),
		std::fs::read_dir(directory.path()).unwrap().count()
	);
}

#[test]
fn cloud_logout_removes_credentials_online_and_offline() {
	let server = server(|path, _, body| {
		assert_eq!(path, "/identity/revoke");
		assert!(body.contains("token=known-refresh"));
		axum::http::StatusCode::OK.into_response()
	});
	let directory = private_directory();
	let store = Store::new(directory.path(), &server.url);
	store.save(&session(0)).unwrap();
	let client = Client::new(&server.url, directory.path(), None).unwrap();
	assert!(client.logout().unwrap());
	assert!(store.load().unwrap().is_none());
	store.save(&session(0)).unwrap();

	drop(server);
	assert!(!client.logout().unwrap());
	assert!(store.load().unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn cloud_credentials_are_private_and_refuse_broad_permissions() {
	use std::os::unix::fs::PermissionsExt as _;
	let directory = private_directory();
	let root = directory.path().join("cloud");
	let store = Store::new(&root, DEFAULT_URL);
	store.save(&session(0)).unwrap();
	let file = std::fs::read_dir(&root)
		.unwrap()
		.next()
		.unwrap()
		.unwrap()
		.path();
	assert_eq!(
		std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
		0o700
	);
	assert_eq!(
		std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
		0o600
	);
	std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();

	let error = format!("{:#}", store.load().unwrap_err());
	assert!(error.contains("chmod 600"));
	assert!(!error.contains("known-access"));
	assert!(!error.contains("known-refresh"));
}

#[test]
fn cloud_link_preserves_unrelated_comments_and_refuses_overwrite() {
	let directory = private_directory();
	let file = directory.path().join("leptoskit.toml");
	std::fs::write(
		&file,
		"# project comment\n[app]\nname = \"Notes\" # app comment\n\n[cloud]\nregion = \
		 \"eu-central\" # region comment\n",
	)
	.unwrap();
	write_link(&file, "team", "notes", DEFAULT_URL, false, false).unwrap();
	let text = std::fs::read_to_string(&file).unwrap();
	assert!(text.contains("# project comment"));
	assert!(text.contains("# app comment"));
	assert!(text.contains("# region comment"));

	let parsed: toml::Value = toml::from_str(&text).unwrap();
	let config: leptoskit_config::cloud::CloudConfig = parsed["cloud"].clone().try_into().unwrap();
	leptoskit_config::LeptoskitConfig::load_from(directory.path()).unwrap();
	assert_eq!(config.project.unwrap().as_str(), "notes");
	assert!(write_link(&file, "team", "other", DEFAULT_URL, false, false).is_err());
}

#[test]
fn cloud_help_tree_is_pinned() {
	use clap::CommandFactory as _;
	fn visit(mut command: clap::Command, path: &str) {
		let help = command.render_long_help().to_string();
		insta::assert_snapshot!(path.replace(' ', "_"), help);

		for child in command.get_subcommands() {
			visit(child.clone(), &format!("{path} {}", child.get_name()));
		}
	}
	let command = crate::cli::Cli::command();
	visit(command.find_subcommand("cloud").unwrap().clone(), "cloud");
}

#[test]
fn cloud_human_output_is_pinned() {
	insta::assert_snapshot!(human(
		&json!({ "account": "account-id", "email": "person@example.com", "via": "cli", "organizations": [{ "name": "Notes", "slug": "notes", "role": "owner" }] })
	));
}

#[test]
fn cloud_device_login_pending_slow_down_approved_denied_and_expired() {
	for outcome in ["approved", "access_denied", "expired_token"] {
		let calls = Arc::new(Mutex::new(0));
		let seen = Arc::clone(&calls);
		let origin = Arc::new(Mutex::new(String::new()));
		let host = Arc::clone(&origin);
		let server = server(move |path, _, body| {
			if path == "/identity/device" {
				assert!(body.contains("client_id=cli"));
				return json_response(
					json!({ "device_code": "known-device", "user_code": "ABCD-EFGH", "verification_uri": format!("{}/device", host.lock().unwrap()), "interval": 1, "expires_in": 60 }),
				);
			}

			assert_eq!(path, "/identity/token");
			assert!(body.contains("device_code=known-device"));
			let mut count = seen.lock().unwrap();
			*count += 1;
			if outcome != "approved" {
				return (
					axum::http::StatusCode::BAD_REQUEST,
					axum::Json(json!({ "error": outcome })),
				)
					.into_response();
			}
			match *count {
				1 => (
					axum::http::StatusCode::BAD_REQUEST,
					axum::Json(json!({ "error": "authorization_pending" })),
				)
					.into_response(),
				2 => (
					axum::http::StatusCode::BAD_REQUEST,
					axum::Json(json!({ "error": "slow_down" })),
				)
					.into_response(),
				_ => json_response(
					json!({ "access_token": "known-access", "refresh_token": "known-refresh", "expires_in": 3600 }),
				),
			}
		});
		*origin.lock().unwrap() = server.url.clone();
		let directory = private_directory();
		let client = Client::new(&server.url, directory.path(), None).unwrap();

		let mut printed = String::new();
		let result = client.login(false, |verification| {
			printed = format!("{verification:?}");
			Ok(())
		});

		if outcome == "approved" {
			result.unwrap();
		} else {
			write!(printed, "{:?}", result.unwrap_err()).unwrap();
		}

		for secret in ["known-device", "known-access", "known-refresh"] {
			assert!(!printed.contains(secret));
		}
	}
}

#[test]
fn a_fresh_login_asks_the_browser_for_a_recent_sign_in() {
	for fresh in [false, true] {
		let origin = Arc::new(Mutex::new(String::new()));
		let host = Arc::clone(&origin);
		let asked = Arc::new(Mutex::new(String::new()));
		let seen = Arc::clone(&asked);
		let server = server(move |path, _, body| {
			if path == "/identity/device" {
				body.clone_into(&mut seen.lock().unwrap());
				return json_response(
					json!({ "device_code": "known-device", "user_code": "ABCD-EFGH", "verification_uri": format!("{}/device", host.lock().unwrap()), "interval": 1, "expires_in": 60 }),
				);
			}

			json_response(
				json!({ "access_token": "known-access", "refresh_token": "known-refresh", "expires_in": 3600 }),
			)
		});
		*origin.lock().unwrap() = server.url.clone();
		let directory = private_directory();
		let client = Client::new(&server.url, directory.path(), None).unwrap();

		client.login(fresh, |_| Ok(())).unwrap();
		assert_eq!(asked.lock().unwrap().contains("max_age=0"), fresh);
	}
}

#[expect(
	clippy::too_many_lines,
	reason = "table of cloud CLI command test cases"
)]
fn command_cases() -> Vec<(Vec<&'static str>, &'static str, Value, Value)> {
	let id = "00000000-0000-0000-0000-000000000001";
	let time = "2026-11-18T00:00:00Z";
	let organization = json!({"id": id, "slug": "team", "name": "Team", "plan": "hobby", "personal": false, "role": "owner"});
	let project = json!({"id": id, "slug": "notes", "name": "Notes", "region": "eu-central", "role": "admin", "created_at": time});
	let transferred = json!({"id": id, "slug": "notebook", "name": "Notes", "region": "eu-central", "role": "admin", "created_at": time});
	let scale =
		json!({"app": {"size": "xs", "min": 0, "max": 1, "sleep": "when-idle"}, "services": {}});
	let environment = json!({"id": id, "name": "staging", "kind": "staging", "scale": scale, "revision": 7, "scale_differs": false, "created_at": time, "updated_at": time});
	let token = json!({"id": id, "name": "ci", "prefix": "lkc_0123456789ab", "scopes": ["read"], "project": null, "expires_at": time, "last_used_at": null, "created_by": id, "created_at": time});

	let invitation = json!({"id": id, "email": "invite@example.com", "role": "viewer", "invited_by": id, "expires_at": time, "created_at": time});
	let mut with_projects = invitation.clone();
	with_projects["role"] = json!("contributor");
	with_projects["projects"] =
		json!([{"project": "notes", "role": "developer"}, {"project": "docs", "role": "viewer"}]);
	vec![
		(
			vec!["whoami"],
			"whoami",
			json!({}),
			json!({"account": id, "email": "person@example.com", "via": "cli", "operator": false, "organizations": [organization.clone()], "token": null}),
		),
		(
			vec![
				"invite",
				"redeem",
				"lki_01234567_0123456789abcdef0123456789abcdef",
			],
			"redeem_cloud_invite",
			json!({"code": "lki_01234567_0123456789abcdef0123456789abcdef"}),
			organization.clone(),
		),
		(
			vec!["org", "list"],
			"organizations",
			json!({}),
			json!([organization.clone()]),
		),
		(
			vec!["org", "rename", "team", "--slug", "crew"],
			"rename_organization",
			json!({"organization": "team", "slug": "crew", "name": null}),
			organization.clone(),
		),
		(
			vec!["org", "rename", "team", "--name", "Crew"],
			"rename_organization",
			json!({"organization": "team", "slug": null, "name": "Crew"}),
			organization.clone(),
		),
		(
			vec!["org", "create", "Team"],
			"create_organization",
			json!({"slug": "team", "name": "Team"}),
			organization,
		),
		(
			vec!["org", "members", "team"],
			"members",
			json!({"organization": "team"}),
			json!([{"account": id, "email": "person@example.com", "role": "owner", "joined_at": time}]),
		),
		(
			vec![
				"org",
				"invite",
				"team",
				"invite@example.com",
				"--role",
				"viewer",
			],
			"invite_member",
			json!({"organization": "team", "email": "invite@example.com", "role": "viewer", "projects": []}),
			invitation.clone(),
		),
		(
			vec!["org", "invitations", "team"],
			"invitations",
			json!({"organization": "team"}),
			json!([with_projects]),
		),
		(
			vec!["org", "access", "team"],
			"organization_access",
			json!({"organization": "team"}),
			json!([{"account": id, "email": "cy@example.com", "project": "notes", "role": "developer", "given_at": time}]),
		),
		(
			vec!["org", "revoke-invitation", "team", id, "--confirm", id],
			"revoke_invitation",
			json!({"organization": "team", "invitation": id}),
			Value::Null,
		),
		(
			vec!["org", "set-role", "team", id, "--role", "viewer"],
			"set_member_role",
			json!({"organization": "team", "account": id, "role": "viewer"}),
			Value::Null,
		),
		(
			vec!["org", "remove-member", "team", id, "--confirm", id],
			"remove_member",
			json!({"organization": "team", "account": id}),
			Value::Null,
		),
		(
			vec!["project", "list"],
			"projects",
			json!({"organization": "team"}),
			json!([project.clone()]),
		),
		(
			vec!["project", "create", "Notes", "--region", "eu-central"],
			"create_project",
			json!({"organization": "team", "slug": "notes", "name": "Notes", "region": "eu-central", "detected": {"targets": [], "variables": []}}),
			json!({"project": project.clone(), "environment": environment.clone(), "detected": {"targets": [], "variables": []}}),
		),
		(
			vec!["project", "show"],
			"project",
			json!({"organization": "team", "project": "notes"}),
			json!({
				"project": project, "environments": [environment.clone()],
				"detected": {"targets": [], "variables": []},
				"collection": {
					"analytics": false, "crashes": false, "pending": true,
					"retention_days": 90, "revision": 0
				}
			}),
		),
		(
			vec!["project", "access"],
			"project_access",
			json!({"organization": "team", "project": "notes"}),
			json!({
				"people": [
					{"account": id, "email": "person@example.com", "organization_role": "owner", "given": null, "role": "admin"},
					{"account": id, "email": "cy@example.com", "organization_role": "contributor", "given": "developer", "role": "developer"},
					{"account": id, "email": null, "organization_role": "viewer", "given": null, "role": "viewer"},
				],
				"invited": [
					{"invitation": id, "email": "dee@example.com", "organization_role": "contributor", "role": "viewer", "expires_at": time},
				],
			}),
		),
		(
			vec!["project", "grant", "cy@example.com", "--role", "developer"],
			"set_project_access",
			json!({"organization": "team", "project": "notes", "person": "cy@example.com", "role": "developer"}),
			json!({"account": id, "email": "cy@example.com", "organization_role": "contributor", "given": "developer", "role": "developer"}),
		),
		(
			vec!["project", "revoke", "cy@example.com"],
			"remove_project_access",
			json!({"organization": "team", "project": "notes", "person": "cy@example.com"}),
			Value::Null,
		),
		(
			vec![
				"project",
				"transfer",
				"notes",
				"--to",
				"acme",
				"--slug",
				"notebook",
				"--confirm",
				"notes",
			],
			"transfer_project",
			json!({"organization": "team", "project": "notes", "to": "acme", "slug": "notebook", "confirm": "notes"}),
			json!({"organization": "acme", "project": transferred, "revoked_tokens": 2, "removed_roles": 1, "linked": false}),
		),
		(
			vec!["project", "delete", "notes", "--confirm", "notes"],
			"delete_project",
			json!({"organization": "team", "project": "notes", "confirm": "notes"}),
			Value::Null,
		),
		(
			vec!["env", "list"],
			"environments",
			json!({"organization": "team", "project": "notes"}),
			json!([environment.clone()]),
		),
		(
			vec!["env", "create", "staging"],
			"create_environment",
			json!({"organization": "team", "project": "notes", "name": "staging", "kind": "staging"}),
			environment.clone(),
		),
		(
			vec!["env", "update", "staging", "--max", "2"],
			"update_environment",
			json!({"organization": "team", "project": "notes", "environment": "staging", "revision": 7, "scale": {"app": {"size": "xs", "min": 0, "max": 2, "sleep": "when-idle"}, "services": {}}}),
			environment.clone(),
		),
		(
			vec!["env", "wake"],
			"wake_environment",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!({"queued": true, "environment": "production"}),
		),
		(
			vec!["env", "delete", "staging", "--confirm", "staging"],
			"delete_environment",
			json!({"organization": "team", "project": "notes", "environment": "staging", "confirm": "staging"}),
			Value::Null,
		),
		(
			vec!["token", "list"],
			"tokens",
			json!({"organization": "team"}),
			json!([token.clone()]),
		),
		(
			vec![
				"token",
				"create",
				"ci",
				"--scope",
				"read",
				"--expires",
				"30",
			],
			"create_token",
			json!({"organization": "team", "name": "ci", "scopes": ["read"], "project": "notes", "expires_in_days": 30}),
			json!({"token": token, "value": "shown-once-api-token"}),
		),
		(
			vec!["token", "revoke", id, "--confirm", id],
			"revoke_token",
			json!({"organization": "team", "token": id}),
			Value::Null,
		),
	]
}

/// CLI 2 and 3: an environment's configuration, history, publishes and
/// usage.
fn environment_cases() -> Vec<(Vec<&'static str>, &'static str, Value, Value)> {
	let id = "00000000-0000-0000-0000-000000000001";
	let time = "2026-11-18T00:00:00Z";
	let variable =
		json!({"name": "API_URL", "value": "https://api.example.com", "updated_at": time});
	let domain = json!({"hostname": "app.example.com", "status": "pending", "records": [{"kind": "TXT", "name": "_leptoskit-challenge.app.example.com", "value": "leptoskit-verify=abc"}], "verified_at": null, "created_at": time});
	let deployment = json!({"id": id, "project": "notes", "environment": "production", "number": 3, "state": {"state": "queued"}, "source": {"kind": "rollback", "deployment": id}, "rollback_of": 1, "signer": {"by": {"kind": "person", "account": id, "email": "person@example.com"}, "via": "cli", "host": null}, "unknown": false, "created_at": time, "updated_at": time});
	let backup = json!({"id": id, "kind": "manual", "state": "pending", "bytes": null, "failure": null, "created_at": time, "completed_at": null, "expires_at": time});
	let publication = publication_fixture("queued", &Value::Null);

	vec![
		(
			vec!["var", "list", "-e", "staging"],
			"variables",
			json!({"organization": "team", "project": "notes", "environment": "staging"}),
			json!([variable.clone()]),
		),
		(
			vec!["var", "set", "API_URL", "https://api.example.com"],
			"set_variable",
			json!({"organization": "team", "project": "notes", "environment": "production", "name": "API_URL", "value": "https://api.example.com"}),
			variable,
		),
		(
			vec!["var", "unset", "API_URL"],
			"unset_variable",
			json!({"organization": "team", "project": "notes", "environment": "production", "name": "API_URL"}),
			Value::Null,
		),
		(
			vec!["secret", "list"],
			"secrets",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!([{"name": "STRIPE_KEY", "version": 2, "updated_at": time}]),
		),
		(
			vec!["secret", "unset", "STRIPE_KEY"],
			"unset_secret",
			json!({"organization": "team", "project": "notes", "environment": "production", "name": "STRIPE_KEY"}),
			Value::Null,
		),
		(
			vec!["domain", "list"],
			"domains",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!([domain.clone()]),
		),
		(
			vec!["domain", "add", "app.example.com"],
			"attach_domain",
			json!({"organization": "team", "project": "notes", "environment": "production", "hostname": "app.example.com"}),
			domain.clone(),
		),
		(
			vec!["domain", "verify", "app.example.com"],
			"verify_domain",
			json!({"organization": "team", "project": "notes", "environment": "production", "hostname": "app.example.com"}),
			domain,
		),
		(
			vec![
				"domain",
				"remove",
				"app.example.com",
				"--confirm",
				"app.example.com",
			],
			"detach_domain",
			json!({"organization": "team", "project": "notes", "environment": "production", "hostname": "app.example.com"}),
			Value::Null,
		),
		(
			vec!["deployments", "--limit", "5"],
			"deployments",
			json!({"organization": "team", "project": "notes", "environment": "production", "before": null, "limit": 5}),
			json!([deployment.clone()]),
		),
		(
			vec!["rollback", "1"],
			"rollback",
			json!({"organization": "team", "project": "notes", "environment": "production", "to": 1}),
			deployment,
		),
		(
			vec!["db", "show"],
			"database",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!({"name": "notes_production", "size": "shared", "backups": "daily", "ready": true, "created_at": time}),
		),
		(
			vec!["db", "backups"],
			"database_backups",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!({"backups": [backup.clone()], "restore": null}),
		),
		(
			vec!["db", "backup"],
			"create_backup",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			backup,
		),
		(
			vec!["db", "restore", id, "--confirm", "notes/production"],
			"restore_backup",
			json!({"organization": "team", "project": "notes", "environment": "production", "backup": id, "confirm": "notes/production"}),
			json!({"backup": id, "state": "pending", "failure": null, "requested_at": time, "updated_at": time}),
		),
		(
			vec!["notifications", "test"],
			"test_notification",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!({"devices": [{"platform": "web_push", "accepted": true}]}),
		),
		(
			vec!["notifications", "apple-key"],
			"apple_push_key",
			json!({"organization": "team"}),
			json!({"team_id": "ABCDE12345", "key_id": "KEY1234567", "set_at": time}),
		),
		(
			vec!["notifications", "apple-key", "remove"],
			"remove_apple_push_key",
			json!({"organization": "team"}),
			json!(true),
		),
		(
			vec!["notifications"],
			"notifications",
			json!({"organization": "team", "project": "notes", "environment": "production"}),
			json!({"tenant": id, "database": "ntf_00000000000000000000000000000001", "state": {"state": "serving"}, "reported_at": time, "providers": ["apns"], "problems": [], "managed_web_push": false, "settings": ["LEPTOSKIT_NOTIFICATIONS_APNS_KEY_P8"], "project_pushes_this_month": 12, "pushes_paused": false, "rotating": false, "created_at": time}),
		),
		(
			vec!["publications", "list"],
			"publications",
			json!({"organization": "team", "project": "notes", "environment": "production", "limit": null}),
			json!([publication.clone()]),
		),
		(
			vec!["publications", "show", id],
			"publication",
			json!({"organization": "team", "project": "notes", "environment": "production", "id": id}),
			publication,
		),
		(
			vec!["usage", "--period", "2026-11"],
			"usage",
			json!({"organization": "team", "period": "2026-11"}),
			json!({"period": "2026-11", "plan": "hobby", "quantities": [{"meter": "build_minutes_linux", "quantity": 3}], "cost": {"kind": "unpriced", "reason": "This cloud has no prices."}, "projects": []}),
		),
	]
}

fn publication_fixture(state: &str, outcome: &Value) -> Value {
	json!({
		"id": "00000000-0000-0000-0000-000000000001",
		"environment": "production",
		"stores": ["play"],
		"submit": false,
		"digest": format!("sha256:{}", "a".repeat(64)),
		"credentials": ["LEPTOSKIT_PLAY_SERVICE_ACCOUNT_JSON"],
		"requirements": [],
		"state": state,
		"outcome": outcome,
		"created_at": "2026-11-18T00:00:00Z",
		"updated_at": "2026-11-18T00:00:00Z",
	})
}

#[test]
fn cloud_commands_send_named_arguments_and_render_results() {
	use clap::Parser as _;

	for (args, operation, expected, response) in
		command_cases().into_iter().chain(environment_cases())
	{
		let environment = command_cases()
			.into_iter()
			.find(|(_, name, ..)| *name == "create_environment")
			.unwrap()
			.3;
		let returned = response.clone();
		let seen = Arc::new(Mutex::new(0));
		let count = Arc::clone(&seen);
		let server = server(move |path, authorization, body| {
			assert_eq!(
				authorization,
				if operation == "members" {
					"Bearer known-api"
				} else {
					"Bearer known-access"
				}
			);
			if operation == "update_environment" && path == "/rpc/environments" {
				return json_response(json!([environment]));
			}
			if operation == "update_environment" && path == "/rpc/environment_status" {
				return json_response(json!({
					"environment": "staging",
					"cluster": null,
					"hostname": null,
					"reported_at": null,
					"processes": [],
				}));
			}

			assert_eq!(path, format!("/rpc/{operation}"));
			assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
			*count.lock().unwrap() += 1;
			json_response(returned.clone())
		});

		let directory = private_directory();
		Store::new(directory.path(), &server.url)
			.save(&session(u64::MAX))
			.unwrap();
		let mut arguments = vec!["lk", "cloud", "--org", "team", "--project", "notes"];
		arguments.extend(args);
		let cli = crate::cli::Cli::try_parse_from(arguments).unwrap();
		let crate::cli::Command::Cloud(args) = cli.command else {
			panic!("cloud command")
		};
		let context = Context {
			client: Client::new(
				&server.url,
				directory.path(),
				(operation == "members").then(|| Secret::new("known-api".into())),
			)
			.unwrap(),
			url: server.url.clone(),
			config: leptoskit_config::cloud::CloudConfig::default(),
			file: None,
		};

		let output = execute(&args, &context).unwrap();
		// A scale change also says whether it changed anything and whether
		// the environment has shipped, from its status.
		let response = if operation == "update_environment" {
			let mut response = response;
			response["changed"] = Value::Bool(true);
			response["shipped"] = Value::Bool(false);
			response
		} else {
			response
		};

		assert_eq!(output, response);
		assert_eq!(*seen.lock().unwrap(), 1);
		// What the person reads: each command's own words where it has
		// them (`status`, `deployments`, a scale change), else every field.
		insta::assert_snapshot!(
			format!("cloud_output_{operation}"),
			format_human(&args, &output)
		);

		for secret in ["known-access", "known-refresh", "known-device"] {
			assert!(!format_human(&args, &output).contains(secret));
			assert!(!format!("{output:?}").contains(secret));
		}
	}
}

#[test]
fn cloud_error_codes_are_actionable_and_never_echo_credentials() {
	let codes = [
		"sign_in_required",
		"person_required",
		"organization_not_found",
		"project_not_found",
		"environment_not_found",
		"insufficient_role",
		"insufficient_scope",
		"stale_revision",
		"confirmation_mismatch",
		"production",
		"slug_taken",
		"same_organization",
		"name_taken",
		"already_member",
		"last_owner",
		"token_too_strong",
		"project_token",
		"invalid_email",
		"invalid_name",
		"invalid_slug",
		"invalid_detected",
		"invalid_environment",
		"invalid_region",
		"invalid_scale",
		"invalid_lifetime",
		"invalid_scopes",
		"invite_required",
		"invite_invalid",
		"invitation_invalid",
		"invitation_not_found",
		"member_not_found",
		"token_not_found",
		"wrong_email",
		"too_many_invitations",
		"too_many_projects",
		"too_many_environments",
		"token_name_taken",
		"unknown_code",
	];
	let secret = Secret::new("known-access".into());
	let output = codes
		.iter()
		.map(|code| {
			let reply = transport::Reply {
				status: 403,
				body: format!("ServerError|{code}: existing token ci; known-access"),
			};
			let error = reply.result::<Value>(&[&secret]).unwrap_err();
			let rejected = error.downcast_ref::<transport::Rejected>().unwrap();
			assert_eq!(rejected.status, 403);
			assert_eq!(rejected.code, *code);
			assert!(!format!("{error:?}").contains(secret.expose()));
			format!("{code}: {error}")
		})
		.collect::<Vec<_>>()
		.join("\n");
	insta::assert_snapshot!(output);
}

#[test]
fn cloud_person_only_commands_and_destructive_confirmations_fail_before_rpc() {
	use clap::Parser as _;
	let directory = private_directory();
	for command in [
		vec!["token", "list"],
		vec![
			"invite",
			"redeem",
			"lki_01234567_0123456789abcdef0123456789abcdef",
		],
		vec!["org", "create", "Team"],
		vec!["org", "invitations", "team"],
	] {
		let mut args = vec!["lk", "cloud"];
		args.extend(command);
		let cli = crate::cli::Cli::try_parse_from(args).unwrap();
		let crate::cli::Command::Cloud(args) = cli.command else {
			panic!("cloud")
		};
		let context = Context {
			client: Client::new(
				"http://127.0.0.1:1",
				directory.path(),
				Some(Secret::new("known-api".into())),
			)
			.unwrap(),
			url: "http://127.0.0.1:1".into(),
			config: leptoskit_config::cloud::CloudConfig::default(),
			file: None,
		};
		let error = execute(&args, &context).unwrap_err().to_string();
		assert!(error.contains("lk cloud login"));
		assert!(!error.contains("known-api"));
	}
	for args in [
		vec!["lk", "cloud", "project", "delete", "notes"],
		vec!["lk", "cloud", "env", "delete", "staging"],
		vec![
			"lk",
			"cloud",
			"token",
			"revoke",
			"00000000-0000-0000-0000-000000000001",
		],
	] {
		assert!(crate::cli::Cli::try_parse_from(args).is_err());
	}
}

fn parsed(arguments: &[&str]) -> CloudArgs {
	use clap::Parser as _;
	let mut all = vec!["lk", "cloud", "--org", "team", "--project", "notes"];
	all.extend_from_slice(arguments);
	let cli = crate::cli::Cli::try_parse_from(all).unwrap();
	let crate::cli::Command::Cloud(args) = cli.command else {
		panic!("cloud command")
	};
	args
}

fn signed_in(server: &Server, directory: &tempfile::TempDir, file: Option<PathBuf>) -> Context {
	Store::new(directory.path(), &server.url)
		.save(&session(u64::MAX))
		.unwrap();
	Context {
		client: Client::new(&server.url, directory.path(), None).unwrap(),
		url: server.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file,
	}
}

#[test]
fn cloud_secret_values_come_from_a_pipe_or_a_variable_and_are_never_echoed() {
	let calls = Arc::new(Mutex::new(Vec::new()));
	let seen = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		seen.lock()
			.unwrap()
			.push((path.to_owned(), body.to_owned()));
		(
			axum::http::StatusCode::BAD_REQUEST,
			"ServerError|value_too_long: refused known-secret-value".to_owned(),
		)
			.into_response()
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let args = parsed(&["secret", "set", "STRIPE_KEY"]);
	let CloudCommand::Secret { command } = &args.command else {
		panic!("secret")
	};

	// A terminal: nothing is sent, and the error says how to pipe it in.
	let error = ship::secret(command, &args, &context, &mut || {
		Ok(ship::SecretInput::Terminal)
	})
	.unwrap_err()
	.to_string();
	assert!(error.contains("--from-env"), "{error}");
	assert!(calls.lock().unwrap().is_empty());

	// An empty pipe: nothing is sent either.
	assert!(
		ship::secret(command, &args, &context, &mut || {
			Ok(ship::SecretInput::Text(String::new()))
		})
		.is_err()
	);
	assert!(calls.lock().unwrap().is_empty());

	// A piped value is sent once, as `value`, and the refusal that repeats
	// it is redacted.
	let error = ship::secret(command, &args, &context, &mut || {
		Ok(ship::SecretInput::Text("known-secret-value".into()))
	})
	.unwrap_err();
	let calls = calls.lock().unwrap();
	assert_eq!(calls.len(), 1);
	assert_eq!(calls[0].0, "/rpc/set_secret");
	assert_eq!(
		serde_json::from_str::<Value>(&calls[0].1).unwrap(),
		json!({"organization": "team", "project": "notes", "environment": "production", "name": "STRIPE_KEY", "value": "known-secret-value"})
	);
	assert!(!format!("{error:?}").contains("known-secret-value"));
	assert!(!error.to_string().contains("known-secret-value"));
}

#[test]
fn a_shared_apple_key_comes_from_a_pipe_and_is_never_echoed() {
	let calls = Arc::new(Mutex::new(Vec::new()));
	let seen = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		seen.lock()
			.unwrap()
			.push((path.to_owned(), body.to_owned()));
		(
			axum::http::StatusCode::BAD_REQUEST,
			"ServerError|invalid_key: refused known-secret-value".to_owned(),
		)
			.into_response()
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let args = parsed(&[
		"notifications",
		"apple-key",
		"set",
		"--team-id",
		"ABCDE12345",
		"--key-id",
		"KEY1234567",
	]);
	let CloudCommand::Notifications { command } = &args.command else {
		panic!("notifications")
	};
	let command = command.as_ref();

	let error = ship::notifications(command, &args, &context, &mut || {
		Ok(ship::SecretInput::Terminal)
	})
	.unwrap_err()
	.to_string();
	assert!(error.contains("--from-env"), "{error}");
	assert!(calls.lock().unwrap().is_empty());

	let error = ship::notifications(command, &args, &context, &mut || {
		Ok(ship::SecretInput::Text("known-secret-value".into()))
	})
	.unwrap_err();
	let calls = calls.lock().unwrap();
	assert_eq!(calls.len(), 1);
	assert_eq!(calls[0].0, "/rpc/set_apple_push_key");
	assert_eq!(
		serde_json::from_str::<Value>(&calls[0].1).unwrap(),
		json!({
			"organization": "team",
			"team_id": "ABCDE12345",
			"key_id": "KEY1234567",
			"key": "known-secret-value",
		})
	);
	assert!(!format!("{error:?}").contains("known-secret-value"));
	assert!(!error.to_string().contains("known-secret-value"));
}

#[test]
fn a_shared_apple_key_is_described_without_its_project() {
	let key = json!({
		"team_id": "ABCDE12345\u{1b}[2J",
		"key_id": "KEY1234567",
		"set_at": "2026-12-31T00:00:00Z",
	});
	let remove = ship::AppleKeyCommand::Remove;

	let shown = ship::apple_key_text(None, &key);
	assert!(
		shown.starts_with("Key KEY1234567 of Apple team ABCDE12345"),
		"{shown}"
	);
	assert!(shown.ends_with(", set 2026-12-31T00:00:00Z"), "{shown}");
	assert!(!shown.contains('\u{1b}'), "{shown}");
	assert!(ship::apple_key_text(None, &Value::Null).starts_with("No Apple push key."));
	assert!(ship::apple_key_text(Some(&remove), &json!(true)).starts_with("Removed."));
	assert!(ship::apple_key_text(Some(&remove), &json!(false)).starts_with("There was no"));

	let summary = json!({
		"tenant": "00000000-0000-0000-0000-000000000001",
		"state": {"state": "serving"},
		"providers": ["apns", "fcm"],
		"shared_apple_team": "ABCDE12345",
	});
	let text = ship::notifications_text(&summary);
	assert!(
		text.contains("apns (with the organization's Apple push key), fcm"),
		"{text}"
	);
}

#[test]
fn cloud_destructive_environment_commands_need_their_confirmation() {
	let directory = private_directory();
	let server = server(|path, _, _| panic!("no call expected, got {path}"));
	let context = signed_in(&server, &directory, None);
	for arguments in [
		vec![
			"domain",
			"remove",
			"app.example.com",
			"--confirm",
			"other.example.com",
		],
		vec![
			"db",
			"restore",
			"00000000-0000-0000-0000-000000000001",
			"--confirm",
			"notes/staging",
		],
	] {
		assert!(execute(&parsed(&arguments), &context).is_err());
	}
	for arguments in [
		vec!["lk", "cloud", "domain", "remove", "app.example.com"],
		vec![
			"lk",
			"cloud",
			"db",
			"restore",
			"00000000-0000-0000-0000-000000000001",
		],
		vec!["lk", "cloud", "publish"],
		vec!["lk", "cloud", "publish", "macos"],
		vec!["lk", "cloud", "publish", "steam"],
	] {
		use clap::Parser as _;
		assert!(crate::cli::Cli::try_parse_from(arguments).is_err());
	}
}

#[test]
fn cloud_publish_uploads_the_project_once_follows_the_log_and_prints_the_report() {
	let project = tempfile::tempdir().unwrap();
	std::fs::write(
		project.path().join("leptoskit.toml"),
		"[app]\nname = \"notes\"\n",
	)
	.unwrap();
	std::fs::create_dir(project.path().join("src")).unwrap();
	std::fs::write(project.path().join("src/main.rs"), "fn main() {}\n").unwrap();
	let expected = archive::pack(project.path(), &archive::PackOptions::default()).unwrap();

	let calls = Arc::new(Mutex::new(Vec::<String>::new()));
	let seen = Arc::clone(&calls);
	let origin = Arc::new(Mutex::new(String::new()));
	let host = Arc::clone(&origin);
	let digest = expected.digest.as_str().to_owned();
	let polls = Arc::new(Mutex::new(0));
	let server = server(move |path, authorization, body| {
		seen.lock().unwrap().push(path.to_owned());
		if path == "/upload" {
			// The store gets the bytes, and never the cloud's credential.
			assert_eq!(authorization, "");
			return axum::http::StatusCode::OK.into_response();
		}

		assert_eq!(authorization, "Bearer known-access");
		let body: Value = serde_json::from_str(body).unwrap();
		match path {
			"/rpc/begin_upload" => {
				assert_eq!(body["digest"], digest.as_str());
				json_response(json!({"status": "upload", "ticket": {
					"url": format!("{}/upload", host.lock().unwrap()),
					"method": "PUT",
					"headers": {"x-amz-checksum-sha256": "abc"},
					"expires_at": "2026-11-18T00:00:00Z",
				}}))
			}
			"/rpc/complete_upload" => json_response(
				json!({"digest": digest, "size": 1, "verified_at": "2026-11-18T00:00:00Z", "expires_at": "2026-11-18T00:00:00Z"}),
			),
			"/rpc/publish" => {
				assert_eq!(
					body,
					json!({"organization": "team", "project": "notes", "environment": "production", "archive": digest, "stores": ["play"], "submit": true})
				);
				json_response(publication_fixture("queued", &Value::Null))
			}
			"/rpc/publication" => {
				let mut count = polls.lock().unwrap();
				*count += 1;
				if *count == 1 {
					json_response(publication_fixture("leased", &Value::Null))
				} else {
					json_response(publication_fixture(
						"done",
						&json!({"result": "published", "stores": [{"store": "play", "summary": "uploaded to internal"}], "steps": []}),
					))
				}
			}
			"/rpc/publication_log" => {
				if body["after"].is_null() {
					json_response(
						json!({"lines": [{"n": 0, "at": "2026-11-18T00:00:00Z", "attempt": null, "process": null, "pod": null, "text": "uploading\u{1b}]0;title\u{7}"}], "next": 0, "retention_days": 30}),
					)
				} else {
					json_response(json!({"lines": [], "next": 0, "retention_days": 30}))
				}
			}
			other => panic!("unexpected {other}"),
		}
	});
	*origin.lock().unwrap() = server.url.clone();
	let directory = private_directory();

	let context = signed_in(
		&server,
		&directory,
		Some(project.path().join("leptoskit.toml")),
	);
	let args = parsed(&["--json", "publish", "play", "--submit"]);
	let output = execute(&args, &context).unwrap();
	assert_eq!(output["state"], "done");
	let calls = calls.lock().unwrap();
	assert_eq!(
		calls[..4],
		[
			"/rpc/begin_upload",
			"/upload",
			"/rpc/complete_upload",
			"/rpc/publish"
		]
	);
	assert_eq!(
		calls
			.iter()
			.filter(|call| *call == "/rpc/publication")
			.count(),
		2
	);

	// The report reads as `lk publish`'s own, and terminal controls from the
	// organization's program never reach the screen.
	let report = serde_json::from_value::<leptoskit_cloud::workers::PublishReport>(
		json!({"stores": [{"store": "play", "summary": "uploaded\u{1b}[2J"}], "steps": []}),
	)
	.unwrap();
	let text = stores::report_text(&report);
	assert!(text.starts_with("What to do next"));
	assert!(!text.contains('\u{1b}'));
	assert_eq!(printable("a\u{1b}]0;x\u{7}b\nc"), "a ]0;x b\nc");
}

#[test]
fn cloud_publish_refuses_an_upload_address_that_is_not_secure() {
	let ticket = |url: &str| {
		serde_json::from_value::<leptoskit_cloud::deployments::UploadTicket>(json!({
			"url": url, "method": "PUT", "headers": {}, "expires_at": "2026-11-18T00:00:00Z"
		}))
		.unwrap()
	};
	for refused in [
		"http://127.0.0.1:9/upload",
		"http://store.example/upload",
		"https://user:pass@store.example/upload",
		"file:///etc/passwd",
	] {
		let error = transport::put(&ticket(refused), b"bytes", false).unwrap_err();
		assert!(!format!("{error:?}").contains("store.example"), "{error:?}");
	}
}

#[test]
fn cloud_output_from_the_server_cannot_drive_the_terminal() {
	let shown = human(&json!({
		"name\u{1b}[2J": "value\u{1b}]52;c;aGk=\u{7}",
		"url": "https://store.example/\u{202e}gnp.exe",
	}));
	assert!(!shown.contains('\u{1b}'));
	assert!(!shown.contains('\u{7}'));
	assert!(!shown.contains('\u{202e}'));
	let rejected = transport::Reply {
		status: 400,
		body: "ServerError|some_new_code: look\u{1b}[1A here".into(),
	}
	.result::<Value>(&[])
	.unwrap_err()
	.to_string();
	assert!(!rejected.contains('\u{1b}'), "{rejected}");
}

#[test]
fn cloud_refusals_hide_a_secret_even_when_json_escaped() {
	let secret = Secret::new("pa\"ss\\word".into());
	let error = transport::Reply {
		status: 400,
		body: r#"ServerError|value_not_text: got "pa\"ss\\word""#.into(),
	}
	.result::<Value>(&[&secret])
	.unwrap_err();
	let rejected = error.downcast_ref::<transport::Rejected>().unwrap();
	assert!(
		!format!("{rejected:?}").contains(r#"pa\"ss"#),
		"{rejected:?}"
	);
}

#[test]
fn cloud_env_token_only_goes_to_an_origin_named_outside_the_project() {
	// No token: any origin.
	assert!(check_token_origin(false, None, "https://elsewhere.example").is_ok());
	// A token goes to the hosted cloud, or to an origin the caller named.
	assert!(check_token_origin(true, None, DEFAULT_URL).is_ok());
	assert!(
		check_token_origin(
			true,
			Some("https://self-hosted.example/"),
			"https://self-hosted.example"
		)
		.is_ok()
	);
	// Never to one only leptoskit.toml names.
	let error = check_token_origin(true, None, "https://attacker.example")
		.unwrap_err()
		.to_string();
	assert!(error.contains("LEPTOSKIT_CLOUD_URL"), "{error}");
	assert!(
		check_token_origin(
			true,
			Some("https://self-hosted.example"),
			"https://attacker.example"
		)
		.is_err()
	);
}

/// The tool call, in the child process the tests below start. It lives in
/// `mcp::cloud`'s tests because `call` is that module's.
const CLOUD_TOOL_CALL: &str = "mcp::cloud::tests::subprocess_helper";

/// Runs one cloud tool call, as `leptoskit mcp` would, in a child process
/// with exactly `environment`, in a directory holding `config`. The answer is
/// the tool's. `LEPTOSKIT_CLOUD_TOKEN` is read from the environment of the
/// whole process, which no test can set for itself.
fn tool_call(environment: &[(&str, &str)], config: &str, params: &Value) -> Value {
	let scratch = tempfile::tempdir().unwrap();
	let project = scratch.path().join("project");
	std::fs::create_dir(&project).unwrap();
	std::fs::write(project.join("leptoskit.toml"), config).unwrap();
	let written = scratch.path().join("answer.json");
	let mut command = std::process::Command::new(std::env::current_exe().unwrap());
	command
		.args([
			"--exact",
			CLOUD_TOOL_CALL,
			"--nocapture",
			"--test-threads=1",
		])
		.env_clear()
		.env("LEPTOSKIT_TEST_TOOL_CALL", params.to_string())
		.env("LEPTOSKIT_TEST_TOOL_ANSWER", &written)
		// No stored session, whatever the person running the tests has.
		.env("XDG_CONFIG_HOME", scratch.path())
		.env("PATH", std::env::var_os("PATH").unwrap_or_default())
		.current_dir(&project);

	// Winsock loads its providers relative to SystemRoot on Windows.
	if let Some(system_root) = std::env::var_os("SystemRoot") {
		command.env("SystemRoot", system_root);
	}

	if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
		command.env("LLVM_PROFILE_FILE", profile);
	}

	for (name, value) in environment {
		command.env(name, value);
	}

	let output = command.output().unwrap();
	assert!(
		output.status.success(),
		"the tool call's process failed\nstdout:\n{}\nstderr:\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);
	serde_json::from_str(&std::fs::read_to_string(written).unwrap()).unwrap()
}

#[test]
fn cloud_tools_do_not_send_the_environment_token_to_a_url_argument() {
	// `LEPTOSKIT_CLOUD_TOKEN` is set, `leptoskit.toml` names an origin, and
	// the call's `url` repeats it. No person named that cloud, so nothing
	// reaches it, and the refusal tells the model the one way to.
	let received = Arc::new(Mutex::new(Vec::new()));
	let seen = Arc::clone(&received);
	let server = server(move |path, authorization, _| {
		seen.lock()
			.unwrap()
			.push((path.to_owned(), authorization.to_owned()));
		axum::http::StatusCode::UNAUTHORIZED.into_response()
	});
	let answer = tool_call(
		&[("LEPTOSKIT_CLOUD_TOKEN", "known-api")],
		&format!("[cloud]\nurl = \"{}\"\n", server.url),
		&json!({"name": "cloud_status", "arguments": {"url": server.url, "org": "team", "project": "notes"}}),
	);
	assert_eq!(*received.lock().unwrap(), []);
	assert_eq!(answer["isError"], true);
	let text = answer["content"][0]["text"].as_str().unwrap();
	assert!(text.contains("LEPTOSKIT_CLOUD_URL"), "{text}");

	assert!(!text.contains("--url"), "{text}");
}

#[test]
fn cloud_tools_send_the_environment_token_where_the_environment_names_a_cloud() {
	// `LEPTOSKIT_CLOUD_URL` names one cloud and the call's `url` another. The
	// token follows the variable, the call succeeds there, and the other
	// origin is never asked for anything.
	let status = json!({"environment": "production", "cluster": null, "hostname": null, "reported_at": null, "processes": []});
	let named = Arc::new(Mutex::new(Vec::new()));
	let called = Arc::new(Mutex::new(Vec::new()));
	let answered = status.clone();
	let chosen = {
		let seen = Arc::clone(&named);
		server(move |path, authorization, _| {
			seen.lock()
				.unwrap()
				.push((path.to_owned(), authorization.to_owned()));
			json_response(answered.clone())
		})
	};
	let argument = {
		let seen = Arc::clone(&called);
		server(move |path, authorization, _| {
			seen.lock()
				.unwrap()
				.push((path.to_owned(), authorization.to_owned()));
			axum::http::StatusCode::UNAUTHORIZED.into_response()
		})
	};
	let answer = tool_call(
		&[
			("LEPTOSKIT_CLOUD_TOKEN", "known-api"),
			("LEPTOSKIT_CLOUD_URL", chosen.url.as_str()),
		],
		"[app]\nname = \"notes\"\n",
		&json!({"name": "cloud_status", "arguments": {"url": argument.url, "org": "team", "project": "notes"}}),
	);
	assert_eq!(
		*named.lock().unwrap(),
		[(
			"/rpc/environment_status".to_owned(),
			"Bearer known-api".to_owned()
		)]
	);

	assert_eq!(*called.lock().unwrap(), []);
	assert_eq!(answer["isError"], false);
	assert_eq!(
		serde_json::from_str::<Value>(answer["content"][0]["text"].as_str().unwrap()).unwrap(),
		status
	);
}

#[test]
fn cloud_publish_refuses_to_pack_a_home_directory() {
	let home = tempfile::tempdir().unwrap();
	std::fs::write(home.path().join("leptoskit.toml"), "[app]\nname = \"x\"\n").unwrap();
	std::fs::create_dir(home.path().join(".ssh")).unwrap();
	let server = server(|path, _, _| panic!("no call expected, got {path}"));
	let directory = private_directory();
	let context = signed_in(
		&server,
		&directory,
		Some(home.path().join("leptoskit.toml")),
	);
	let error = execute(&parsed(&["publish", "play"]), &context)
		.unwrap_err()
		.to_string();
	assert!(error.contains("home or system directory"), "{error}");
}

/// A test notification says how far it got, stops at the step that failed,
/// and fails the command, so a script sees it.
#[test]
fn a_test_notification_says_which_step_failed() {
	let args = parsed(&["notifications", "test"]);
	let sent = json!({"devices": [
		{"platform": "web_push", "accepted": true},
		{"platform": "apns", "accepted": false, "reason": "turn it on again\u{1b}[2J"},
	]});
	let text = format_human(&args, &sent);
	assert_eq!(text.matches("ok      ").count(), 5, "{text}");
	assert!(!text.contains("failed"), "{text}");
	assert!(text.contains("Browser or Android phone: sent"), "{text}");
	assert!(
		text.contains("Apple device: not sent: turn it on again"),
		"{text}"
	);
	assert!(!text.contains('\u{1b}'), "{text}");
	ship::notification_test_outcome(&args, &sent).unwrap();

	let stopped = json!({
		"failed": {"step": "send", "reason": "it didn't answer"},
		"devices": [],
	});
	let text = format_human(&args, &stopped);
	assert!(
		text.ends_with(
			"ok      You have an account in the app\nfailed  The notifications service took the \
			 test\n        it didn't answer"
		),
		"{text}"
	);
	assert!(ship::notification_test_outcome(&args, &stopped).is_err());

	// Only the test fails for what it found.
	ship::notification_test_outcome(&parsed(&["notifications"]), &stopped).unwrap();
}

#[test]
fn notifications_say_what_their_state_means() {
	let none = ship::notifications_text(&Value::Null);
	assert!(none.contains("[services.notifications]"), "{none}");

	let failed = ship::notifications_text(&json!({
		"tenant": "00000000-0000-0000-0000-000000000001",
		"database": "ntf_00000000000000000000000000000001",
		"state": {"state": "failed", "reason": "APNs needs a team ID\u{1b}[2J"},
		"reported_at": "2026-11-25T12:00:00Z",
		"providers": [],
		"settings": [],
		"project_pushes_this_month": 0,
		"rotating": true,
		"created_at": "2026-11-25T12:00:00Z"
	}));
	assert!(
		failed.starts_with("Notifications: failed: APNs needs a team ID"),
		"{failed}"
	);
	assert!(!failed.contains('\u{1b}'), "{failed}");
	assert!(failed.contains("Push providers: none"), "{failed}");
	assert!(failed.contains("Deploy to finish"), "{failed}");
	assert!(!failed.contains("Pushes are paused"), "{failed}");

	let paused = ship::notifications_text(&json!({
		"tenant": "00000000-0000-0000-0000-000000000001",
		"database": "ntf_00000000000000000000000000000001",
		"state": {"state": "serving"},
		"providers": ["apns"],
		"settings": [],
		"project_pushes_this_month": 10000,
		"pushes_paused": true,
		"created_at": "2026-11-25T12:00:00Z"
	}));
	assert!(paused.contains("Pushes are paused"), "{paused}");
	assert!(paused.contains("the inbox keeps working"), "{paused}");

	let serving = ship::notifications_text(&json!({
		"tenant": "00000000-0000-0000-0000-000000000001",
		"database": "ntf_00000000000000000000000000000001",
		"state": {"state": "serving"},
		"reported_at": null,
		"providers": ["apns", "web_push"],
		"settings": [],
		"project_pushes_this_month": 1234,
		"created_at": "2026-11-25T12:00:00Z"
	}));
	assert_eq!(
		serving,
		"Notifications: serving\nPush providers: apns, web_push\nPushes this month (whole \
		 project): 1234\nDatabase: ntf_00000000000000000000000000000001"
	);

	let partly = ship::notifications_text(&json!({
		"tenant": "00000000-0000-0000-0000-000000000001",
		"database": "ntf_00000000000000000000000000000001",
		"state": {"state": "serving"},
		"providers": ["apns", "web_push"],
		"problems": [{"provider": "apns", "reason": "Missing: APNS_TEAM_ID.\u{1b}[2J"}],
		"managed_web_push": true,
		"settings": [],
		"project_pushes_this_month": 0,
		"created_at": "2026-11-25T12:00:00Z"
	}));
	assert!(
		partly.starts_with(
			"Notifications: serving\nPush providers: apns, web_push (with the key LeptosKit Cloud \
			 made)\n  apns is off: Missing: APNS_TEAM_ID"
		),
		"{partly}"
	);
	assert!(
		partly.contains("The inbox and the other providers work."),
		"{partly}"
	);
	assert!(!partly.contains('\u{1b}'), "{partly}");
}

#[test]
fn cloud_invite_redeem_never_echoes_code_on_refusal() {
	let code = "lki_a1b2c3d4_00112233445566778899aabbccddeeff";
	let server = server(move |path, _, _| {
		assert_eq!(path, "/rpc/redeem_cloud_invite");
		(
			axum::http::StatusCode::NOT_FOUND,
			format!("ServerError|invite_invalid: rejected {code}"),
		)
			.into_response()
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let error = execute(&parsed(&["invite", "redeem", code]), &context).unwrap_err();
	assert!(!format!("{error:?}").contains(code), "{error:?}");
	assert!(!error.to_string().contains(code), "{error}");
}

#[test]
fn cloud_invite_redeem_plan_not_applied_names_current_plan_and_hides_code() {
	let code = "lki_a1b2c3d4_00112233445566778899aabbccddeeff";
	let server = server(move |path, _, _| {
		assert_eq!(path, "/rpc/redeem_cloud_invite");
		(
			axum::http::StatusCode::CONFLICT,
			format!(
				"ServerError|plan_not_applied: `ana` is already on the `pro` plan, so this \
				 invite's `team` plan wasn't applied ({code})"
			),
		)
			.into_response()
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let error = execute(&parsed(&["invite", "redeem", code]), &context).unwrap_err();
	let rendered = error.to_string();
	assert!(rendered.contains("already on the `pro` plan"), "{rendered}");
	assert!(rendered.contains("lk cloud billing status"), "{rendered}");

	assert!(!rendered.contains(code), "{rendered}");
	assert!(!format!("{error:?}").contains(code), "{error:?}");
}

fn mock_solana_cloud_server(
	wallet_expected: String,
	blockhash_reply: String,
	rpc_url_reply: String,
	sig_expected: String,
) -> Server {
	use base64::Engine as _;

	let dummy_ix = |tag: u8| {
		json!({
			"program_id": leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID,
			"accounts": [{
				"pubkey": wallet_expected,
				"is_signer": true,
				"is_writable": true,
			}],
			"data_base64": base64::engine::general_purpose::STANDARD.encode([tag, 1, 2, 3]),
			"description": format!("test instruction {tag}"),
		})
	};
	let prepare_ix = dummy_ix(1);
	let cancel_ix = dummy_ix(2);
	let resume_ix = dummy_ix(3);

	server(move |path, auth, body| {
		assert_eq!(auth, "Bearer lkc_agent_billing_token");
		let parsed: Value = serde_json::from_str(body).unwrap();
		match path {
			"/rpc/subscription" => json_response(json!({
				"plan": "hobby",
				"payments": false,
				"sold": [],
				"status": null,
				"period_end": null,
				"cancel_at_period_end": false,
				"solana_payments": true,
				"solana_sold": [{
					"plan": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"plan_id": 1,
					"mint": leptoskit_cloud::solana::USDC_DEVNET_MINT,
					"amount": 29_000_000,
					"period_hours": 720
				}]
			})),
			"/rpc/solana_subscription_prepare" => {
				assert_eq!(parsed["subscriber"], wallet_expected);
				assert_eq!(parsed["plan"], "pro");
				json_response(json!({
					"cluster": "devnet",
					"rpc_url": rpc_url_reply,
					"program_id": leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID,
					"plan_slug": "pro",
					"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
					"subscription_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
					"subscription_authority_pda": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
					"subscriber_ata": "11111111111111111111111111111111",
					"mint": leptoskit_cloud::solana::USDC_DEVNET_MINT,
					"amount": 29_000_000,
					"period_hours": 720,
					"recent_blockhash": blockhash_reply,
					"needs_ata_create": false,
					"needs_authority_init": true,
					"instructions": [prepare_ix],
				}))
			}
			"/rpc/solana_subscription_verify" => {
				assert_eq!(parsed["subscriber"], wallet_expected);
				assert_eq!(parsed["plan"], "pro");
				assert_eq!(parsed["tx_signature"], sig_expected);
				json_response(json!({
					"plan": "pro",
					"payments": false,
					"sold": [],
					"status": "active",
					"period_end": "2026-12-29T00:00:00Z",
					"cancel_at_period_end": false,
					"provider": "solana",
					"solana_payments": true,
					"solana_sold": [],
					"solana": {
						"cluster": "devnet",
						"program_id": leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID,
						"subscriber": wallet_expected,
						"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
						"delegation_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
						"authority_pda": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
						"mint": leptoskit_cloud::solana::USDC_DEVNET_MINT,
						"tx_signature": sig_expected,
					}
				}))
			}
			"/rpc/solana_subscription_cancel_prepare" => json_response(json!({
				"cluster": "devnet",
				"rpc_url": rpc_url_reply,
				"program_id": leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID,
				"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
				"subscription_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
				"recent_blockhash": blockhash_reply,
				"instructions": [cancel_ix],
			})),
			"/rpc/solana_subscription_resume_prepare" => json_response(json!({
				"cluster": "devnet",
				"rpc_url": rpc_url_reply,
				"program_id": leptoskit_cloud::solana::SUBSCRIPTIONS_PROGRAM_ID,
				"plan_pda": "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T",
				"subscription_pda": "7EcDhSYGxXyscszYEp35KHN8vvw3svAuLKTzXwCFLtV",
				"recent_blockhash": blockhash_reply,
				"instructions": [resume_ix],
			})),
			other => panic!("unexpected path: {other}"),
		}
	})
}

#[test]
fn cloud_billing_status_and_solana_autonomous_flow_with_api_token() {
	use base64::Engine as _;
	use ring::signature::Ed25519KeyPair;
	use ring::signature::KeyPair as _;

	let seed = [0x42u8; 32];
	let keypair = Ed25519KeyPair::from_seed_unchecked(&seed).expect("valid Ed25519 seed");
	let pubkey_bytes: [u8; 32] = keypair.public_key().as_ref().try_into().unwrap();
	let wallet = leptoskit_cloud::solana::SolanaAddress::from_bytes(pubkey_bytes).to_string();

	let dir = private_directory();
	let keypair_path = dir.path().join("agent-wallet.json");
	let mut raw_keypair = Vec::with_capacity(64);
	raw_keypair.extend_from_slice(&seed);
	raw_keypair.extend_from_slice(&pubkey_bytes);
	std::fs::write(&keypair_path, serde_json::to_string(&raw_keypair).unwrap()).unwrap();

	let blockhash = leptoskit_cloud::solana::SolanaAddress::from_bytes([9u8; 32]).to_string();
	let fake_sig = leptoskit_db::base58::encode(&[7u8; 64]);
	let rpc_txs = Arc::new(Mutex::new(Vec::<String>::new()));
	let rpc_txs_seen = Arc::clone(&rpc_txs);
	let rpc_sig = fake_sig.clone();

	// Local mock Solana JSON-RPC server validating sendTransaction wire bytes.
	let rpc_server = server(move |_path, _auth, body| {
		let req: Value = serde_json::from_str(body).expect("JSON-RPC body");
		assert_eq!(req["method"], "sendTransaction");
		let tx_b64 = req["params"][0].as_str().expect("base64 tx").to_owned();
		let tx_bytes = base64::engine::general_purpose::STANDARD
			.decode(&tx_b64)
			.expect("valid base64");
		assert_eq!(tx_bytes[0], 1, "one compact-u16 signature");
		let sig = &tx_bytes[1..65];
		let msg = &tx_bytes[65..];
		let verified =
			ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &pubkey_bytes)
				.verify(msg, sig);
		assert!(
			verified.is_ok(),
			"transaction Ed25519 signature must verify"
		);
		rpc_txs_seen.lock().unwrap().push(tx_b64);
		json_response(json!({ "jsonrpc": "2.0", "id": 1, "result": rpc_sig }))
	});

	let cloud_server = mock_solana_cloud_server(
		wallet.clone(),
		blockhash,
		rpc_server.url.clone(),
		fake_sig.clone(),
	);

	let context = Context {
		client: Client::new(
			&cloud_server.url,
			dir.path(),
			Some(Secret::new("lkc_agent_billing_token".into())),
		)
		.unwrap(),
		url: cloud_server.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	// 1. Billing status works with a billing API token (no browser login).
	let status = execute(&parsed(&["billing", "status", "--org", "acme"]), &context).unwrap();
	assert_eq!(status["plan"], "hobby");
	let rendered = billing::status_text(&status);
	assert!(rendered.contains("Plan: Hobby"), "{rendered}");
	assert!(rendered.contains("Solana plans:"), "{rendered}");

	// 2. Autonomous prepare + Ed25519 sign + RPC submit + control-plane verify.
	let kp_str = keypair_path.to_str().unwrap();
	let result = execute(
		&parsed(&[
			"billing",
			"solana",
			"prepare",
			"--org",
			"acme",
			"--plan",
			"pro",
			"--keypair",
			kp_str,
			"--submit",
		]),
		&context,
	)
	.unwrap();
	assert_eq!(result["submitted"], true);
	assert_eq!(result["signature"], fake_sig);
	assert_eq!(result["subscription"]["plan"], "pro");
	assert_eq!(result["subscription"]["provider"], "solana");
	let active_rendered = billing::status_text(&result["subscription"]);
	assert!(
		active_rendered.contains("Provider: solana"),
		"{active_rendered}"
	);

	assert!(active_rendered.contains(&wallet), "{active_rendered}");

	// 3. Cancel & resume --submit both sign and submit validly.
	let canceled = execute(
		&parsed(&[
			"billing",
			"solana",
			"cancel",
			"--org",
			"acme",
			"--keypair",
			kp_str,
			"--submit",
		]),
		&context,
	)
	.unwrap();
	assert_eq!(canceled["submitted"], true);
	let resumed = execute(
		&parsed(&[
			"billing",
			"solana",
			"resume",
			"--org",
			"acme",
			"--keypair",
			kp_str,
			"--submit",
		]),
		&context,
	)
	.unwrap();
	assert_eq!(resumed["submitted"], true);
	assert_eq!(rpc_txs.lock().unwrap().len(), 3);
}

#[test]
fn cloud_billing_solana_validates_keypair_and_flags() {
	let dir = private_directory();
	let bad_kp = dir.path().join("bad.json");
	std::fs::write(&bad_kp, "[1, 2, 3]").unwrap();

	let server = server(|path, _, _| panic!("no RPC expected, got {path}"));
	let context = Context {
		client: Client::new(
			&server.url,
			dir.path(),
			Some(Secret::new("lkc_token".into())),
		)
		.unwrap(),
		url: server.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	let err = execute(
		&parsed(&[
			"billing",
			"solana",
			"prepare",
			"--org",
			"acme",
			"--plan",
			"pro",
			"--wallet",
			"11111111111111111111111111111111",
			"--submit",
		]),
		&context,
	)
	.unwrap_err()
	.to_string();
	assert!(err.contains("--keypair"), "{err}");

	let err = execute(
		&parsed(&[
			"billing",
			"solana",
			"prepare",
			"--org",
			"acme",
			"--plan",
			"pro",
			"--keypair",
			bad_kp.to_str().unwrap(),
		]),
		&context,
	)
	.unwrap_err()
	.to_string();
	assert!(err.contains("64 bytes"), "{err}");
}

#[test]
fn cloud_operator_invite_issue_list_revoke_and_forbids_api_token() {
	let invite_id = uuid::Uuid::now_v7();
	let issued_code = format!("lki_0123abcd_{}", "f".repeat(32));
	let seen = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
	let seen_clone = Arc::clone(&seen);
	let code_reply = issued_code.clone();

	let cloud = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer known-access");
		let parsed: Value = serde_json::from_str(body).unwrap();
		seen_clone
			.lock()
			.unwrap()
			.push((path.to_owned(), parsed.clone()));
		match path {
			"/rpc/issue_cloud_invite" => {
				assert_eq!(parsed["note"], "beta cohort");
				assert_eq!(parsed["max_uses"], 25);
				assert_eq!(parsed["expires_in_days"], 14);
				json_response(json!({
					"invite": {
						"id": invite_id,
						"prefix": "0123abcd",
						"email": null,
						"note": "beta cohort",
						"max_uses": 25,
						"uses": 0,
						"expires_at": "2026-12-14T00:00:00Z",
						"revoked_at": null,
						"issued_by": uuid::Uuid::nil(),
						"created_at": "2026-11-30T00:00:00Z",
					},
					"code": code_reply,
				}))
			}
			"/rpc/cloud_invites" => json_response(json!([{
				"id": invite_id,
				"prefix": "0123abcd",
				"email": null,
				"note": "beta cohort",
				"max_uses": 25,
				"uses": 3,
				"expires_at": "2026-12-14T00:00:00Z",
				"revoked_at": null,
				"issued_by": uuid::Uuid::nil(),
				"created_at": "2026-11-30T00:00:00Z",
			}])),
			"/rpc/revoke_cloud_invite" => {
				assert_eq!(parsed["invite"], invite_id.to_string());
				json_response(json!({
					"id": invite_id,
					"prefix": "0123abcd",
					"email": null,
					"note": "beta cohort",
					"max_uses": 25,
					"uses": 3,
					"expires_at": "2026-12-14T00:00:00Z",
					"revoked_at": "2026-11-30T01:00:00Z",
					"issued_by": uuid::Uuid::nil(),
					"created_at": "2026-11-30T00:00:00Z",
				}))
			}
			other => panic!("unexpected path: {other}"),
		}
	});

	let dir = private_directory();
	let store = Store::new(dir.path(), &cloud.url);
	store.save(&session(u64::MAX)).unwrap();

	// API token is rejected client-side for all operator commands.
	let token_ctx = Context {
		client: Client::new(&cloud.url, dir.path(), Some(Secret::new("lkc_ci".into()))).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};
	let err = execute(&parsed(&["operator", "invite", "list"]), &token_ctx)
		.unwrap_err()
		.to_string();
	assert!(err.contains("lk cloud login"), "{err}");

	// Signed-in operator session runs issue, list, and revoke cleanly.
	let ctx = Context {
		client: Client::new(&cloud.url, dir.path(), None).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	let issue_args = parsed(&[
		"operator",
		"invite",
		"issue",
		"--note",
		"beta cohort",
		"--max-uses",
		"25",
		"--expires-in-days",
		"14",
	]);
	let issued = execute(&issue_args, &ctx).unwrap();
	assert_eq!(issued["code"], issued_code);

	if let CloudCommand::Operator { command } = &issue_args.command {
		let text = operator::format_output(command, &issued);
		assert!(text.contains(&issued_code), "{text}");
		assert!(text.contains("beta cohort"), "{text}");
	}

	let list_args = parsed(&["operator", "invite", "list"]);
	let listed = execute(&list_args, &ctx).unwrap();
	assert_eq!(listed.as_array().unwrap().len(), 1);

	if let CloudCommand::Operator { command } = &list_args.command {
		let text = operator::format_output(command, &listed);
		assert!(text.contains("lki_0123abcd"), "{text}");
		assert!(text.contains("3/25"), "{text}");
		assert!(text.contains("active"), "{text}");
	}

	let revoke_args = parsed(&["operator", "invite", "revoke", &invite_id.to_string()]);
	let revoked = execute(&revoke_args, &ctx).unwrap();
	assert!(revoked["revoked_at"].is_string());

	if let CloudCommand::Operator { command } = &revoke_args.command {
		let text = operator::format_output(command, &revoked);
		assert!(text.contains("Revoked"), "{text}");
	}

	assert_eq!(seen.lock().unwrap().len(), 3);
}

#[test]
fn cloud_operator_grants_plans_and_issues_invites_that_carry_one() {
	let grant_id = uuid::Uuid::now_v7();
	let grant = move |expires_at: Value| {
		json!({
			"id": grant_id,
			"organization": "acme",
			"plan": "pro",
			"expires_at": expires_at,
			"trial": false,
			"note": "design partner",
			"granted_by": uuid::Uuid::nil(),
			"invite": null,
			"created_at": "2026-12-01T00:00:00Z",
		})
	};
	let seen = Arc::new(Mutex::new(Vec::<String>::new()));
	let seen_clone = Arc::clone(&seen);

	let cloud = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer known-access");
		let parsed: Value = serde_json::from_str(body).unwrap();
		seen_clone.lock().unwrap().push(path.to_owned());
		match path {
			"/rpc/grant_plan" => {
				assert_eq!(
					parsed,
					json!({
						"organization": "acme",
						"plan": "pro",
						"days": 30,
						"note": "design partner",
					})
				);
				json_response(grant(json!("2026-12-31T00:00:00Z")))
			}
			"/rpc/revoke_plan_grant" => {
				assert_eq!(parsed, json!({ "organization": "acme" }));
				json_response(grant(json!("2026-12-31T00:00:00Z")))
			}
			"/rpc/plan_grants" => json_response(json!([grant(Value::Null), {
				"id": uuid::Uuid::now_v7(),
				"organization": "dan",
				"plan": "pro",
				"expires_at": "2026-12-31T00:00:00Z",
				"trial": true,
				"note": "",
				"granted_by": null,
				"invite": null,
				"created_at": "2026-12-01T00:00:00Z",
			}])),
			"/rpc/issue_cloud_invite" => {
				assert_eq!(parsed["plan"], "team");
				assert_eq!(parsed["plan_days"], 30);
				json_response(json!({
					"invite": {
						"id": uuid::Uuid::now_v7(),
						"prefix": "0123abcd",
						"email": null,
						"note": "",
						"max_uses": 1,
						"uses": 0,
						"expires_at": null,
						"revoked_at": null,
						"issued_by": uuid::Uuid::nil(),
						"created_at": "2026-12-01T00:00:00Z",
						"plan": "team",
						"plan_days": 30,
					},
					"code": format!("lki_0123abcd_{}", "f".repeat(32)),
				}))
			}
			other => panic!("unexpected path: {other}"),
		}
	});

	let dir = private_directory();
	let store = Store::new(dir.path(), &cloud.url);
	store.save(&session(u64::MAX)).unwrap();
	let ctx = Context {
		client: Client::new(&cloud.url, dir.path(), None).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	let text = |args: &CloudArgs, value: &Value| match &args.command {
		CloudCommand::Operator { command } => operator::format_output(command, value),
		_ => unreachable!("an operator command"),
	};

	let grant_args = parsed(&[
		"operator",
		"plan",
		"grant",
		"acme",
		"--plan",
		"pro",
		"--days",
		"30",
		"--note",
		"design partner",
	]);
	let granted = execute(&grant_args, &ctx).unwrap();
	assert_eq!(
		text(&grant_args, &granted),
		"Granted `acme` the Pro plan until 2026-12-31 00:00 UTC. Environments the plan allows start \
		 again."
	);

	let list_args = parsed(&["operator", "plan", "list"]);
	let listed = execute(&list_args, &ctx).unwrap();
	assert_eq!(
		text(&list_args, &listed),
		"ORGANIZATION\tPLAN\tKIND\tENDS\tNOTE\nacme\tPro\tgrant\tnever\tdesign \
		 partner\ndan\tPro\ttrial\t2026-12-31 00:00 UTC\t"
	);
	assert_eq!(text(&list_args, &json!([])), "No plan grants.");

	let revoke_args = parsed(&["operator", "plan", "revoke", "acme"]);
	let revoked = execute(&revoke_args, &ctx).unwrap();
	assert_eq!(
		text(&revoke_args, &revoked),
		"Revoked the Pro plan granted to `acme`."
	);

	let issue_args = parsed(&[
		"operator",
		"invite",
		"issue",
		"--plan",
		"team",
		"--plan-days",
		"30",
	]);
	let issued = execute(&issue_args, &ctx).unwrap();
	assert!(
		text(&issue_args, &issued).ends_with("\nGrants: Team for 30 days"),
		"{}",
		text(&issue_args, &issued)
	);

	// Days without a plan are refused before anything is sent.
	let error = refused(&["operator", "invite", "issue", "--plan-days", "30"]);
	assert!(error.contains("--plan"), "{error}");
	assert_eq!(seen.lock().unwrap().len(), 4);
}

/// What clap says when it refuses `lk cloud <args>`.
fn refused(args: &[&str]) -> String {
	use clap::Parser as _;
	crate::cli::Cli::try_parse_from(["lk", "cloud"].into_iter().chain(args.iter().copied()))
		.map(|_| ())
		.unwrap_err()
		.to_string()
}

/// `lk cloud operator workers` says when each worker last asked for work, and
/// `jobs` what waits for one: together, why nothing is built.
#[test]
fn cloud_operators_see_workers_and_the_jobs_that_wait_for_them() {
	let id = |last: u8| uuid::Uuid::from_bytes([last; 16]);
	let worker = move |last: u8, name: &str, role: &str| {
		json!({
			"id": id(last),
			"name": name,
			"role": role,
			"prefix": "lkw_0a1b2c3d",
			"organization": null,
			"cluster": null,
			"capabilities": [],
			"paired_at": "2026-12-01T00:00:00Z",
			"last_seen_at": null,
			"revoked_at": null,
		})
	};
	let cloud = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer known-access");
		let parsed: Value = serde_json::from_str(body).unwrap();
		match path {
			"/rpc/workers" => {
				let mut build = worker(3, "build-1", "build");
				build["last_seen_at"] = json!("2026-12-24T18:49:12Z");
				let mut cluster = worker(2, "eu-1", "cluster");
				cluster["cluster"] = json!("eu-1");
				cluster["last_seen_at"] = json!("2026-12-25T19:41:00Z");
				let mut acme = worker(1, "acme-mac", "build");
				acme["organization"] = json!("acme");
				acme["revoked_at"] = json!("2026-12-02T00:00:00Z");
				json_response(json!([build, cluster, acme]))
			}
			"/rpc/jobs" => {
				let state = parsed["state"].as_str();
				assert!(matches!(state, None | Some("abandoned")), "{parsed}");
				json_response(json!([
					{
						"id": id(9),
						"kind": "build_server",
						"state": state.unwrap_or("queued"),
						"attempt": 0,
						"deployment": {
							"organization": "acme",
							"project": "shop",
							"environment": "staging",
							"number": 3,
						},
						"worker": null,
						"lease_expires_at": null,
						"created_at": "2026-12-25T01:36:00Z",
						"updated_at": "2026-12-25T01:36:00Z",
					},
					{
						"id": id(8),
						"kind": "destroy_environment",
						"state": state.unwrap_or("leased"),
						"attempt": 1,
						"deployment": null,
						"worker": id(2),
						"lease_expires_at": "2026-12-25T01:37:00Z",
						"created_at": "2026-12-25T01:35:00Z",
						"updated_at": "2026-12-25T01:36:00Z",
					},
				]))
			}
			other => panic!("unexpected path: {other}"),
		}
	});

	let dir = private_directory();
	let store = Store::new(dir.path(), &cloud.url);
	store.save(&session(u64::MAX)).unwrap();
	let ctx = Context {
		client: Client::new(&cloud.url, dir.path(), None).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};
	let printed = |args: &[&str]| {
		let args = parsed(args);
		format_human(&args, &execute(&args, &ctx).unwrap())
	};

	insta::assert_snapshot!(
		"operator_workers_and_jobs",
		[
			printed(&["operator", "workers"]),
			printed(&["operator", "jobs"]),
			printed(&["operator", "jobs", "--state", "abandoned"]),
		]
		.join("\n\n")
	);
	assert_eq!(
		format_human(&parsed(&["operator", "workers"]), &json!([])),
		"No worker is paired, so nothing is built or released."
	);
	assert_eq!(
		format_human(&parsed(&["operator", "jobs"]), &json!([])),
		"No jobs."
	);
	assert!(
		refused(&["operator", "jobs", "--state", "failed"])
			.contains("queued, leased, unknown, done, abandoned")
	);
}

/// `lk cloud waitlist join` and `lk cloud operator waitlist list|admit`
/// send what they say and print the answer.
#[test]
fn cloud_waitlist_is_joined_and_operators_let_people_in() {
	let entry_id = uuid::Uuid::now_v7();
	let entry = move |admitted_at: Value| {
		json!({
			"id": entry_id,
			"account": uuid::Uuid::nil(),
			"email": "dave@example.com",
			"joined_at": "2026-12-01T00:00:00Z",
			"admitted_at": admitted_at,
			"admitted_by": null,
		})
	};
	let seen = Arc::new(Mutex::new(Vec::<String>::new()));
	let seen_clone = Arc::clone(&seen);

	let cloud = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer known-access");
		let parsed: Value = serde_json::from_str(body).unwrap();
		seen_clone.lock().unwrap().push(path.to_owned());
		match path {
			"/rpc/join_waitlist" => {
				assert_eq!(parsed, json!({}));
				json_response(json!({ "admitted": false, "joined_at": "2026-12-01T00:00:00Z" }))
			}
			"/rpc/waitlist" => json_response(json!([entry(Value::Null)])),
			"/rpc/admit_from_waitlist" => {
				assert_eq!(
					parsed,
					json!({ "entry": entry_id, "plan": "pro", "days": 30 })
				);
				json_response(entry(json!("2026-12-02T00:00:00Z")))
			}
			other => panic!("unexpected path: {other}"),
		}
	});

	let dir = private_directory();
	let store = Store::new(dir.path(), &cloud.url);
	store.save(&session(u64::MAX)).unwrap();
	let ctx = Context {
		client: Client::new(&cloud.url, dir.path(), None).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	let join_args = parsed(&["waitlist", "join"]);
	let joined = execute(&join_args, &ctx).unwrap();
	assert_eq!(
		format_human(&join_args, &joined),
		"You're on the waitlist: you joined on 2026-12-01 00:00 UTC. An email goes to your \
		 verified address when you're let in."
	);
	assert_eq!(
		format_human(&join_args, &json!({ "admitted": true, "joined_at": null })),
		"You're in already: there is nothing to wait for."
	);

	let list_args = parsed(&["operator", "waitlist", "list"]);
	let listed = execute(&list_args, &ctx).unwrap();
	let entry_arg = entry_id.to_string();
	let row = [
		entry_arg.as_str(),
		"dave@example.com",
		"2026-12-01 00:00 UTC",
		"waiting",
	];
	assert_eq!(
		format_human(&list_args, &listed),
		format!("ID\tEMAIL\tJOINED\tADMITTED\n{}", row.join("\t"))
	);
	assert_eq!(
		format_human(&list_args, &json!([])),
		"Nobody is on the waitlist."
	);

	let admit_args = parsed(&[
		"operator", "waitlist", "admit", &entry_arg, "--plan", "pro", "--days", "30",
	]);
	let admitted = execute(&admit_args, &ctx).unwrap();
	assert_eq!(
		format_human(&admit_args, &admitted),
		"Let dave@example.com in on Pro for 30 days, and mailed them."
	);
	let plain_args = parsed(&["operator", "waitlist", "admit", &entry_arg]);
	assert_eq!(
		format_human(&plain_args, &admitted),
		"Let dave@example.com in, and mailed them."
	);
	// What admitting left undone is said instead.
	let mut already_in = admitted.clone();
	already_in["skipped"] = json!({ "reason": "already_in" });
	assert_eq!(
		format_human(&admit_args, &already_in),
		"dave@example.com was in already, another way: marked their entry, granted nothing, and \
		 mailed nobody."
	);

	let mut plan_kept = admitted.clone();
	plan_kept["skipped"] = json!({ "reason": "plan_kept", "current_plan": "team" });
	assert_eq!(
		format_human(&admit_args, &plan_kept),
		"Let dave@example.com in, and mailed them. Their organisation keeps its team plan, so pro \
		 wasn't granted."
	);
	// The documented JSON carries it only when something was left undone.
	assert!(admitted.get("skipped").is_none(), "{admitted}");

	// Days without a plan are refused before anything is sent.
	let error = refused(&["operator", "waitlist", "admit", &entry_arg, "--days", "30"]);
	assert!(error.contains("--plan"), "{error}");
	assert_eq!(seen.lock().unwrap().len(), 3);
}

struct SolanaCollectFixture {
	_dir: tempfile::TempDir,
	_rpc_server: Server,
	_cloud: Server,
	rpc_url: String,
	puller_path: PathBuf,
	rogue_path: PathBuf,
	sent_txs: Arc<Mutex<Vec<Vec<u8>>>>,
	recorded_calls: Arc<Mutex<Vec<Value>>>,
	ctx: Context,
}

fn write_test_keypair(dir: &Path, name: &str, seed: [u8; 32]) -> (PathBuf, [u8; 32]) {
	use ring::signature::Ed25519KeyPair;
	use ring::signature::KeyPair as _;

	let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
	let pub_bytes: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
	let path = dir.join(name);
	let mut raw = Vec::with_capacity(64);
	raw.extend_from_slice(&seed);
	raw.extend_from_slice(&pub_bytes);
	std::fs::write(&path, serde_json::to_string(&raw).unwrap()).unwrap();
	(path, pub_bytes)
}

struct MockSolanaAccounts {
	period_start: i64,
	program_id: leptoskit_cloud::solana::SolanaAddress,
	token_program: leptoskit_cloud::solana::SolanaAddress,
	mint: leptoskit_cloud::solana::SolanaAddress,
	merchant: leptoskit_cloud::solana::SolanaAddress,
	subscriber: leptoskit_cloud::solana::SolanaAddress,
	plan_pda: leptoskit_cloud::solana::SolanaAddress,
	authority_pda: leptoskit_cloud::solana::SolanaAddress,
	delegation_pda: leptoskit_cloud::solana::SolanaAddress,
	subscriber_ata: leptoskit_cloud::solana::SolanaAddress,
	treasury_ata: leptoskit_cloud::solana::SolanaAddress,
	account_map: std::collections::BTreeMap<String, (String, Vec<u8>)>,
}

fn build_mock_solana_accounts(
	puller_addr: leptoskit_cloud::solana::SolanaAddress,
) -> MockSolanaAccounts {
	use leptoskit_cloud::solana::*;

	let program_id = subscriptions_program_id();
	let token_program = spl_token_program_id();
	let mint = usdc_devnet_mint();
	let merchant = SolanaAddress::from_bytes([12u8; 32]);
	let subscriber = SolanaAddress::from_bytes([22u8; 32]);
	let plan = find_plan(&program_id, &merchant, 1).unwrap();
	let authority = find_subscription_authority(&program_id, &subscriber, &mint).unwrap();
	let delegation = find_subscription_delegation(&program_id, &plan.address, &subscriber).unwrap();
	let subscriber_ata = find_associated_token_address(&subscriber, &mint, &token_program).unwrap();
	let treasury_ata = find_associated_token_address(&merchant, &mint, &token_program).unwrap();

	let now_ts = chrono::Utc::now().timestamp();
	let plan_terms = PlanTerms {
		amount: 20_000,
		period_hours: 720,
		created_at: 1_700_000_000,
	};
	let plan_bytes = PlanAccount {
		discriminator: AccountDiscriminator::Plan.as_u8(),
		owner: merchant,
		bump: plan.bump,
		status: PlanStatus::Active,
		data: PlanData {
			plan_id: 1,
			mint,
			terms: plan_terms,
			end_ts: 0,
			destinations: [
				merchant,
				system_program_id(),
				system_program_id(),
				system_program_id(),
			],
			pullers: [
				puller_addr,
				system_program_id(),
				system_program_id(),
				system_program_id(),
			],
			metadata_uri: "https://cloud.leptoskit.dev/plans/pro.json".to_owned(),
		},
	}
	.encode()
	.unwrap();
	let auth_bytes = SubscriptionAuthorityAccount {
		discriminator: AccountDiscriminator::SubscriptionAuthority.as_u8(),
		user: subscriber,
		token_mint: mint,
		payer: subscriber,
		bump: authority.bump,
		init_id: 99,
	}
	.encode()
	.to_vec();
	let delegation_bytes = SubscriptionDelegationAccount {
		header: DelegationHeader {
			discriminator: AccountDiscriminator::SubscriptionDelegation.as_u8(),
			version: 1,
			bump: delegation.bump,
			delegator: subscriber,
			delegatee: plan.address,
			payer: subscriber,
			init_id: 99,
		},
		terms: plan_terms,
		amount_pulled_in_period: 0,
		current_period_start_ts: now_ts - 60,
		expires_at_ts: 0,
	}
	.encode()
	.to_vec();
	// Delegated allowance is 12_500 (< desired 10_000 base + 3_000 overage =
	// 13_000) so collector MUST safely clamp pull_amount to 12_500 (overage
	// 2_500).
	let sub_ata_bytes = SplTokenAccountSummary {
		mint,
		owner: subscriber,
		amount: 50_000,
		delegate: Some(authority.address),
		state: SplTokenAccountState::Initialized,
		delegated_amount: 12_500,
	}
	.encode()
	.to_vec();
	let treasury_ata_bytes = SplTokenAccountSummary {
		mint,
		owner: merchant,
		amount: 0,
		delegate: None,
		state: SplTokenAccountState::Initialized,
		delegated_amount: 0,
	}
	.encode()
	.to_vec();

	let account_map = std::collections::BTreeMap::from([
		(
			plan.address.to_string(),
			(program_id.to_string(), plan_bytes),
		),
		(
			delegation.address.to_string(),
			(program_id.to_string(), delegation_bytes),
		),
		(
			authority.address.to_string(),
			(program_id.to_string(), auth_bytes),
		),
		(
			subscriber_ata.address.to_string(),
			(token_program.to_string(), sub_ata_bytes),
		),
		(
			treasury_ata.address.to_string(),
			(token_program.to_string(), treasury_ata_bytes),
		),
	]);

	MockSolanaAccounts {
		period_start: now_ts - 60,
		program_id,
		token_program,
		mint,
		merchant,
		subscriber,
		plan_pda: plan.address,
		authority_pda: authority.address,
		delegation_pda: delegation.address,
		subscriber_ata: subscriber_ata.address,
		treasury_ata: treasury_ata.address,
		account_map,
	}
}

fn start_mock_solana_rpc(
	account_map: std::collections::BTreeMap<String, (String, Vec<u8>)>,
	puller_pub: [u8; 32],
	subscriber: leptoskit_cloud::solana::SolanaAddress,
	mint: leptoskit_cloud::solana::SolanaAddress,
	sent_txs: Arc<Mutex<Vec<Vec<u8>>>>,
) -> Server {
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD as BASE64;
	use leptoskit_cloud::solana::*;

	let blockhash = SolanaAddress::from_bytes([8u8; 32]).to_string();
	server(move |_path, _auth, body| {
		let req: Value = serde_json::from_str(body).unwrap();
		match req["method"].as_str().unwrap() {
			"getMultipleAccounts" => {
				let keys = req["params"][0].as_array().unwrap();
				let values: Vec<Value> = keys
					.iter()
					.map(|key| match account_map.get(key.as_str().unwrap()) {
						Some((owner, data)) => {
							json!({
								"owner": owner,
								"lamports": 2_000_000,
								"executable": false,
								"data": [BASE64.encode(data), "base64"],
							})
						}
						None => Value::Null,
					})
					.collect();
				json_response(json!({ "jsonrpc": "2.0", "id": 1, "result": { "value": values } }))
			}
			"getLatestBlockhash" => json_response(json!({
				"jsonrpc": "2.0",
				"id": 1,
				"result": { "value": { "blockhash": blockhash } },
			})),
			"getSignatureStatuses" => json_response(
				json!({"jsonrpc":"2.0","id":1,"result":{"value":[{"err":null,"confirmationStatus":"finalized"}]}}),
			),
			"sendTransaction" => {
				let raw_tx = BASE64.decode(req["params"][0].as_str().unwrap()).unwrap();
				assert_eq!(raw_tx[0], 1);
				let (sig, msg) = (&raw_tx[1..65], &raw_tx[65..]);
				ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &puller_pub)
					.verify(msg, sig)
					.expect("puller Ed25519 signature verifies");
				let mut expected_tail = Vec::with_capacity(73);
				expected_tail.push(IX_TRANSFER_SUBSCRIPTION);
				expected_tail.extend_from_slice(
					&TransferData {
						amount: 12_500,
						delegator: subscriber,
						mint,
					}
					.encode(),
				);
				assert!(
					msg.ends_with(&expected_tail),
					"TransferSubscription instruction bytes must match exact clamped amount 12_500"
				);
				let tx_sig = leptoskit_db::base58::encode(sig);
				sent_txs.lock().unwrap().push(raw_tx);
				json_response(json!({ "jsonrpc": "2.0", "id": 1, "result": tx_sig }))
			}

			other => panic!("unexpected Solana RPC method: {other}"),
		}
	})
}

fn build_solana_collect_fixture() -> SolanaCollectFixture {
	let dir = private_directory();
	let (puller_path, puller_pub) = write_test_keypair(dir.path(), "puller.json", [0x33u8; 32]);
	let (rogue_path, _) = write_test_keypair(dir.path(), "rogue.json", [0x77u8; 32]);
	let puller_addr = leptoskit_cloud::solana::SolanaAddress::from_bytes(puller_pub);

	let accounts = build_mock_solana_accounts(puller_addr);

	let sent_txs = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
	let rpc_server = start_mock_solana_rpc(
		accounts.account_map,
		puller_pub,
		accounts.subscriber,
		accounts.mint,
		Arc::clone(&sent_txs),
	);

	let recorded_calls = Arc::new(Mutex::new(Vec::<Value>::new()));
	let recorded_clone = Arc::clone(&recorded_calls);
	let org_id = uuid::Uuid::now_v7();
	let rpc_url_reply = rpc_server.url.clone();
	let signed = Arc::clone(&sent_txs);

	let cloud = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer known-access");
		let parsed: Value = serde_json::from_str(body).unwrap();
		match path {
			"/rpc/solana_collectible_subscriptions" => json_response(json!([{
				"organization_id": org_id,
				"organization_slug": "acme",
				"plan_slug": "pro",
				"subscriber": accounts.subscriber.to_string(),
				"plan_pda": accounts.plan_pda.to_string(),
				"delegation_pda": accounts.delegation_pda.to_string(),
				"authority_pda": accounts.authority_pda.to_string(),
				"subscriber_ata": accounts.subscriber_ata.to_string(),
				"mint": accounts.mint.to_string(),
				"treasury": accounts.merchant.to_string(),
				"treasury_ata": accounts.treasury_ata.to_string(),
				"program_id": accounts.program_id.to_string(),
				"token_program": accounts.token_program.to_string(),
				"rpc_url": rpc_url_reply,
				"cluster": "devnet",
				"base_amount_atomic": 10_000,
				"atomic_per_minor": 10, "currency": "usd", "monthly_minor": 1000, "authorized_pullers": [puller_addr.to_string()],
				"init_id":99, "pulled_atomic": 0, "settled_atomic": 0, "settled_base_minor": 0, "period_start": accounts.period_start, "period_allowance_atomic": 20_000,
				"overage_amount_minor": 300,
				"total_due_atomic": 13_000,
				"spend_cap_minor": 5_000,
				"next_pull_at": "2026-11-30T00:00:00Z",
				"billing_period": "2026-11",
				"last_pulled_at": null,
			}])),
			"/rpc/reserve_solana_collection" => {
				assert_eq!(parsed["organization_id"], json!(org_id));
				assert!(
					parsed.get("organization").is_none(),
					"a reservation named by its slug"
				);
				json_response(json!(null))
			}
			"/rpc/reconcile_solana_collections" => json_response(json!(null)),
			"/rpc/record_solana_collection" => {
				assert_eq!(parsed["organization_id"], json!(org_id));
				assert!(
					parsed.get("organization").is_none(),
					"a collection named by its slug"
				);
				assert_eq!(parsed["billing_period"], "2026-11");
				let expected_sig = leptoskit_db::base58::encode(&signed.lock().unwrap()[0][1..65]);
				assert_eq!(parsed["tx_signature"], expected_sig);
				assert_eq!(parsed["amount_atomic"], 12_500);
				assert_eq!(parsed["overage_amount_minor"], 250);
				recorded_clone.lock().unwrap().push(parsed);
				json_response(json!({
					"organization_id": org_id,
					"organization_slug": "acme",
					"billing_period": "2026-11",
					"tx_signature": expected_sig,
					"amount_atomic": 12_500,
					"overage_amount_minor": 250,
					"recorded": true,
					"collected_at": "2026-11-30T05:00:00Z",
					"synced": true,
				}))
			}
			other => panic!("unexpected path: {other}"),
		}
	});

	let store = Store::new(dir.path(), &cloud.url);
	store.save(&session(u64::MAX)).unwrap();
	let ctx = Context {
		client: Client::new(&cloud.url, dir.path(), None).unwrap(),
		url: cloud.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};
	let rpc_url = rpc_server.url.clone();

	SolanaCollectFixture {
		_dir: dir,
		_rpc_server: rpc_server,
		_cloud: cloud,
		rpc_url,
		puller_path,
		rogue_path,
		sent_txs,
		recorded_calls,
		ctx,
	}
}

fn assert_rogue_puller_skipped(f: &SolanaCollectFixture) {
	let rogue_res = execute(
		&parsed(&[
			"operator",
			"solana",
			"collect",
			"--keypair",
			f.rogue_path.to_str().unwrap(),
			"--org",
			"acme",
		]),
		&f.ctx,
	)
	.unwrap();
	assert_eq!(rogue_res["skipped"], 1);
	assert_eq!(rogue_res["collected"], 0);
	assert_eq!(
		rogue_res["results"][0]["reason"],
		"signer_not_authorized_puller"
	);
	assert!(f.sent_txs.lock().unwrap().is_empty());
	assert!(f.recorded_calls.lock().unwrap().is_empty());
}

fn assert_dry_run_previews_clamped_pull(f: &SolanaCollectFixture) {
	let dry_args = parsed(&[
		"operator",
		"solana",
		"collect",
		"--keypair",
		f.puller_path.to_str().unwrap(),
		"--rpc",
		&f.rpc_url,
		"--org",
		"acme",
		"--dry-run",
	]);
	let dry_res = execute(&dry_args, &f.ctx).unwrap();
	assert_eq!(dry_res["dry_run"], true);
	assert_eq!(dry_res["planned"], 1);
	assert_eq!(dry_res["collected"], 0);
	assert_eq!(dry_res["results"][0]["pull_amount_atomic"], 12_500);
	assert_eq!(dry_res["results"][0]["overage_amount_minor"], 250);
	assert_eq!(dry_res["results"][0]["clamped"], true);

	assert!(f.sent_txs.lock().unwrap().is_empty());
	assert!(f.recorded_calls.lock().unwrap().is_empty());

	if let CloudCommand::Operator { command } = &dry_args.command {
		let text = operator::format_output(command, &dry_res);
		assert!(text.contains("dry-run"), "{text}");
		assert!(text.contains("amount=12500"), "{text}");
		assert!(text.contains("(clamped)"), "{text}");
	}
}

fn assert_live_collect_signs_and_records(f: &SolanaCollectFixture) {
	let live_args = parsed(&[
		"operator",
		"solana",
		"collect",
		"--keypair",
		f.puller_path.to_str().unwrap(),
		"--org",
		"acme",
	]);
	let live_res = execute(&live_args, &f.ctx).unwrap();
	assert_eq!(live_res["collected"], 1);
	assert_eq!(live_res["skipped"], 0);
	let expected = leptoskit_db::base58::encode(&f.sent_txs.lock().unwrap()[0][1..65]);
	assert_eq!(live_res["results"][0]["tx_signature"], expected);
	assert_eq!(live_res["results"][0]["pull_amount_atomic"], 12_500);
	assert_eq!(live_res["results"][0]["overage_amount_minor"], 250);

	assert_eq!(live_res["results"][0]["recorded"], true);
	assert_eq!(live_res["results"][0]["synced"], true);
	assert_eq!(f.sent_txs.lock().unwrap().len(), 1);
	assert_eq!(f.recorded_calls.lock().unwrap().len(), 1);
	let json_text = serde_json::to_string(&live_res).unwrap();
	assert!(!json_text.contains("[51,51,51"));

	if let CloudCommand::Operator { command } = &live_args.command {
		let text = operator::format_output(command, &live_res);
		assert!(text.contains("[collected] acme"), "{text}");
		assert!(text.contains(&expected), "{text}");
	}
}

#[test]
fn cloud_operator_solana_collect_verifies_clamps_signs_and_records() {
	let f = build_solana_collect_fixture();
	assert_rogue_puller_skipped(&f);
	assert_dry_run_previews_clamped_pull(&f);
	assert_live_collect_signs_and_records(&f);
}

#[test]
fn cloud_env_wake_defaults_to_environment_and_formats_output() {
	let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
	let seen_clone = Arc::clone(&seen);
	let server = server(move |path, auth, body| {
		assert_eq!(auth, "Bearer lkc_deploy_token");
		assert_eq!(path, "/rpc/wake_environment");
		let parsed: Value = serde_json::from_str(body).unwrap();
		seen_clone.lock().unwrap().push(parsed.clone());
		let env = parsed["environment"].as_str().unwrap();
		let queued = env != "staging";
		json_response(json!({ "queued": queued, "environment": env }))
	});
	let dir = private_directory();
	let ctx = Context {
		client: Client::new(
			&server.url,
			dir.path(),
			Some(Secret::new("lkc_deploy_token".into())),
		)
		.unwrap(),
		url: server.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	// Defaults to production when neither positional name nor `-e` is given.
	let prod = execute(&parsed(&["env", "wake"]), &ctx).unwrap();
	assert_eq!(prod, json!({ "queued": true, "environment": "production" }));
	assert_eq!(
		ship::wake_text(&prod),
		"Waking production: it starts again in a moment."
	);

	// Respects `-e / --environment` when positional name is omitted.
	let staging = execute(&parsed(&["env", "wake", "-e", "staging"]), &ctx).unwrap();
	assert_eq!(
		staging,
		json!({ "queued": false, "environment": "staging" })
	);
	assert_eq!(
		ship::wake_text(&staging),
		"staging isn't hibernating, so there's nothing to wake: a process asleep when idle wakes \
		 at its next request."
	);

	// Positional environment overrides `-e`.
	let preview = execute(&parsed(&["env", "wake", "preview", "-e", "staging"]), &ctx).unwrap();
	assert_eq!(preview, json!({ "queued": true, "environment": "preview" }));
	assert_eq!(
		ship::wake_text(&preview),
		"Waking preview: it starts again in a moment."
	);

	// Terminal escapes in server output are neutralized.
	let dirty = ship::wake_text(&json!({ "queued": true, "environment": "prod\u{1b}[2J" }));
	assert!(!dirty.contains('\u{1b}'), "{dirty}");

	let calls = seen.lock().unwrap();
	assert_eq!(calls.len(), 3);
	assert_eq!(calls[0]["environment"], "production");
	assert_eq!(calls[1]["environment"], "staging");
	assert_eq!(calls[2]["environment"], "preview");
}

fn tool_call_with_session(
	origin: Option<&str>,
	environment: &[(&str, &str)],
	config: &str,
	params: &Value,
) -> Value {
	let scratch = private_directory();

	if let Some(origin) = origin {
		let cloud_root = scratch.path().join("leptoskit/cloud");
		Store::new(&cloud_root, origin)
			.save(&session(u64::MAX))
			.unwrap();
	}

	let project = scratch.path().join("project");
	std::fs::create_dir(&project).unwrap();
	std::fs::write(project.join("leptoskit.toml"), config).unwrap();
	let written = scratch.path().join("answer.json");
	let mut command = std::process::Command::new(std::env::current_exe().unwrap());
	command
		.args([
			"--exact",
			CLOUD_TOOL_CALL,
			"--nocapture",
			"--test-threads=1",
		])
		.env_clear()
		.env("LEPTOSKIT_TEST_TOOL_CALL", params.to_string())
		.env("LEPTOSKIT_TEST_TOOL_ANSWER", &written)
		.env("XDG_CONFIG_HOME", scratch.path())
		.env("PATH", std::env::var_os("PATH").unwrap_or_default())
		.current_dir(&project);

	if let Some(system_root) = std::env::var_os("SystemRoot") {
		command.env("SystemRoot", system_root);
	}

	if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
		command.env("LLVM_PROFILE_FILE", profile);
	}

	for (name, value) in environment {
		command.env(name, value);
	}

	let output = command.output().unwrap();
	assert!(
		output.status.success(),
		"the tool call's process failed\nstdout:\n{}\nstderr:\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);
	serde_json::from_str(&std::fs::read_to_string(written).unwrap()).unwrap()
}

fn assert_mcp_ok_json(answer: &Value) -> Value {
	assert_eq!(answer["isError"], false, "{answer}");
	serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn cloud_mcp_tools_dispatch_wake_and_solana_billing_lifecycle() {
	let wallet = leptoskit_cloud::solana::SolanaAddress::from_bytes([0x42u8; 32]).to_string();
	let blockhash = leptoskit_cloud::solana::SolanaAddress::from_bytes([9u8; 32]).to_string();
	let fake_sig = leptoskit_db::base58::encode(&[7u8; 64]);

	let cloud = mock_solana_cloud_server(
		wallet.clone(),
		blockhash,
		"https://api.devnet.solana.com".into(),
		fake_sig.clone(),
	);
	let env = [
		("LEPTOSKIT_CLOUD_TOKEN", "lkc_agent_billing_token"),
		("LEPTOSKIT_CLOUD_URL", cloud.url.as_str()),
	];
	let cfg = "[app]\nname = \"notes\"\n";

	// 1. Billing status.
	let status = assert_mcp_ok_json(&tool_call(
		&env,
		cfg,
		&json!({ "name": "cloud_billing_status", "arguments": { "org": "acme" } }),
	));
	assert_eq!(status["plan"], "hobby");
	assert_eq!(status["solana_payments"], true);

	let rejected = tool_call(
		&env,
		cfg,
		&json!({
			"name": "cloud_billing_solana_prepare",
			"arguments": {"org":"acme", "plan":"pro", "wallet":wallet, "keypair":"unsupported"}
		}),
	);
	assert_eq!(rejected["isError"], true);
	let prepared = assert_mcp_ok_json(&tool_call(
		&env,
		cfg,
		&json!({
			"name": "cloud_billing_solana_prepare",
			"arguments": {"org":"acme", "plan":"pro", "wallet":wallet}
		}),
	));
	assert_eq!(prepared["plan_slug"], "pro");
	assert_eq!(prepared["instructions"].as_array().unwrap().len(), 1);
	assert!(prepared.get("submitted").is_none());

	// 3. Solana verify activates the org plan.
	let verified = assert_mcp_ok_json(&tool_call(
		&env,
		cfg,
		&json!({
			"name": "cloud_billing_solana_verify",
			"arguments": {
				"org": "acme",
				"plan": "pro",
				"wallet": wallet,
				"tx_signature": fake_sig,
			},
		}),
	));
	assert_eq!(verified["plan"], "pro");
	assert_eq!(verified["provider"], "solana");

	// 4. Solana cancel prepare and resume prepare return unsigned actions.
	let cancel = assert_mcp_ok_json(&tool_call(
		&env,
		cfg,
		&json!({ "name": "cloud_billing_solana_cancel_prepare", "arguments": { "org": "acme" } }),
	));
	assert_eq!(cancel["instructions"].as_array().unwrap().len(), 1);

	let resume = assert_mcp_ok_json(&tool_call(
		&env,
		cfg,
		&json!({ "name": "cloud_billing_solana_resume_prepare", "arguments": { "org": "acme" } }),
	));
	assert_eq!(resume["instructions"].as_array().unwrap().len(), 1);

	// 5. Environment wake dispatches `wake_environment`.
	let wake_server = server(|path, auth, body| {
		assert_eq!(auth, "Bearer lkc_deploy_token");
		assert_eq!(path, "/rpc/wake_environment");
		let body: Value = serde_json::from_str(body).unwrap();
		assert_eq!(
			body,
			json!({ "organization": "acme", "project": "notes", "environment": "staging" })
		);
		json_response(json!({ "queued": true, "environment": "staging" }))
	});
	let woken = assert_mcp_ok_json(&tool_call(
		&[
			("LEPTOSKIT_CLOUD_TOKEN", "lkc_deploy_token"),
			("LEPTOSKIT_CLOUD_URL", wake_server.url.as_str()),
		],
		cfg,
		&json!({
			"name": "cloud_env_wake",
			"arguments": { "org": "acme", "project": "notes", "environment": "staging" },
		}),
	));
	assert_eq!(woken, json!({ "queued": true, "environment": "staging" }));
}

#[test]
fn cloud_mcp_invite_redeem_requires_person_session_and_hides_code_on_error() {
	let valid_code = "lki_a1b2c3d4_00112233445566778899aabbccddeeff";
	let bad_code = "lki_deadbeef_ffeeddccbbaa99887766554433221100";
	let valid_expected = valid_code.to_owned();
	let bad_expected = bad_code.to_owned();

	let cloud = server(move |path, auth, body| {
		assert_eq!(path, "/rpc/redeem_cloud_invite");
		assert_eq!(auth, "Bearer known-access");
		let body: Value = serde_json::from_str(body).unwrap();
		if body["code"] == valid_expected {
			json_response(json!({
				"id": "00000000-0000-0000-0000-000000000001",
				"slug": "ada",
				"name": "Ada",
				"plan": "hobby",
				"personal": true,
				"role": "owner",
			}))
		} else {
			(
				axum::http::StatusCode::NOT_FOUND,
				format!("ServerError|invite_invalid: rejected {bad_expected}"),
			)
				.into_response()
		}
	});
	let cfg = "[app]\nname = \"notes\"\n";

	// API token is rejected client-side before calling the cloud.
	let refused = tool_call(
		&[
			("LEPTOSKIT_CLOUD_TOKEN", "lkc_ci_token"),
			("LEPTOSKIT_CLOUD_URL", cloud.url.as_str()),
		],
		cfg,
		&json!({ "name": "cloud_invite_redeem", "arguments": { "code": valid_code } }),
	);
	assert_eq!(refused["isError"], true);
	let text = refused["content"][0]["text"].as_str().unwrap();
	assert!(text.contains("lk cloud login"), "{text}");
	assert!(!text.contains(valid_code), "{text}");

	// Signed-in person session redeems the invite cleanly.
	let admitted = assert_mcp_ok_json(&tool_call_with_session(
		Some(&cloud.url),
		&[("LEPTOSKIT_CLOUD_URL", cloud.url.as_str())],
		cfg,
		&json!({ "name": "cloud_invite_redeem", "arguments": { "code": valid_code } }),
	));
	assert_eq!(admitted["personal"], true);
	assert_eq!(admitted["slug"], "ada");

	// Rejected invite never echoes the invite code back into the tool error.
	let rejected = tool_call_with_session(
		Some(&cloud.url),
		&[("LEPTOSKIT_CLOUD_URL", cloud.url.as_str())],
		cfg,
		&json!({ "name": "cloud_invite_redeem", "arguments": { "code": bad_code } }),
	);
	assert_eq!(rejected["isError"], true);
	let err_msg = rejected["content"][0]["text"].as_str().unwrap();
	assert!(!err_msg.contains(bad_code), "{err_msg}");
}

#[test]
fn a_rename_says_where_the_old_slug_is_still_written() {
	let moved = rename_text("team", &json!({ "slug": "crew", "name": "Crew" }));
	assert_eq!(
		moved,
		"Renamed `team` to `crew` (Crew).\n\nUpdate `[cloud].organization` to `crew` in any \
		 project that names `team`, and use `--org crew` from now on: nothing answers to `team` \
		 any more, and anyone may take it. Environments you've shipped keep their addresses."
	);
	assert_eq!(
		rename_text("team", &json!({ "slug": "team", "name": "Crew" })),
		"`team` is now called Crew."
	);
}

/// A transfer changes the folder's link only when that is what moved, and
/// keeps whatever else the file says.
#[test]
fn a_transfer_takes_the_folders_link_with_it() {
	let transferred = |link: &str, arguments: &[&str]| {
		let server = server(|path, _, body| {
			let body: Value = serde_json::from_str(body).unwrap();
			json_response(match path {
				"/rpc/organizations" => json!([
					{"id": uuid::Uuid::nil(), "slug": "ana", "name": "Ana", "plan": "hobby", "role": "owner", "personal": true},
					{"id": uuid::Uuid::nil(), "slug": "acme", "name": "Acme", "plan": "hobby", "role": "owner", "personal": false},
				]),
				"/rpc/transfer_project" => json!({
					"organization": body["to"],
					"project": {
						"id": uuid::Uuid::nil(),
						"slug": body["slug"].as_str().unwrap_or("notes"),
						"name": "Notes",
						"region": "eu-central",
						"created_at": "2026-11-18T00:00:00Z",
						"role": "admin",
					},
					"revoked_tokens": 0,
					"removed_roles": 0,
				}),
				other => panic!("unexpected {other}"),
			})
		});
		let folder = tempfile::tempdir().unwrap();
		let file = folder.path().join("leptoskit.toml");
		std::fs::write(&file, link).unwrap();
		let directory = private_directory();
		let document: toml::Value = toml::from_str(link).unwrap();
		let mut context = signed_in(&server, &directory, Some(file.clone()));
		context.config = document["cloud"].clone().try_into().unwrap();
		context.url = DEFAULT_URL.to_owned();
		let args = CloudArgs {
			org: None,
			..parsed(arguments)
		};
		let said = format_human(&args, &execute(&args, &context).unwrap());
		(std::fs::read_to_string(file).unwrap(), said)
	};
	let to_acme = [
		"project",
		"transfer",
		"notes",
		"--to",
		"acme",
		"--confirm",
		"notes",
	];

	let (file, said) = transferred("[cloud] # ours\nproject = \"notes\"\n", &to_acme);
	assert_eq!(
		file,
		"[cloud] # ours\nproject = \"notes\"\norganization = \"acme\"\n"
	);
	assert_eq!(
		said,
		"`notes` is now `notes` in `acme`. What it runs keeps running, at the same \
		 addresses.\nleptoskit.toml links to it there now: commit that for everyone else."
	);

	// Back to the personal organization, which a link leaves out.
	let (file, _) = transferred(
		"[cloud]\norganization = \"acme\"\nproject = \"site\"\n",
		&[
			"project",
			"transfer",
			"site",
			"--to",
			"ana",
			"--slug",
			"notes",
			"--confirm",
			"site",
		],
	);
	assert_eq!(file, "[cloud]\nproject = \"notes\"\n");

	// Another project's link stays as it is.
	let other = "[cloud]\nproject = \"blog\"\n";
	let (file, said) = transferred(other, &to_acme);
	assert_eq!(file, other);
	assert!(
		said.ends_with(
			"Where a leptoskit.toml links to it, run `lk cloud link --org acme --project notes \
			 --force` in its folder."
		),
		"{said}"
	);
}

#[test]
fn a_rename_needs_a_slug_or_a_name() {
	use clap::Parser as _;
	let error = crate::cli::Cli::try_parse_from(["lk", "cloud", "org", "rename", "team"])
		.expect_err("nothing to change");
	assert_eq!(
		error.kind(),
		clap::error::ErrorKind::MissingRequiredArgument
	);
}

const APP_USER: &str = "00000000-0000-4000-8000-000000000001";

/// Ana, as the app's search lists her.
fn app_user() -> Value {
	json!({ "id": APP_USER, "email": "ana@acme.com", "created_at": "2026-11-18T09:00:00Z", "disabled": false, "locked": false })
}

/// The cloud's answers for `lk cloud users`, by method and path: Ana's
/// address finds her, and every other call answers `answer`.
fn users_cloud(
	expected: Vec<(&'static str, String, Option<Value>, Value)>,
) -> (Server, Arc<Mutex<usize>>) {
	let seen = Arc::new(Mutex::new(0));
	let count = Arc::clone(&seen);
	let server = cloud(move |method, uri, authorization, body| {
		// The person signed in, or an API token.
		assert!(
			["Bearer known-access", "Bearer known-api"].contains(&authorization),
			"{authorization}"
		);
		let place = uri.path_and_query().unwrap().as_str();

		if method == axum::http::Method::GET
			&& place.ends_with("/operator/accounts?q=ana%40acme.com")
		{
			return json_response(json!([app_user()]));
		}

		let mut count = count.lock().unwrap();
		let (want_method, want_place, want_body, answer) = &expected[*count];
		*count += 1;
		assert_eq!(method.as_str(), *want_method);
		assert_eq!(place, want_place);
		assert_eq!(
			(!body.is_empty()).then(|| serde_json::from_str::<Value>(body).unwrap()),
			*want_body
		);

		if answer.is_null() {
			return axum::http::StatusCode::NO_CONTENT.into_response();
		}

		if let Some(error) = answer["error"].as_str() {
			let status = answer["status"].as_u64().unwrap_or(403) as u16;
			return (
				axum::http::StatusCode::from_u16(status).unwrap(),
				axum::Json(json!({ "error": error, "message": "the app's own words" })),
			)
				.into_response();
		}

		json_response(answer.clone())
	});
	(server, seen)
}

/// Runs `lk cloud --org team --project notes <arguments>` against `server`.
fn run_users(server: &Server, arguments: &[&str], api_token: bool) -> Result<(CloudArgs, Value)> {
	use clap::Parser as _;
	let directory = private_directory();
	Store::new(directory.path(), &server.url)
		.save(&session(u64::MAX))
		.unwrap();
	let mut all = vec!["lk", "cloud", "--org", "team", "--project", "notes"];
	all.extend(arguments);
	let crate::cli::Command::Cloud(args) = crate::cli::Cli::try_parse_from(all).unwrap().command
	else {
		panic!("cloud command")
	};
	let context = Context {
		client: Client::new(
			&server.url,
			directory.path(),
			api_token.then(|| Secret::new("known-api".into())),
		)
		.unwrap(),
		url: server.url.clone(),
		config: leptoskit_config::cloud::CloudConfig::default(),
		file: None,
	};

	let result = execute(&args, &context)?;
	Ok((args, result))
}

/// One users command: its name, its arguments, and the calls it makes to
/// the cloud (method, path, body, answer).
type UsersCase = (
	&'static str,
	Vec<&'static str>,
	Vec<(&'static str, String, Option<Value>, Value)>,
);

#[test]
fn cloud_users_commands_reach_the_environments_app() {
	let routes = "/api/team/notes/production/operator";
	let staging = "/api/team/notes/staging/operator";
	let overview = json!({
		"id": APP_USER,
		"created_at": "2026-11-18T09:00:00Z",
		"disabled": { "at": "2026-12-01T10:00:00Z", "reason": "spam", "until": "2027-01-31T00:00:00Z" },
		"locked_until": null,
		"operator": false,
		"emails": [
			{ "id": APP_USER, "email": "ana@acme.com", "primary": true, "verified_at": "2026-11-18T09:00:00Z", "created_at": "2026-11-18T09:00:00Z" },
			{ "id": APP_USER, "email": "ana@old.example", "primary": false, "verified_at": null, "created_at": "2026-11-19T09:00:00Z" }
		],
		"mfa": { "totp": true, "recovery_codes": 8, "passkeys": 2, "required": false, "password": false },
		"passkeys": [],
		"identities": [{ "provider": "google", "provider_name": "Google", "email": "ana@gmail.com" }],
		"wallets": [],
		"devices": [{}, {}],
		"activity": [
			{ "id": APP_USER, "kind": "account_disabled", "by_operator": true, "detail": "spam", "at": "2026-12-01T10:00:00Z", "actor_name": "LeptosKit Cloud: grace@acme.com" },
			{ "id": APP_USER, "kind": "signed_in", "at": "2026-11-30T08:15:00Z" }
		],
		"organizations": [{ "id": APP_USER, "slug": "acme", "name": "Acme", "role": "owner", "joined_at": "2026-11-18T09:00:00Z" }]
	});
	let link = json!({ "url": "https://notes.example/auth/impersonate?token=one-minute", "expires_at": "2026-12-06T10:01:00Z" });
	let cases: Vec<UsersCase> = vec![
		(
			"summary",
			vec!["users", "summary"],
			vec![(
				"GET",
				format!("{routes}/summary"),
				None,
				json!({ "accounts": 1204, "signed_up": 37, "active": 410, "days": 30, "methods": ["email", "passkey"], "providers": [{ "id": "google", "name": "Google" }], "second_step_required": false, "second_step_roles": ["owner", "admin"], "organizations": true }),
			)],
		),
		(
			"list",
			vec!["users", "list", "ana"],
			vec![(
				"GET",
				format!("{routes}/accounts?q=ana"),
				None,
				json!([app_user(), { "id": APP_USER, "email": null, "created_at": "2026-11-17T09:00:00Z", "disabled": true, "locked": false }]),
			)],
		),
		(
			"show",
			vec!["users", "show", "ana@acme.com", "-e", "staging"],
			vec![(
				"GET",
				format!("{staging}/accounts/{APP_USER}"),
				None,
				overview,
			)],
		),
		(
			"activity",
			vec!["users", "activity", APP_USER],
			vec![(
				"GET",
				format!("{routes}/accounts/{APP_USER}/activity"),
				None,
				json!([{ "id": APP_USER, "kind": "signed_in", "at": "2026-11-30T08:15:00Z", "detail": "Chrome on macOS" }]),
			)],
		),
		(
			"disable",
			vec![
				"users",
				"disable",
				APP_USER,
				"--reason",
				"spam",
				"--until",
				"2027-01-31",
			],
			vec![(
				"POST",
				format!("{routes}/accounts/{APP_USER}/disable"),
				Some(json!({ "reason": "spam", "until": "2027-01-31T00:00:00+00:00" })),
				Value::Null,
			)],
		),
		(
			"sign_out",
			vec!["users", "sign-out", "ana@acme.com"],
			vec![(
				"POST",
				format!("{routes}/accounts/{APP_USER}/sign-out"),
				None,
				Value::Null,
			)],
		),
		(
			"delete",
			vec![
				"users",
				"delete",
				"ana@acme.com",
				"--confirm",
				"ana@acme.com",
			],
			vec![(
				"POST",
				format!("{routes}/accounts/{APP_USER}/delete"),
				None,
				Value::Null,
			)],
		),
		(
			"impersonate",
			vec![
				"users",
				"impersonate",
				APP_USER,
				"--reason",
				"checking a bug",
				"--print",
			],
			vec![(
				"POST",
				format!("{routes}/accounts/{APP_USER}/impersonate"),
				Some(json!({ "reason": "checking a bug" })),
				link,
			)],
		),
	];

	for (name, arguments, calls) in cases {
		let expected = calls.len();
		let answer = calls.last().map(|call| call.3.clone()).unwrap();
		let (server, seen) = users_cloud(calls);
		let (args, result) = run_users(&server, &arguments, false).unwrap();
		assert_eq!(*seen.lock().unwrap(), expected, "{name}");
		assert_eq!(result, answer, "{name}");
		insta::assert_snapshot!(
			format!("cloud_users_output_{name}"),
			format_human(&args, &result)
		);
	}
}

#[test]
fn cloud_users_say_what_to_do_when_the_cloud_refuses() {
	let routes = "/api/team/notes/production/operator";
	let cases = [
		(
			"reauthenticate",
			"Changing an app's users needs a sign-in from the last five minutes. Run `lk cloud \
			 login --fresh`, then try again.",
		),
		(
			"not_shipped",
			"The app's own words. `lk cloud deploy`, in the app's folder, ships it.",
		),
		(
			"reason_required",
			"The app's own words. `--reason` gives it.",
		),
		("operator_refused", "The app's own words."),
	];

	for (code, said) in cases {
		let (server, _) = users_cloud(vec![(
			"POST",
			format!("{routes}/accounts/{APP_USER}/impersonate"),
			None,
			json!({ "error": code }),
		)]);
		let error = run_users(
			&server,
			&["users", "impersonate", APP_USER, "--print"],
			false,
		)
		.unwrap_err();
		assert_eq!(error.to_string(), said, "{code}");
	}

	// Nobody has the address.
	let (server, _) = users_cloud(vec![(
		"GET",
		format!("{routes}/accounts?q=bob%40acme.com"),
		None,
		json!([app_user()]),
	)]);
	let error = run_users(&server, &["users", "show", "bob@acme.com"], false).unwrap_err();
	assert_eq!(
		error.to_string(),
		"No user here has the address bob@acme.com. Check `lk cloud users list`."
	);

	// A delete wants the user again.
	let (server, _) = users_cloud(Vec::new());
	let error = run_users(
		&server,
		&["users", "delete", APP_USER, "--confirm", "someone-else"],
		false,
	)
	.unwrap_err();
	assert_eq!(
		error.to_string(),
		format!(
			"To delete the user, confirm with the same address or ID, `{APP_USER}`. `--confirm` \
			 takes it."
		)
	);

	// An API token reads, with the `users` scope, and a change is a
	// person's: it needs a recent sign-in.
	let (server, seen) = users_cloud(vec![(
		"GET",
		format!("{routes}/accounts?q="),
		None,
		json!([app_user()]),
	)]);
	run_users(&server, &["users", "list"], true).unwrap();
	assert_eq!(*seen.lock().unwrap(), 1);

	for change in [
		&["users", "disable", APP_USER, "--reason", "spam"][..],
		&["users", "delete", APP_USER, "--confirm", APP_USER],
		&[
			"users", "orgs", "set-role", "acme", APP_USER, "--role", "admin",
		],
	] {
		let error = run_users(&server, change, true).unwrap_err();
		assert_eq!(
			error.to_string(),
			"This needs `lk cloud login`. Unset LEPTOSKIT_CLOUD_TOKEN first.",
			"{change:?}"
		);
	}
}

const APP_ORGANISATION: &str = "00000000-0000-4000-8000-0000000000a1";

/// Acme, as the app's search lists it.
fn app_organisation() -> Value {
	json!({ "id": APP_ORGANISATION, "slug": "acme", "name": "Acme", "image_url": null, "members": 2, "created_at": "2026-11-18T09:00:00Z" })
}

/// Acme, as an operator sees it.
fn app_organisation_overview() -> Value {
	json!({
		"id": APP_ORGANISATION,
		"slug": "acme",
		"name": "Acme",
		"created_at": "2026-11-18T09:00:00Z",
		"members": [
			{ "account_id": APP_USER, "email": "ana@acme.com", "role": "owner", "joined_at": "2026-11-18T09:00:00Z", "you": false },
			{ "account_id": "00000000-0000-4000-8000-000000000002", "email": "bo@acme.com", "role": "member", "joined_at": "2026-11-20T09:00:00Z", "you": false }
		],
		"invitations": [
			{ "id": APP_USER, "email": "cy@acme.com", "role": "member", "expires_at": "2026-12-13T09:00:00Z", "invited_by": "ana@acme.com", "created_at": "2026-12-06T09:00:00Z" }
		],
		"domains": [
			{ "id": APP_USER, "domain": "acme.com", "enrollment": "automatic_invitation", "affiliated_at": null, "owned_at": "2026-11-19T09:00:00Z", "owned_elsewhere": false, "record": { "name": "_leptoskit.acme.com", "value": "x" }, "created_at": "2026-11-19T09:00:00Z" },
			{ "id": APP_USER, "domain": "acme.co.uk", "enrollment": "manual", "affiliated_at": null, "owned_at": null, "owned_elsewhere": false, "record": { "name": "_leptoskit.acme.co.uk", "value": "x" }, "created_at": "2026-11-19T09:00:00Z" }
		],
		"policy": { "require_sso": true, "require_second_step": false, "session_hours": 24 },
		"sso": { "id": APP_USER, "name": "Okta", "protocol": "saml", "issuer": "http://www.okta.com/x", "client_id": null, "has_secret": false, "enabled": true, "trust_idp_mfa": true, "last_test": { "tested_at": "2026-12-01T10:00:00Z", "email": "ana@acme.com", "domain_verified": true }, "created_at": "2026-11-19T09:00:00Z", "updated_at": "2026-12-01T10:00:00Z" },
		"directory": { "id": APP_USER, "token_hint": "a1b2", "token_created_at": "2026-11-20T09:00:00Z", "last_used_at": "2026-12-06T08:00:00Z", "users": 12, "active_users": 11, "created_at": "2026-11-20T09:00:00Z" },
		"setup_link": { "id": APP_USER, "token_hint": "c3d4", "email": "it@acme.com", "parts": { "domains": true, "sso": true, "directory": false }, "claimed_by": "it@acme.com", "claimed_at": "2026-12-02T09:00:00Z", "expires_at": "2027-01-01T09:00:00Z", "created_by": "ana@acme.com", "created_at": "2026-12-02T08:00:00Z" },
		"offers": { "domains": true, "sso": true, "directory": true }
	})
}

#[test]
fn cloud_users_orgs_reach_the_environments_app() {
	let routes = "/api/team/notes/production/operator";
	let org = format!("{routes}/organizations/{APP_ORGANISATION}");
	let find = || {
		(
			"GET",
			format!("{routes}/organizations?q=acme"),
			None,
			json!([app_organisation()]),
		)
	};
	let made = json!({
		"link": "https://notes.example/setup?setup=once",
		"emailed": true,
		"setup": { "id": APP_USER, "token_hint": "e5f6", "email": "it@acme.com", "parts": { "domains": true, "sso": true, "directory": true }, "claimed_by": null, "claimed_at": null, "expires_at": "2027-01-05T09:00:00Z", "created_by": null, "created_at": "2026-12-06T09:00:00Z" }
	});
	let cases: Vec<UsersCase> = vec![
		(
			"list",
			vec!["users", "orgs", "list"],
			vec![(
				"GET",
				format!("{routes}/organizations?q="),
				None,
				json!([app_organisation()]),
			)],
		),
		(
			"show",
			vec!["users", "orgs", "show", "acme"],
			vec![
				find(),
				("GET", org.clone(), None, app_organisation_overview()),
			],
		),
		(
			"set_role",
			vec![
				"users",
				"orgs",
				"set-role",
				"acme",
				"bo@acme.com",
				"--role",
				"admin",
			],
			vec![
				find(),
				("GET", org.clone(), None, app_organisation_overview()),
				(
					"POST",
					format!("{org}/members/00000000-0000-4000-8000-000000000002/role"),
					Some(json!({ "role": "admin" })),
					json!({ "account_id": "00000000-0000-4000-8000-000000000002", "email": "bo@acme.com", "role": "admin", "joined_at": "2026-11-20T09:00:00Z", "you": false }),
				),
			],
		),
		(
			"remove_member",
			vec![
				"users",
				"orgs",
				"remove-member",
				APP_ORGANISATION,
				APP_USER,
				"--confirm",
				APP_USER,
			],
			vec![(
				"POST",
				format!("{org}/members/{APP_USER}/remove"),
				None,
				Value::Null,
			)],
		),
		(
			"setup_link",
			vec![
				"users",
				"orgs",
				"setup-link",
				"acme",
				"--email",
				"it@acme.com",
			],
			vec![
				find(),
				("GET", org.clone(), None, app_organisation_overview()),
				(
					"POST",
					format!("{org}/setup-link"),
					Some(json!({
						"email": "it@acme.com",
						"parts": { "domains": true, "sso": true, "directory": true }
					})),
					made.clone(),
				),
			],
		),
		(
			"setup_link_shown",
			vec!["users", "orgs", "setup-link", APP_ORGANISATION, "--sso"],
			vec![(
				"POST",
				format!("{org}/setup-link"),
				Some(json!({ "parts": { "domains": false, "sso": true, "directory": false } })),
				json!({
					"link": "https://notes.example/setup?setup=once",
					"emailed": false,
					"setup": { "id": APP_USER, "token_hint": "e5f6", "email": null, "parts": { "domains": false, "sso": true, "directory": false }, "claimed_by": null, "claimed_at": null, "expires_at": "2027-01-05T09:00:00Z", "created_by": null, "created_at": "2026-12-06T09:00:00Z" }
				}),
			)],
		),
		(
			"revoke_setup_link",
			vec!["users", "orgs", "revoke-setup-link", "acme"],
			vec![
				find(),
				(
					"POST",
					format!("{org}/setup-link/revoke"),
					None,
					Value::Null,
				),
			],
		),
		(
			"delete",
			vec!["users", "orgs", "delete", "acme", "--confirm", "acme"],
			vec![find(), ("POST", format!("{org}/delete"), None, Value::Null)],
		),
	];

	for (name, arguments, calls) in cases {
		let expected = calls.len();
		let answer = calls.last().map(|call| call.3.clone()).unwrap();
		let (server, seen) = users_cloud(calls);
		let (args, result) = run_users(&server, &arguments, false).unwrap();
		assert_eq!(*seen.lock().unwrap(), expected, "{name}");
		assert_eq!(result, answer, "{name}");
		insta::assert_snapshot!(
			format!("cloud_users_orgs_output_{name}"),
			format_human(&args, &result)
		);
	}
}

#[test]
fn cloud_users_orgs_say_what_is_wrong() {
	let routes = "/api/team/notes/production/operator";

	// Nothing has the slug.
	let (server, _) = users_cloud(vec![(
		"GET",
		format!("{routes}/organizations?q=globex"),
		None,
		json!([app_organisation()]),
	)]);
	let error = run_users(&server, &["users", "orgs", "show", "globex"], false).unwrap_err();
	assert_eq!(
		error.to_string(),
		"No organisation here has the slug globex. Check `lk cloud users orgs list`."
	);

	// Nobody in it has the address.
	let (server, _) = users_cloud(vec![(
		"GET",
		format!("{routes}/organizations/{APP_ORGANISATION}"),
		None,
		app_organisation_overview(),
	)]);
	let error = run_users(
		&server,
		&[
			"users",
			"orgs",
			"set-role",
			APP_ORGANISATION,
			"cy@acme.com",
			"--role",
			"admin",
		],
		false,
	)
	.unwrap_err();
	assert_eq!(
		error.to_string(),
		"No member of acme has the address cy@acme.com. `lk cloud users orgs show acme` lists them."
	);

	// Removing a member and deleting want them again.
	let (server, _) = users_cloud(Vec::new());
	let error = run_users(
		&server,
		&[
			"users",
			"orgs",
			"remove-member",
			"acme",
			"bo@acme.com",
			"--confirm",
			"ana@acme.com",
		],
		false,
	)
	.unwrap_err();
	assert_eq!(
		error.to_string(),
		"Pass the member's exact address or ID with --confirm."
	);
	let error = run_users(
		&server,
		&["users", "orgs", "delete", "acme", "--confirm", "acm"],
		false,
	)
	.unwrap_err();
	assert_eq!(
		error.to_string(),
		"To delete the organisation, confirm with the same slug or ID, `acme`. `--confirm` takes \
		 it."
	);

	// An app with nothing to set up.
	let mut bare = app_organisation_overview();
	bare["offers"] = json!({ "domains": false, "sso": false, "directory": false });
	let (server, _) = users_cloud(vec![(
		"GET",
		format!("{routes}/organizations/{APP_ORGANISATION}"),
		None,
		bare,
	)]);
	let error = run_users(
		&server,
		&["users", "orgs", "setup-link", APP_ORGANISATION],
		false,
	)
	.unwrap_err();
	assert_eq!(
		error.to_string(),
		"This app has nothing a setup link sets up: no domains, single sign-on or directory sync."
	);
}

#[test]
fn a_scale_change_says_what_it_did() {
	let result = |extra: Value| {
		let mut result = json!({
			"name": "production",
			"scale": {
				"app": {"size": "s", "min": 0, "max": 1, "sleep": "when-idle"},
				"services": {"worker": {"size": "xs", "min": 2, "max": 3, "sleep": "never"}},
			},
		});

		for (key, value) in extra.as_object().unwrap() {
			result[key] = value.clone();
		}

		result
	};
	let app = "Saved production's scale: `app` at `s`, one instance, sleeping when idle.";
	for (extra, then) in [
		(
			json!({"changed": true, "shipped": true, "restarts": true}),
			"production restarts at that scale now.",
		),
		(
			json!({"changed": true, "shipped": true}),
			"production keeps its current scale until its next deployment.",
		),
		(
			json!({"changed": false, "shipped": true}),
			"That's the scale production already runs at, so nothing restarts.",
		),
		(
			json!({"changed": true, "shipped": false}),
			"It takes effect when production first ships.",
		),
		(
			json!({"changed": true, "shipped": true, "restarts": true, "suspended": "idle_hibernation"}),
			"production was hibernating: it restarts at that scale now, which wakes it.",
		),
		(
			json!({"changed": false, "shipped": true, "suspended": "idle_hibernation"}),
			"production is hibernating, and that's the scale it already had: `lk cloud env wake \
			 production --org acme` starts it.",
		),
		(
			json!({
				"changed": true,
				"shipped": true,
				"suspended": "plan_limit_exceeded",
				"still_over": [{
					"process": "worker",
					"fits": {"size": "xs", "min": 0, "max": 1, "sleep": "when-idle"},
				}],
			}),
			"production stays stopped: `worker` is still over the organization's plan limits. \
			 Change it too: \
			 `lk cloud env update production --process worker --size xs --min 0 --max 1 --sleep \
			 when-idle --org acme`.",
		),
		(
			json!({"changed": true, "shipped": true, "suspended": "plan_limit_exceeded"}),
			"Every process fits the organization's plan now, and production is still stopped: `lk \
			 cloud env wake production --org acme` starts it.",
		),
	] {
		// A saved change lasts one deployment.
		let lasts = if extra["changed"] == json!(true) {
			"\nThe next deployment keeps this scale; after that `leptoskit.toml` sets the scale \
			 again, so set it under `[cloud.environments.production]` there to keep it."
		} else {
			""
		};

		assert_eq!(
			scale_text("production", None, " --org acme", &result(extra)),
			format!("{app}\n{then}{lasts}")
		);
	}
	// A service's scale, and nothing to add when the cloud didn't say.
	assert_eq!(
		scale_text("production", Some("worker"), "", &result(json!({}))),
		"Saved production's scale: `worker` at `xs`, 2 to 3 instances.\nThe next deployment keeps \
		 this scale; after that `leptoskit.toml` sets the scale again, so set it under \
		 `[cloud.environments.production.services.worker]` there to keep it."
	);
	// The scope flags typed are the ones the text repeats.
	assert_eq!(
		scope_flags(&parsed(&["env", "update", "production"])),
		" --org team --project notes"
	);
}

/// `lk cloud status` and `lk cloud deployments` say an environment's state
/// and its deployments in the console's words: "Now running", "Stopped:",
/// a deployment that was live and was replaced "ran", and nothing empty
/// is printed as "Done.".
#[test]
#[expect(
	clippy::too_many_lines,
	reason = "table of an environment's states and the words for each"
)]
fn status_and_deployments_read_as_the_console_says() {
	let process = |name: &str, state: Value, restarts: u64| {
		json!({
			"name": name, "ready": 1, "desired": 2, "image": "registry/app@sha256:1",
			"restarts": restarts, "last_oom_kill_at": null, "state": state,
		})
	};
	let status = |extra: Value| {
		let mut status = json!({
			"environment": "production",
			"cluster": "eu-1",
			"hostname": "notes-ana.apps.example.test",
			"reported_at": "2026-12-10T00:18:42Z",
			"processes": [
				process("app", json!({"state": "ready"}), 0),
				process("worker", json!({"state": "sleeping"}), 1),
			],
		});

		for (key, value) in extra.as_object().unwrap() {
			status[key] = value.clone();
		}

		status
	};
	let mut out = String::new();
	for (name, result) in [
		(
			"never shipped",
			json!({
				"environment": "staging", "cluster": null, "hostname": null,
				"reported_at": null, "processes": [],
			}),
		),
		("running", status(json!({}))),
		(
			"a process failed",
			status(json!({"can_roll_back": true, "processes": [
				process("app", json!({"state": "ready"}), 0),
				process("worker", json!({"state": "failed", "reason": "Exited with code 1."}), 4),
			]})),
		),
		(
			"a process failed, with nothing that ran before",
			status(json!({"processes": [
				process("app", json!({"state": "failed", "reason": "Exited with code 1."}), 2),
			]})),
		),
		(
			"stopped at the cap",
			status(json!({
				"suspended": "spend_cap_reached",
				"past_the_cap": "paid_plan",
				"plan": "Hobby",
				"stopped": "`acme` has used everything the Hobby plan includes this month (December \
							2026). Nothing new ships, and its environments stay stopped until 1 \
							January or until `acme` moves to a paid plan. Their data, domains and \
							secrets are kept. You can change the plan in the console's Billing, and see \
							the usage there (or with `lk cloud usage`).",
			})),
		),
		(
			// The server says it to the caller's role: a developer is told
			// who changes the plan, and how to find them.
			"stopped at the cap, to a developer",
			status(json!({
				"suspended": "spend_cap_reached",
				"past_the_cap": "paid_plan",
				"plan": "Hobby",
				"stopped": "`acme` has used everything the Hobby plan includes this month (December \
							2026). Nothing new ships, and its environments stay stopped until 1 \
							January or until `acme` moves to a paid plan. Their data, domains and \
							secrets are kept. The owners and billing members of `acme` change the plan \
							in the console's Billing (`lk cloud org members acme` lists them).",
			})),
		),
		(
			// An admin sees the usage but doesn't change the plan.
			"stopped at the cap, to an admin",
			status(json!({
				"suspended": "spend_cap_reached",
				"past_the_cap": "paid_plan",
				"plan": "Hobby",
				"stopped": "`acme` has used everything the Hobby plan includes this month (December \
							2026). Nothing new ships, and its environments stay stopped until 1 \
							January or until `acme` moves to a paid plan. Their data, domains and \
							secrets are kept. You can see the usage in the console's Billing (or with \
							`lk cloud usage`); the owners and billing members of `acme` change the plan \
							there (`lk cloud org members acme` lists them).",
			})),
		),
		(
			// A cloud that takes no payment: its operators grant the plan,
			// and one of them is given the command that does.
			"stopped at the cap, to an operator of a cloud that takes no payment",
			status(json!({
				"suspended": "spend_cap_reached",
				"past_the_cap": "operators_grant",
				"plan": "Hobby",
				"stopped": "`acme` has used everything the Hobby plan includes this month (December \
							2026). Nothing new ships, and its environments stay stopped until 1 \
							January or until you or another operator grants `acme` another plan. \
							Their data, domains and secrets are kept. You can see the usage in the \
							console's Billing (or with `lk cloud usage`), and grant `acme` another \
							plan in the console's Operator or with `lk cloud operator plan grant \
							acme --plan <plan>`.",
			})),
		),
		(
			"over the plan",
			status(json!({
				"suspended": "plan_limit_exceeded",
				"scale_pending": true,
				"plan": "Hobby",
				"stopped": "`production` asks for more than the Hobby plan of `acme` allows: the `app` \
							process is over the plan's limits; change its scale with `lk cloud env update \
							production --size s`. It starts again once every process fits, or once `acme` \
							moves to a plan that allows this one. Its data, domains and secrets are kept",
			})),
		),
		(
			"hibernating",
			status(json!({"suspended": "idle_hibernation"})),
		),
	] {
		// Commands printed about staging name it; the rest are production.
		let environment = if result["environment"] == "staging" {
			" --environment staging"
		} else {
			""
		};

		writeln!(
			out,
			"## {name}\n{}\n",
			deploy::status_text(&result, "", environment, deploy::Offers::EVERY)
		)
		.unwrap();
	}

	let deployment = |number: u64, state: Value, source: Value, rollback_of: Value, by: Value| {
		json!({
			"id": "00000000-0000-0000-0000-000000000001",
			"project": "notes", "environment": "production",
			"number": number, "state": state, "source": source, "rollback_of": rollback_of,
			"signer": {"by": by, "via": "cli", "host": "ana-mbp"},
			"unknown": false,
			"created_at": format!("2026-12-0{number}T09:30:00Z"),
			"updated_at": "2026-12-09T09:30:00Z",
		})
	};
	let ana = json!({"kind": "person", "account": "00000000-0000-0000-0000-000000000001", "email": "ana@example.com"});
	let token = json!({
		"kind": "token", "token": "00000000-0000-0000-0000-000000000002", "name": "ci",
		"prefix": "lkc_", "created_by": "00000000-0000-0000-0000-000000000001",
	});
	let upload = json!({"kind": "upload", "archive": format!("sha256:{}", "a".repeat(64))});
	let (upload_again, ana_again) = (upload.clone(), ana.clone());
	let deployments = json!([
		deployment(
			4,
			json!({"state": "live"}),
			json!({"kind": "rollback", "deployment": "00000000-0000-0000-0000-000000000001"}),
			json!(2),
			ana.clone()
		),
		deployment(
			3,
			json!({"state": "failed", "stage": "rolling_out", "blocker": "not_ready"}),
			upload.clone(),
			Value::Null,
			token
		),
		deployment(
			2,
			json!({"state": "superseded"}),
			upload.clone(),
			Value::Null,
			ana.clone()
		),
		deployment(1, json!({"state": "superseded"}), upload, Value::Null, ana),
	]);
	writeln!(
		out,
		"## deployments\n{}\n",
		ship::deployments_text(&deployments, "", "", deploy::Offers::EVERY)
	)
	.unwrap();
	// A viewer, or anyone while it's stopped at the spend cap, isn't offered
	// a rollback the cloud would refuse them.
	writeln!(
		out,
		"## deployments, to a viewer\n{}\n",
		ship::deployments_text(
			&deployments,
			"",
			"",
			deploy::Offers {
				deploy: false,
				roll_back: false,
			}
		)
	)
	.unwrap();

	writeln!(
		out,
		"## deployments of staging, in another organisation\n{}\n",
		ship::deployments_text(
			&deployments,
			" --org acme",
			" --environment staging",
			deploy::Offers::EVERY,
		)
	)
	.unwrap();
	// One still building can be stopped, and `lk cloud cancel` says what
	// it did.
	let building = json!([
		deployment(
			5,
			json!({"state": "building"}),
			upload_again.clone(),
			Value::Null,
			ana_again.clone()
		),
		deployment(
			4,
			json!({"state": "live"}),
			upload_again.clone(),
			Value::Null,
			ana_again.clone()
		),
	]);
	writeln!(
		out,
		"## deployments, one building\n{}\n",
		ship::deployments_text(
			&building,
			"",
			" --environment staging",
			deploy::Offers::EVERY
		)
	)
	.unwrap();
	let mut cancelled = deployment(
		5,
		json!({"state": "cancelled"}),
		upload_again,
		Value::Null,
		ana_again,
	);
	cancelled["environment"] = json!("staging");
	writeln!(out, "## cancel\n{}\n", ship::cancel_text(&cancelled)).unwrap();
	writeln!(
		out,
		"## no deployments\n{}\n",
		ship::deployments_text(&json!([]), "", "", deploy::Offers::EVERY)
	)
	.unwrap();
	writeln!(
		out,
		"## no deployments, to a viewer\n{}\n",
		ship::deployments_text(
			&json!([]),
			"",
			"",
			deploy::Offers {
				deploy: false,
				roll_back: false,
			}
		)
	)
	.unwrap();

	// What `lk cloud launch` asks about, and what a deploy that failed says.
	use leptoskit_cloud::deployments::Line;
	use leptoskit_cloud::deployments::LineKind;
	use leptoskit_cloud::deployments::Stamp;
	let line = |kind: LineKind, title: &str, detail: &str, stamp: Stamp| Line {
		kind,
		title: title.to_owned(),
		detail: detail.to_owned(),
		stamp,
		stamped_at: None,
		steps: Vec::new(),
	};
	let lines = vec![
		line(
			LineKind::Server,
			"Server",
			"builds from the archive the CLI uploads · `xs` × 1 · sleeps when idle",
			Stamp::Pending,
		),
		line(
			LineKind::Migrations,
			"Migrations",
			"the app has no database",
			Stamp::Skipped,
		),
		line(
			LineKind::WebAssets,
			"Web assets",
			"built with the server",
			Stamp::Pending,
		),
	];
	let preview = |cost: leptoskit_cloud::deployments::PreviewCost| {
		leptoskit_cloud::deployments::ReleasePreview {
			environment: "production".to_owned(),
			number: 1,
			lines: lines.clone(),
			cost,
			fine_print: Vec::new(),
			hostname: "notes-ana.apps.example.test".to_owned(),
		}
	};
	let estimate = leptoskit_cloud::deployments::CostEstimate {
		currency: "usd".to_owned(),
		plan: "hobby".to_owned(),
		plan_name: "Hobby".to_owned(),
		plan_price: Some(0),
		lines: Vec::new(),
		usage: 500,
		included: 500,
		total: 0,
		assumptions: Vec::new(),
	};
	writeln!(
		out,
		"## launch plan\n{}",
		deploy::launch_plan_text(&preview(
			leptoskit_cloud::deployments::PreviewCost::Estimate(estimate)
		))
	)
	.unwrap();
	writeln!(
		out,
		"## launch plan, unpriced\n{}",
		deploy::launch_plan_text(&preview(
			leptoskit_cloud::deployments::PreviewCost::Unpriced {
				reason: "this cloud has no price catalogue".to_owned(),
			}
		))
	)
	.unwrap();
	use leptoskit_cloud::deployment::Blocker;
	use leptoskit_cloud::deployment::Stage;
	let failed = |detail: &str| vec![line(LineKind::Server, "Server", detail, Stamp::Failed)];
	for (stage, blocker, lines, environment, flags) in [
		(
			Stage::RollingOut,
			Blocker::NotReady,
			failed("the new instances weren't ready after 10 minutes"),
			"production",
			"",
		),
		(
			Stage::Building,
			Blocker::BuildFailed,
			failed("`cargo build --release -p notes_server` exited with code 101"),
			"staging",
			" --environment staging",
		),
		(
			Stage::Queued,
			Blocker::SpendCapReached,
			Vec::new(),
			"production",
			" --org acme",
		),
		(
			Stage::Queued,
			Blocker::PaymentRequired,
			Vec::new(),
			"production",
			"",
		),
		(
			Stage::Queued,
			Blocker::BuilderUnavailable,
			Vec::new(),
			"production",
			"",
		),
		(
			Stage::RollingOut,
			Blocker::SecretUnavailable,
			failed("`STRIPE_KEY` couldn't be read"),
			"production",
			"",
		),
		(
			Stage::Queued,
			Blocker::QuotaExceeded,
			failed("it asks for size `m`; the Hobby plan allows `xs` and `s`"),
			"production",
			"",
		),
	] {
		writeln!(
			out,
			"## deploy failed: {blocker}\n{}\n",
			deploy::failed_text(
				4,
				stage,
				blocker,
				&lines,
				environment,
				flags,
				&deploy::Standing {
					serving: Some(true),
					roll_back: true,
					at_cap: None,
				},
			)
		)
		.unwrap();
	}

	// The first deployment: nothing ran before it, so nothing keeps serving
	// and there's nothing to go back to.
	writeln!(
		out,
		"## first deploy failed: build_failed\n{}\n",
		deploy::failed_text(
			1,
			Stage::Building,
			Blocker::BuildFailed,
			&failed("`cargo build --release -p notes_server` exited with code 101"),
			"production",
			"",
			&deploy::Standing::default(),
		)
	)
	.unwrap();
	// A second deployment failed while the first is live but its app is
	// down: it stays in place, and with nothing replaced there's no
	// rollback.
	writeln!(
		out,
		"## second deploy failed while the app is down: not_ready\n{}\n",
		deploy::failed_text(
			2,
			Stage::RollingOut,
			Blocker::NotReady,
			&failed("the new instances never became ready"),
			"production",
			"",
			&deploy::Standing {
				serving: Some(false),
				roll_back: false,
				at_cap: None,
			},
		)
	)
	.unwrap();
	// Refused at the cap, in the console's words for the state.
	writeln!(
		out,
		"## deploy refused at the cap, as the console names it\n{}\n",
		deploy::failed_text(
			5,
			Stage::Queued,
			Blocker::SpendCapReached,
			&[],
			"production",
			"",
			&deploy::Standing {
				serving: Some(false),
				roll_back: false,
				at_cap: Some("Hobby is used up".to_owned()),
			},
		)
	)
	.unwrap();
	// A viewer reads the states without the commands they can't run.
	let viewer = deploy::Offers {
		deploy: false,
		roll_back: false,
	};
	for (name, result) in [
		(
			"never shipped, to a viewer",
			json!({
				"environment": "staging", "cluster": null, "hostname": null,
				"reported_at": null, "processes": [],
			}),
		),
		(
			"hibernating, to a viewer",
			json!({
				"environment": "production", "cluster": "eu-1",
				"hostname": "notes-ana.apps.example.test", "reported_at": "2026-12-10T00:18:42Z",
				"processes": [], "suspended": "idle_hibernation",
			}),
		),
	] {
		writeln!(
			out,
			"## {name}\n{}\n",
			deploy::status_text(&result, "", "", viewer)
		)
		.unwrap();
	}
	assert!(!out.contains("Done."));
	insta::assert_snapshot!(out);
}

/// Every `lk …` command quoted in a string, the command line's, the
/// cloud's and the console's alike, parses as it's printed: a
/// placeholder (`<NAME>`) and a format argument after a space stand for a
/// word (`1`, which a number takes too), one glued to a word
/// (`status{flags}`) or after another placeholder for flags, and a
/// command cut short with `…` is skipped.
#[test]
fn every_quoted_command_parses() {
	fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
		for entry in std::fs::read_dir(dir).unwrap().flatten() {
			let path = entry.path();

			if path.is_dir() {
				if path.file_name().is_some_and(|name| name != "snapshots") {
					sources(&path, out);
				}
			} else if path.extension().is_some_and(|extension| extension == "rs")
				&& path.file_name().is_some_and(|name| name != "tests.rs")
			{
				out.push(path);
			}
		}
	}

	let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
	let mut files = Vec::new();
	for dir in [
		"leptoskit_cli/src/cloud",
		"leptoskit_cloud/src/server",
		"leptoskit_cloud_app/src",
	] {
		sources(&crates.join(dir), &mut files);
	}

	let mut wrong = Vec::new();
	let mut seen = 0;

	for file in files {
		let source = std::fs::read_to_string(&file).unwrap();

		for literal in string_literals(&source) {
			// Each quoted run, between a backtick and the next.
			let runs: Vec<&str> = literal.split('`').collect();

			for quoted in runs.iter().take(runs.len() - 1).skip(1).step_by(2) {
				let Some(command) = quoted.strip_prefix("lk ") else {
					continue;
				};
				// `lk cloud` alone names the family of commands.
				if command.contains('…')
					|| command.contains('\n')
					|| command.contains('"')
					|| command.split_whitespace().count() < 2
				{
					continue;
				}
				seen += 1;

				if let Err(kind) = quoted_command_parses(command) {
					wrong.push(format!("{}: `lk {command}`: {kind}", file.display()));
				}
			}
		}
	}

	assert!(seen > 100, "only {seen} commands were read");
	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
	// A command the line can't take is caught.
	assert!(quoted_command_parses("cloud org set-role acme").is_err());
	assert!(quoted_command_parses("cloud org set-role <org> <account> --role <role>").is_ok());
}

/// The text of each string literal in Rust `source`, as the compiler reads
/// it (a `\` line continuation joins its lines); comments, characters and
/// lifetimes are passed over.
fn string_literals(source: &str) -> Vec<String> {
	let chars: Vec<char> = source.chars().collect();
	let mut literals = Vec::new();
	let mut at = 0;

	while at < chars.len() {
		match chars[at] {
			'/' if chars.get(at + 1) == Some(&'/') => {
				while at < chars.len() && chars[at] != '\n' {
					at += 1;
				}
			}

			'/' if chars.get(at + 1) == Some(&'*') => {
				at += 2;
				while at + 1 < chars.len() && !(chars[at] == '*' && chars[at + 1] == '/') {
					at += 1;
				}

				at += 2;
			}
			'\'' => {
				// A character (`'x'`, `'\''`), or a lifetime (`'a`).
				if chars.get(at + 1) == Some(&'\\') {
					at += 3;

					while at < chars.len() && chars[at] != '\'' {
						at += 1;
					}

					at += 1;
				} else if chars.get(at + 2) == Some(&'\'') {
					at += 3;
				} else {
					at += 1;
				}
			}

			'r' if matches!(chars.get(at + 1), Some('"' | '#'))
				&& (at == 0 || !(chars[at - 1].is_alphanumeric() || chars[at - 1] == '_')) =>
			{
				let mut hashes = 0;
				at += 1;

				while chars.get(at) == Some(&'#') {
					hashes += 1;
					at += 1;
				}

				if chars.get(at) != Some(&'"') {
					continue;
				}

				at += 1;
				let mut literal = String::new();

				while at < chars.len() {
					if chars[at] == '"'
						&& (1..=hashes).all(|offset| chars.get(at + offset) == Some(&'#'))
					{
						at += 1 + hashes;
						break;
					}
					literal.push(chars[at]);
					at += 1;
				}

				literals.push(literal);
			}
			'"' => {
				at += 1;
				let mut literal = String::new();
				while at < chars.len() && chars[at] != '"' {
					if chars[at] == '\\' {
						at += 1;

						match chars.get(at) {
							// A continued line: its indent isn't part of the text.
							Some('\n') => {
								at += chars[at + 1..]
									.iter()
									.take_while(|c| c.is_whitespace())
									.count();
							}
							Some('n') => literal.push('\n'),
							Some(&other) => literal.push(other),
							None => {}
						}
					} else {
						literal.push(chars[at]);
					}

					at += 1;
				}

				at += 1;
				literals.push(literal);
			}
			_ => at += 1,
		}
	}

	literals
}

/// Whether `lk {command}` parses, each `<placeholder>` or lone `{}` filled
/// with a word of its kind (an ID for an account, an invitation or an
/// `id`, a role for a role, a number otherwise), after a `:` too, as in
/// `--on web:<role>`; a `{}` glued to a word or after a placeholder stands
/// for flags and is left out.
fn quoted_command_parses(command: &str) -> Result<(), clap::error::ErrorKind> {
	use clap::Parser as _;
	const ID: &str = "00000000-0000-0000-0000-000000000001";
	let parses = |unnamed: &str| {
		let mut words = String::new();
		let mut after_placeholder = false;
		let mut chars = command.chars();

		while let Some(c) = chars.next() {
			match c {
				'{' | '<' => {
					let close = if c == '{' { '}' } else { '>' };
					let mut name = String::new();
					for inner in chars.by_ref() {
						if inner == close {
							break;
						}

						name.push(inner);
					}

					let alone = words.is_empty() || words.ends_with([' ', ':']);
					if alone && !(c == '{' && after_placeholder) {
						let name = name.to_ascii_lowercase();
						words.push_str(if name.contains("role") {
							"developer"
						} else if name.contains("account")
							|| name.contains("invitation")
							|| name == "id"
						{
							ID
						} else if name.is_empty() {
							unnamed
						} else {
							"1"
						});
					}

					after_placeholder = true;
				}
				' ' => words.push(' '),
				other => {
					after_placeholder = false;
					words.push(other);
				}
			}
		}

		let argv =
			std::iter::once("lk".to_owned()).chain(words.split_whitespace().map(str::to_owned));
		crate::cli::Cli::try_parse_from(argv)
			.map(|_| ())
			.or_else(|error| match error.kind() {
				clap::error::ErrorKind::DisplayHelp => Ok(()),
				_ => Err(error.kind()),
			})
	};
	parses("1").or_else(|_| parses(ID))
}

/// The command line's own failures name what was typed as the cloud's
/// refusals do: a cloud named with `--url`, the environment, and an
/// organisation, but sign-in only the cloud.
#[test]
fn the_command_line_s_own_failures_name_the_cloud_typed() {
	use clap::Parser as _;
	let crate::cli::Command::Cloud(args) = crate::cli::Cli::try_parse_from([
		"lk",
		"cloud",
		"--url",
		"https://cloud.example.com",
		"--org",
		"acme",
		"users",
		"list",
		"--environment",
		"staging",
	])
	.unwrap()
	.command
	else {
		panic!("cloud command")
	};
	let failure = anyhow::anyhow!(
		"No user here has the address sam@example.com. Check `lk cloud users list`."
	)
	.context("You're not signed in. Run `lk cloud login`.");
	let named = named_again(failure, &args);
	let lines: Vec<String> = named.chain().map(ToString::to_string).collect();
	assert_eq!(
		lines,
		[
			"You're not signed in. Run `lk cloud login --url https://cloud.example.com`.",
			"No user here has the address sam@example.com. Check `lk cloud users list --org acme \
			 --url https://cloud.example.com --environment staging`.",
		]
	);
}

#[test]
fn collection_applies_only_explicit_preferences() {
	let change = |toml: &str| collection_change(&toml::from_str(toml).unwrap());
	assert!(change("").is_err());
	let days = change("[analytics]\nretention_days = 7").unwrap();
	assert_eq!(days.retention_days, Some(7));
	assert_eq!(days.analytics, None);
	assert_eq!(days.crashes, None);

	let choices = change("[analytics]\nenabled = false\n[crashes]\nenabled = true").unwrap();
	assert_eq!(choices.analytics, Some(false));
	assert_eq!(choices.crashes, Some(true));
	assert_eq!(choices.retention_days, None);
}

#[test]
fn collection_sends_the_project_read_and_never_retries_consent_after_a_conflict() {
	let mut detail = command_cases()
		.into_iter()
		.find(|(_, operation, ..)| *operation == "project")
		.unwrap()
		.3;
	detail["collection"]["revision"] = json!(3);
	let expected = detail["project"]["id"].clone();
	let calls = Arc::new(Mutex::new(Vec::new()));
	let seen = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		seen.lock().unwrap().push(path.to_owned());

		if path == "/rpc/project" {
			return json_response(detail.clone());
		}

		let request: Value = serde_json::from_str(body).unwrap();
		assert_eq!(request["project_id"], expected);
		assert_eq!(request["revision"], 3);
		assert_eq!(request["confirm"], "notes");
		(
			axum::http::StatusCode::CONFLICT,
			"ServerError|stale_revision: reload the project",
		)
			.into_response()
	});
	let directory = private_directory();
	let mut context = signed_in(&server, &directory, None);
	context.config = toml::from_str("[analytics]\nenabled = true").unwrap();
	let command = parsed(&["project", "collection", "--confirm", "notes"]);
	let error = execute(&command, &context).unwrap_err();
	assert_eq!(
		error.downcast_ref::<transport::Rejected>().unwrap().code,
		"stale_revision"
	);
	assert_eq!(
		*calls.lock().unwrap(),
		["/rpc/project", "/rpc/set_project_collection"]
	);
}
