//! `lk cloud preview` against a test cloud.

use super::*;

/// What the cloud was asked, in order.
type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// A deployment of `environment`, in `state`.
fn deployment(environment: &str, number: u64, state: &str) -> Value {
	json!({
		"id": "00000000-0000-0000-0000-000000000003",
		"project": "notes",
		"environment": environment,
		"number": number,
		"state": { "state": state },
		"source": { "kind": "upload", "archive": format!("sha256:{}", "0".repeat(64)) },
		"rollback_of": null,
		"signer": {
			"by": {
				"kind": "token",
				"token": "00000000-0000-0000-0000-000000000004",
				"name": "previews",
				"prefix": "lkc_1234",
				"created_by": "00000000-0000-0000-0000-000000000005",
			},
			"via": "cli",
			"host": null,
		},
		"unknown": false,
		"created_at": "2026-12-24T12:00:00Z",
		"updated_at": "2026-12-24T12:00:00Z",
	})
}

fn refusal(status: axum::http::StatusCode, says: &str) -> Response {
	(status, format!("ServerError|{says}")).into_response()
}

/// The preview gets staging's secrets, the build of an earlier version stops,
/// and the answer has both addresses.
#[test]
fn a_preview_takes_the_place_of_an_earlier_version() {
	let project = tempfile::tempdir().unwrap();
	std::fs::write(
		project.path().join("leptoskit.toml"),
		"[app]\nname = \"notes\"\n",
	)
	.unwrap();
	std::fs::create_dir(project.path().join("src")).unwrap();
	std::fs::write(project.path().join("src/main.rs"), "fn main() {}\n").unwrap();

	let calls = Calls::default();
	let seen = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		let body: Value = serde_json::from_str(body).unwrap();
		seen.lock().unwrap().push((path.to_owned(), body.clone()));
		let environment = body["environment"].as_str().unwrap_or_default();

		match path {
			"/rpc/prepare_preview" => json_response(json!({
				"environment": {
					"id": "00000000-0000-0000-0000-000000000002",
					"name": "pr-42",
					"kind": "preview",
					"scale": {
						"app": { "size": "xs", "min": 0, "max": 1, "sleep": "when-idle" },
						"services": {},
					},
					"revision": 1,
					"scale_differs": false,
					"created_at": "2026-12-24T12:00:00Z",
					"updated_at": "2026-12-24T12:00:00Z",
				},
				"created": false,
				"copied": ["API_KEY"],
			})),
			"/rpc/environment_status" => json_response(json!({
				"environment": environment,
				"cluster": "eu-1",
				"hostname": format!("{environment}-notes.apps.example.test"),
				"reported_at": null,
				"processes": [],
			})),
			"/rpc/deployments" if environment == "production" => {
				json_response(json!([deployment(environment, 9, "live")]))
			}
			"/rpc/deployments" => json_response(json!([deployment(environment, 3, "building")])),
			"/rpc/cancel_deployment" => json_response(deployment(environment, 3, "cancelled")),
			// The cloud has the source already.
			"/rpc/begin_upload" => json_response(json!({ "status": "stored", "archive": {
				"digest": body["digest"],
				"size": 1,
				"verified_at": "2026-12-24T12:00:00Z",
				"expires_at": "2026-12-25T12:00:00Z",
			}})),
			"/rpc/deploy" => json_response(deployment(environment, 4, "queued")),
			// A cloud that doesn't say whether the project has a logo is
			// offered none.
			"/rpc/project" => refusal(axum::http::StatusCode::NOT_FOUND, "not_found"),
			"/rpc/deployment" => json_response(json!({
				"deployment": deployment(environment, 4, "live"),
				"lines": [],
				"fine_print": [],
				"hostname": null,
				"image": null,
				"spec": null,
				"superseded_by": null,
			})),
			"/rpc/build_logs" => {
				json_response(json!({ "lines": [], "next": null, "retention_days": 30 }))
			}
			other => panic!("unexpected {other}"),
		}
	});
	let directory = private_directory();
	let context = signed_in(
		&server,
		&directory,
		Some(project.path().join("leptoskit.toml")),
	);
	let args = parsed(&["preview", "deploy", "--pr", "42", "--from", "staging"]);
	let result = execute(&args, &context)
		.unwrap_or_else(|error| panic!("{error:#} after {:?}", calls.lock().unwrap().last()));
	assert_eq!(
		format_human(&args, &result),
		"With the change: https://pr-42-notes.apps.example.test\nBefore it: \
		 https://production-notes.apps.example.test"
	);

	let calls = calls.lock().unwrap();
	assert_eq!(calls[0].0, "/rpc/prepare_preview");
	assert_eq!(calls[0].1["name"], "pr-42");
	assert_eq!(calls[0].1["from"], "staging");
	let at = |path: &str| {
		calls
			.iter()
			.position(|(called, body)| called == path && body["environment"] == "pr-42")
			.unwrap_or_else(|| panic!("no {path}"))
	};
	assert_eq!(calls[at("/rpc/cancel_deployment")].1["number"], 3);
	assert!(at("/rpc/cancel_deployment") < at("/rpc/deploy"));
}

/// Removing waits for a release under way, and is done when the preview is
/// gone already.
#[test]
fn a_preview_is_removed_once() {
	let calls = Arc::new(Mutex::new(0));
	let count = Arc::clone(&calls);
	let server = server(move |path, _, body| {
		assert_eq!(path, "/rpc/remove_preview");
		let body: Value = serde_json::from_str(body).unwrap();
		assert_eq!(body["name"], "pr-42");
		let mut count = count.lock().unwrap();
		*count += 1;

		match *count {
			1 => refusal(
				axum::http::StatusCode::CONFLICT,
				"deployment_in_flight: deployment #4 of `pr-42` is rolling out",
			),
			2 => json_response(Value::Null),
			_ => refusal(
				axum::http::StatusCode::NOT_FOUND,
				"environment_not_found: `notes` has no environment `pr-42`",
			),
		}
	});
	let directory = private_directory();
	let context = signed_in(&server, &directory, None);
	let args = parsed(&["preview", "remove", "--pr", "42"]);
	let said = |context: &Context| format_human(&args, &execute(&args, context).unwrap());
	assert_eq!(said(&context), "The preview `pr-42` is removed.");
	assert_eq!(*calls.lock().unwrap(), 2);
	assert_eq!(said(&context), "There is no preview `pr-42`.");
}
