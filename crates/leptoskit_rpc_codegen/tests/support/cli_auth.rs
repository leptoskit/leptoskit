//! Exercise the generated executable against a loopback `IdP` and HTTP RPC.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::TcpListener;
use std::net::TcpStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use leptoskit_rpc_codegen::ApiKind;
use leptoskit_rpc_codegen::GenerateOptions;
use leptoskit_rpc_codegen::HttpInput;
use leptoskit_rpc_codegen::TargetLanguage;
use serde_json::Value;
use serde_json::json;

fn build(directory: &Path, origin: &str) -> PathBuf {
	let mut spec = super::spec();
	spec.servers = vec![origin.to_owned()];
	spec.functions = ["read", "write", "public"]
		.into_iter()
		.map(|name| super::api_function(name, "POST", HttpInput::Json))
		.collect();
	spec.functions[0].kind = ApiKind::Query;
	spec.functions[2].kind = ApiKind::Query;
	spec.functions[0].scopes = vec!["todos:read".to_owned()];
	spec.functions[1].scopes = vec!["todos:write".to_owned()];
	let generated = spec.generate(&GenerateOptions::new(TargetLanguage::Cli, "todos-cli"));

	for file in generated.files {
		let path = directory.join(file.path);
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, file.contents).unwrap();
	}

	let output = Command::new("cargo")
		.args(["build", "--message-format=json-render-diagnostics"])
		.current_dir(directory)
		.output()
		.unwrap();
	assert!(
		output.status.success(),
		"{}",
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8(output.stdout)
		.unwrap()
		.lines()
		.filter_map(|line| serde_json::from_str::<Value>(line).ok())
		.filter(|event| {
			event["reason"] == "compiler-artifact" && event["target"]["name"] == "todos-cli"
		})
		.find_map(|event| event["executable"].as_str().map(PathBuf::from))
		.expect("Cargo reported the todos-cli executable")
}

#[derive(Debug)]
pub(super) struct Request {
	pub method: String,
	pub path: String,
	pub auth: Option<String>,
	pub key: Option<String>,
	pub body: String,
}

pub(super) fn request(stream: &TcpStream) -> Request {
	let mut http = BufReader::new(stream);
	let mut line = String::new();
	http.read_line(&mut line).unwrap();
	let mut words = line.split_whitespace();
	let method = words.next().unwrap().to_owned();
	let path = words.next().unwrap().to_owned();
	let mut key = None;
	let mut length = 0;
	let mut auth = None;

	for line in http.by_ref().lines() {
		let line = line.unwrap();

		if line.is_empty() {
			break;
		}

		let (name, value) = line.split_once(':').unwrap();

		if name.eq_ignore_ascii_case("content-length") {
			length = value.trim().parse().unwrap();
		} else if name.eq_ignore_ascii_case("authorization") {
			auth = Some(value.trim().to_owned());
		} else if name.eq_ignore_ascii_case("idempotency-key") {
			key = Some(value.trim().to_owned());
		}
	}

	let mut body = vec![0; length];
	http.read_exact(&mut body).unwrap();
	Request {
		method,
		path,
		auth,
		key,
		body: String::from_utf8(body).unwrap(),
	}
}

fn serve(listener: &TcpListener, origin: &str) {
	let mut scope = String::new();
	let mut registrations = Vec::new();
	let mut revoked = Vec::new();

	for stream in listener.incoming() {
		let mut stream = stream.unwrap();
		let Request {
			path, auth, body, ..
		} = request(&stream);

		if auth.as_deref() == Some("Bearer private-denied") {
			let status = if path == "/api/read" { 401 } else { 403 };

			write!(
				stream,
				"HTTP/1.1 {status} Denied\r\nConnection: close\r\n\r\nprivate-denied"
			)
			.unwrap();
			continue;
		}

		let form =
			|| serde_qs::from_str::<std::collections::BTreeMap<String, String>>(&body).unwrap();

		let response = match path.as_str() {
			"/.well-known/openid-configuration" => json!({
				"registration_endpoint":format!("{origin}/register"),
				"device_authorization_endpoint":format!("{origin}/device"),
				"token_endpoint":format!("{origin}/token"),
				"revocation_endpoint":format!("{origin}/revoke"),
				"userinfo_endpoint":format!("{origin}/userinfo"),
			}),
			"/register" => {
				let client: Value = serde_json::from_str(&body).unwrap();
				assert_eq!(client["token_endpoint_auth_method"], "none");
				assert_eq!(client["response_types"], json!([]));
				assert_eq!(
					client["grant_types"],
					json!([
						"urn:ietf:params:oauth:grant-type:device_code",
						"refresh_token"
					])
				);
				assert!(client.get("client_secret").is_none());
				registrations.push(client["scope"].clone());
				json!({"client_id":"dynamic", "registration_access_token":"private-manager"})
			}
			"/device" => {
				let data = form();
				scope.clone_from(&data["scope"]);
				assert_eq!(
					data["client_id"],
					if scope == "openid" {
						"explicit"
					} else {
						"dynamic"
					}
				);
				json!({"verification_uri":format!("{origin}/approve"),"user_code":"ABCD","device_code":"private-code","expires_in":20,"interval":1})
			}

			"/token" if form()["grant_type"] == "refresh_token" => {
				assert_eq!(form()["refresh_token"], "private-refresh");
				json!({"access_token":"private-renewed","refresh_token":"private-next","expires_in":3600,"scope":scope})
			}
			"/token" => {
				assert_eq!(form()["device_code"], "private-code");
				json!({"access_token":"private-access","refresh_token":"private-refresh","scope":scope,"expires_in":if scope=="todos:read" { 1 } else { 3600 }})
			}
			"/revoke" => {
				revoked.push(form()["token"].clone());
				Value::Null
			}
			"/userinfo" => {
				assert_eq!(auth.as_deref(), Some("Bearer private-access"));
				json!({"sub":"person-7","unused":"private-claim"})
			}
			"/api/public" => {
				assert!(auth.is_none());
				Value::Null
			}
			"/api/read" => {
				assert_eq!(auth.as_deref(), Some("Bearer private-renewed"));
				Value::Null
			}
			"/api/write" => {
				assert!(matches!(
					auth.as_deref(),
					Some("Bearer private-access" | "Bearer private-automation")
				));
				Value::Null
			}
			"/stop" => break,
			_ => panic!("unexpected request {path}"),
		};

		let payload = response.to_string();
		write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}", payload.len()).unwrap();
	}

	assert_eq!(
		registrations,
		[json!("todos:read"), json!("todos:read todos:write")]
	);
	assert_eq!(revoked, ["private-next", "private-refresh"]);
}

#[test]
#[ignore = "builds a generated crate against the registry; run with --ignored"]
fn a_signing_in_cli_compiles_and_authenticates() {
	let dir = tempfile::tempdir().unwrap();
	let listener = TcpListener::bind("127.0.0.1:0").unwrap();
	let addr = listener.local_addr().unwrap();
	let origin = format!("http://{addr}");
	let binary = build(dir.path(), &origin);
	let server = std::thread::spawn(move || serve(&listener, &origin));
	let run = |args: &[&str], success: bool| {
		let mut cmd = Command::new(&binary);
		cmd.env("XDG_CONFIG_HOME", dir.path())
			.env_remove("TODOS_CLI_TOKEN")
			.env_remove("TODOS_CLI_TOKEN_ORIGIN")
			.env_remove("TODOS_CLI_CLIENT_ID");

		match args {
			["automation", rest @ ..] => {
				cmd.env("TODOS_CLI_TOKEN", "private-automation").args(rest)
			}
			["denied", rest @ ..] => cmd.env("TODOS_CLI_TOKEN", "private-denied").args(rest),
			["invalid", rest @ ..] => cmd.env("TODOS_CLI_TOKEN", "private-invalid\n").args(rest),
			_ => cmd.args(args),
		};

		let out = cmd.output().unwrap();
		let text = format!(
			"{}{}",
			String::from_utf8_lossy(&out.stdout),
			String::from_utf8_lossy(&out.stderr)
		);
		assert!(!text.contains("private-"));
		assert_eq!(out.status.success(), success, "{args:?}: {text}");
		text
	};
	assert!(run(&["read"], false).contains("--scope todos:read"));

	assert!(run(&["login", "--non-interactive"], false).contains("TODOS_CLI_TOKEN"));
	run(&["login", "--scope", "admin"], false);
	run(&["login", "--profile", "../escape"], false);
	assert!(run(&["login"], true).contains("ABCD"));
	let path = dir.path().join("todos-cli/credentials.json");
	let saved = std::fs::read_to_string(&path).unwrap();
	assert!(!saved.contains("private-manager"));
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
	}
	let mut tampered: Value = serde_json::from_str(&saved).unwrap();
	tampered["token_endpoint"] = json!("http://127.0.0.1:1/token");
	std::fs::write(&path, tampered.to_string()).unwrap();
	assert!(run(&["read"], false).contains("outside this server"));
	std::fs::write(&path, saved).unwrap();
	run(&["read"], true);
	assert!(run(&["denied", "read"], false).contains("HTTP 401"));
	assert!(run(&["denied", "write"], false).contains("HTTP 403"));
	assert!(run(&["invalid", "read"], false).contains("invalid bearer token"));
	assert!(run(&["whoami"], false).contains("--scope openid"));
	assert!(run(&["write"], false).contains("--scope todos:write"));
	assert!(run(&["permissions"], true).contains("todos:write"));
	run(&["public"], true);
	run(&["automation", "public"], true);
	run(&["automation", "write"], true);
	assert!(run(&["automation", "status"], true).contains("TODOS_CLI_TOKEN"));
	let other = "http://127.0.0.1:1";
	assert!(
		run(&["automation", "--server-url", other, "read"], false)
			.contains("TODOS_CLI_TOKEN_ORIGIN")
	);
	assert!(run(&["--server-url", other, "read"], false).contains("another server"));
	assert!(run(&["--server-url", other, "public", "--watch"], false).contains("another server"));
	assert!(run(&["--server-url", other, "logout"], false).contains("another server"));
	run(&["login", "--scope", "todos:write"], true);
	run(&["write"], true);
	run(
		&[
			"login",
			"--profile",
			"work",
			"--client-id",
			"explicit",
			"--scope",
			"openid",
		],
		true,
	);
	assert!(run(&["whoami", "--profile", "work"], true).contains("person-7"));
	assert!(run(&["read", "--watch", "--profile", "work"], false).contains("--scope todos:read"));
	run(&["logout"], true);
	assert!(!path.exists());
	assert!(run(&["status", "--profile", "work"], true).contains("device"));
	write!(
		TcpStream::connect(addr).unwrap(),
		"GET /stop HTTP/1.1\r\n\r\n"
	)
	.unwrap();
	server.join().unwrap();
}
