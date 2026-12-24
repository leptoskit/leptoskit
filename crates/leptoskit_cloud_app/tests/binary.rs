//! `leptoskit-cloud-control`, run as a process: what it refuses, and what it
//! serves once its database is migrated.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_relay::client;
use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncBufReadExt as _;
use tokio::io::BufReader;
use tokio::process::Child;
use tokio::process::Command;

const BINARY: &str = env!("CARGO_BIN_EXE_leptoskit-cloud-control");
const KEYS: &str = "k1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const SMTP_PASSWORD: &str = "hunter2";
const S3_SECRET: &str = "wJalrXUtnFEMI-hunter3";
/// The address `LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL` names.
const BOOTSTRAP_OPERATOR: &str = "ops@example.com";
/// A price catalogue with one plan, the one every organisation starts on.
const CATALOGUE: &str = r#"{
	"currency": "usd",
	"plans": [
		{
			"id": "hobby", "name": "Hobby", "monthly": 0,
			"allowances": { "build_minutes_linux": 2 },
			"limits": { "organizations": 2, "projects": 1, "custom_domains": 0 }
		}
	],
	"meters": { "build_minutes_linux": { "minor": 10 } }
}"#;

/// The binary with only `vars` in its environment.
fn control(vars: &[(&str, &str)], args: &[&str]) -> Command {
	let mut command = Command::new(BINARY);
	command
		.env_clear()
		.envs(vars.iter().copied())
		.args(args)
		.kill_on_drop(true);
	command
}

/// A production environment over the SQLite file at `path`, listening on a
/// port of the system's choosing, with a price catalogue at `catalogue`.
fn production(path: &Path, catalogue: &Path) -> Vec<(&'static str, String)> {
	vec![
		(
			"LEPTOSKIT_CLOUD_DATABASE_URL",
			format!("sqlite://{}", path.display()),
		),
		(
			"LEPTOSKIT_CLOUD_ORIGIN",
			"https://cloud.example.com".to_owned(),
		),
		("LEPTOSKIT_CLOUD_AUTH_KEYS", KEYS.to_owned()),
		(
			"LEPTOSKIT_CLOUD_VAULT_KEYS",
			"v1:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA".to_owned(),
		),
		(
			"LEPTOSKIT_CLOUD_SMTP_URL",
			format!("smtp://cloud:{SMTP_PASSWORD}@127.0.0.1:2525"),
		),
		(
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"Cloud <cloud@example.com>".to_owned(),
		),
		("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0".to_owned()),
		("LEPTOSKIT_CLOUD_APPS_DOMAIN", "apps.example.com".to_owned()),
		(
			"LEPTOSKIT_CLOUD_REGISTRY",
			"registry.example.com/leptoskit".to_owned(),
		),
		(
			"LEPTOSKIT_CLOUD_PRICE_CATALOGUE",
			catalogue.display().to_string(),
		),
		// Never contacted: nothing in these tests uploads, and nothing expires.
		(
			"LEPTOSKIT_CLOUD_S3_ENDPOINT",
			"https://s3.example.com".to_owned(),
		),
		("LEPTOSKIT_CLOUD_S3_SOURCES_BUCKET", "sources".to_owned()),
		("LEPTOSKIT_CLOUD_S3_LOGS_BUCKET", "logs".to_owned()),
		("LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID", "AKIDEXAMPLE".to_owned()),
		("LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY", S3_SECRET.to_owned()),
	]
}

fn borrowed<'a>(vars: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
	vars.iter()
		.map(|(name, value)| (*name, value.as_str()))
		.collect()
}

/// Runs to completion: whether it succeeded, and its stdout and stderr.
async fn finish(mut command: Command) -> (bool, String, String) {
	let output = tokio::time::timeout(Duration::from_secs(120), command.output())
		.await
		.expect("finished in time")
		.expect("ran");
	(
		output.status.success(),
		String::from_utf8_lossy(&output.stdout).into_owned(),
		String::from_utf8_lossy(&output.stderr).into_owned(),
	)
}

/// A running server, and the origin it answers on.
struct Running {
	_child: Child,
	origin: String,
}

/// Starts `serve` and waits for it to say where it listens.
async fn start(mut command: Command) -> Running {
	command.stdout(Stdio::piped()).stderr(Stdio::inherit());
	let mut child = command.spawn().expect("started");
	let stdout = child.stdout.take().expect("stdout");
	let mut lines = BufReader::new(stdout).lines();
	let line = tokio::time::timeout(Duration::from_secs(120), lines.next_line())
		.await
		.expect("announced in time")
		.expect("read stdout")
		.expect("a line");
	let address = line
		.strip_prefix("listening on ")
		.and_then(|rest| rest.split(' ').next())
		.unwrap_or_else(|| panic!("an address in {line:?}"))
		.to_owned();
	tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
	Running {
		_child: child,
		origin: format!("http://{address}"),
	}
}

/// Someone signed in to a server that runs with `--dev`.
struct Person<'a> {
	server: &'a Running,
	client: reqwest::Client,
	cookie: String,
}

async fn sign_in(server: &Running) -> Person<'_> {
	let client = reqwest::Client::builder()
		.no_proxy()
		.build()
		.expect("client");
	let signed_in = client
		.post(format!("{}/auth/dev/sign-in", server.origin))
		.header("origin", &server.origin)
		.json(&json!({ "email": "ana@example.com" }))
		.send()
		.await
		.expect("dev sign-in");
	assert!(signed_in.status().is_success(), "{}", signed_in.status());
	let cookie = signed_in
		.headers()
		.get("set-cookie")
		.expect("a session")
		.to_str()
		.expect("text")
		.split(';')
		.next()
		.expect("a cookie")
		.to_owned();
	Person {
		server,
		client,
		cookie,
	}
}

impl Person<'_> {
	/// Calls an operation that takes no input.
	async fn call(&self, operation: &str) -> Value {
		self.client
			.post(format!("{}/rpc/{operation}", self.server.origin))
			.header("origin", &self.server.origin)
			.header("cookie", &self.cookie)
			.json(&json!({}))
			.send()
			.await
			.expect(operation)
			.json()
			.await
			.expect("JSON")
	}
}

#[tokio::test]
async fn development_serves_identity_protocol_and_readiness_routes() {
	let server = start(control(
		&[
			("LEPTOSKIT_CLOUD_DATABASE_URL", "sqlite::memory:"),
			("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0"),
			// `--dev` alone isn't the opt-in: running without a price
			// catalogue is written down, like it is for an operator.
			("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"),
		],
		&["serve", "--dev"],
	))
	.await;
	let client = reqwest::Client::builder()
		.no_proxy()
		.build()
		.expect("client");
	for path in [
		"/.well-known/openid-configuration",
		"/.well-known/oauth-authorization-server",
		"/.well-known/leptoskit-cloud",
		"/readyz",
		"/healthz",
	] {
		let response = client
			.get(format!("{}{path}", server.origin))
			.send()
			.await
			.expect("route responds");
		assert_eq!(response.status().as_u16(), 200, "{path}");
	}
	let discovery: Value = client
		.get(format!("{}/.well-known/leptoskit-cloud", server.origin))
		.send()
		.await
		.expect("cloud discovery")
		.json()
		.await
		.expect("JSON");
	let device = client
		.post(format!("{}/oauth/device_authorization", server.origin))
		.form(&[
			(
				"client_id",
				discovery["cli_client_id"].as_str().expect("client ID"),
			),
			("scope", discovery["scope"].as_str().expect("scopes")),
		])
		.send()
		.await
		.expect("device authorization");
	assert_eq!(device.status().as_u16(), 200);
	// Clusters pull apps' images from here: the protocol answers in place of
	// the console, and asks for a login.
	let images = client
		.get(format!("{}/v2/", server.origin))
		.send()
		.await
		.expect("the image protocol responds");
	assert_eq!(images.status().as_u16(), 401);
	assert_eq!(
		images.headers()["docker-distribution-api-version"],
		"registry/2.0"
	);
	// `--dev` keeps objects in a local store the control plane serves: the
	// route is reached, and refuses an address it didn't sign.
	let forged = client
		.get(format!(
			"{}/_leptoskit/storage/sources/forged/archive?expires=0&sig=00",
			server.origin
		))
		.send()
		.await
		.expect("local storage responds");
	assert_eq!(forged.status().as_u16(), 403);
	let body = forged.text().await.expect("body");
	assert!(body.starts_with("signature_mismatch"), "{body}");
}

#[tokio::test]
async fn development_listens_on_this_machine_only() {
	let (ok, _, stderr) = finish(control(
		&[
			("LEPTOSKIT_CLOUD_DATABASE_URL", "sqlite::memory:"),
			("LEPTOSKIT_CLOUD_BIND", "0.0.0.0:8080"),
			("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"),
		],
		&["serve", "--dev"],
	))
	.await;
	assert!(!ok);
	assert!(stderr.contains("loopback"), "{stderr}");
}

#[tokio::test]
async fn serving_without_keys_is_refused_without_repeating_secrets() {
	let directory = tempfile::tempdir().expect("a directory");
	let catalogue = directory.path().join("catalogue.json");
	std::fs::write(&catalogue, CATALOGUE).expect("a catalogue file");
	let vars: Vec<_> = production(&directory.path().join("cloud.db"), &catalogue)
		.into_iter()
		.filter(|(name, _)| *name != "LEPTOSKIT_CLOUD_AUTH_KEYS")
		.collect();
	let (ok, stdout, stderr) = finish(control(&borrowed(&vars), &["serve"])).await;
	assert!(!ok);
	assert!(stderr.contains("set LEPTOSKIT_CLOUD_AUTH_KEYS"), "{stderr}");
	assert!(!stderr.contains(SMTP_PASSWORD) && !stdout.contains(SMTP_PASSWORD));
	assert!(!stderr.contains(S3_SECRET) && !stdout.contains(S3_SECRET));

	let mut vars = vars;
	vars.push((
		"LEPTOSKIT_CLOUD_AUTH_KEYS",
		"k1:secretish-but-wrong".to_owned(),
	));
	let (ok, _, stderr) = finish(control(&borrowed(&vars), &["serve"])).await;
	assert!(!ok);
	assert!(
		stderr.contains("LEPTOSKIT_CLOUD_AUTH_KEYS is invalid"),
		"{stderr}"
	);
	assert!(!stderr.contains("secretish"), "{stderr}");
}

/// A control plane with no price catalogue refuses to start: nothing would
/// cap or limit an organisation. Only `--dev`, with `--dev`'s own opt-in
/// written, runs without one.
#[tokio::test]
async fn serving_without_a_price_catalogue_is_refused_unless_the_opt_in_says_so() {
	let directory = tempfile::tempdir().expect("a directory");
	let vars: Vec<_> = production(
		&directory.path().join("cloud.db"),
		&directory.path().join("catalogue.json"),
	)
	.into_iter()
	.filter(|(name, _)| *name != "LEPTOSKIT_CLOUD_PRICE_CATALOGUE")
	.collect();
	let vars = borrowed(&vars);

	// The database is ready to serve: the catalogue is checked last, after
	// everything the refusal would otherwise be about.
	let (ok, _, stderr) = finish(control(&vars, &["migrate"])).await;
	assert!(ok, "{stderr}");

	// Outside `--dev` there is no opt-in at all, and the refusal says what
	// to give the control plane instead.
	let (ok, _, stderr) = finish(control(&vars, &["serve"])).await;
	assert!(!ok);
	assert!(stderr.contains("no price catalogue"), "{stderr}");

	// The opt-in itself is `--dev` only.
	let mut outside = vars.clone();
	outside.push(("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"));
	let (ok, _, stderr) = finish(control(&outside, &["serve"])).await;
	assert!(!ok);
	assert!(stderr.contains("--dev"), "{stderr}");

	// `--dev` is reached at this machine only, so the dev runs drop the
	// machine's origin: the missing catalogue is then what's wrong.
	let dev_vars: Vec<_> = vars
		.iter()
		.copied()
		.filter(|(name, _)| *name != "LEPTOSKIT_CLOUD_ORIGIN")
		.collect();

	// `--dev` without the written opt-in is refused the same way...
	let (ok, _, stderr) = finish(control(&dev_vars, &["serve", "--dev"])).await;
	assert!(!ok);
	assert!(stderr.contains("no price catalogue"), "{stderr}");

	// ...and with it, the control plane starts and serves.
	let mut dev = dev_vars.clone();
	dev.push(("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"));
	let server = start(control(&dev, &["serve", "--dev"])).await;
	let client = reqwest::Client::new();
	let ready = client
		.get(format!("{}/readyz", server.origin))
		.send()
		.await
		.expect("/readyz");
	assert_eq!(ready.status().as_u16(), 200);
}

#[tokio::test]
async fn a_migrated_database_serves_and_is_ready() {
	let directory = tempfile::tempdir().expect("a directory");
	let catalogue = directory.path().join("catalogue.json");
	std::fs::write(&catalogue, CATALOGUE).expect("a catalogue file");
	let vars = production(&directory.path().join("cloud.db"), &catalogue);
	let vars = borrowed(&vars);

	let (ok, _, stderr) = finish(control(&vars, &["serve"])).await;
	assert!(!ok, "a database that hasn't migrated isn't served");
	assert!(stderr.contains("pending migration"), "{stderr}");

	let (ok, stdout, stderr) = finish(control(&vars, &["migrate"])).await;
	assert!(ok, "{stderr}");
	assert!(stdout.contains("applied"), "{stdout}");
	let (ok, stdout, _) = finish(control(&vars, &["migrate"])).await;
	assert!(ok);
	assert!(stdout.contains("up to date"), "{stdout}");

	let server = start(control(&vars, &["serve"])).await;
	let client = reqwest::Client::new();
	let ready = client
		.get(format!("{}/readyz", server.origin))
		.send()
		.await
		.expect("/readyz");
	assert_eq!(ready.status().as_u16(), 200);
	let healthy = client
		.get(format!("{}/healthz", server.origin))
		.send()
		.await
		.expect("/healthz");
	assert_eq!(healthy.status().as_u16(), 200);
	let discovery: Value = client
		.get(format!("{}/.well-known/leptoskit-cloud", server.origin))
		.send()
		.await
		.expect("discovery")
		.json()
		.await
		.expect("JSON");
	assert_eq!(discovery["rpc"], "/rpc");
	let whoami = client
		.post(format!("{}/rpc/whoami", server.origin))
		.json(&json!({}))
		.send()
		.await
		.expect("whoami");
	assert_eq!(
		whoami.status().as_u16(),
		401,
		"anonymous callers reach nothing"
	);
}

/// The OAuth provider serves discovery, tokens and the device flow from its
/// layer, not from routes, so they answer only if every route and fallback
/// the binary serves sits inside that layer.
#[tokio::test]
async fn the_oauth_provider_answers_beside_the_probes() {
	let vars = [
		("LEPTOSKIT_CLOUD_DATABASE_URL", "sqlite::memory:"),
		("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0"),
		("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"),
	];
	let server = start(control(&vars, &["serve", "--dev"])).await;
	let client = reqwest::Client::new();
	let get = async |path: &str| {
		client
			.get(format!("{}{path}", server.origin))
			.send()
			.await
			.unwrap_or_else(|error| panic!("GET {path}: {error}"))
	};

	for path in ["/readyz", "/healthz"] {
		assert_eq!(get(path).await.status().as_u16(), 200, "{path}");
	}

	let openid = get("/.well-known/openid-configuration").await;
	assert_eq!(openid.status().as_u16(), 200, "OpenID discovery");
	let openid: Value = openid.json().await.expect("JSON");
	assert!(
		openid["device_authorization_endpoint"]
			.as_str()
			.is_some_and(|endpoint| endpoint.ends_with("/oauth/device_authorization")),
		"{openid}"
	);

	let cloud = get("/.well-known/leptoskit-cloud").await;
	assert_eq!(cloud.status().as_u16(), 200, "the CLI's discovery");
	let cloud: Value = cloud.json().await.expect("JSON");
	let client_id = cloud["cli_client_id"].as_str().expect("the CLI's client");
	let scope = cloud["scope"].as_str().expect("the CLI's scopes");

	let started = client
		.post(format!("{}/oauth/device_authorization", server.origin))
		.form(&[("client_id", client_id), ("scope", scope)])
		.send()
		.await
		.expect("device authorization");
	assert_eq!(started.status().as_u16(), 200, "the device flow");
	let started: Value = started.json().await.expect("JSON");
	assert!(started["user_code"].is_string(), "{started}");
	assert!(started["device_code"].is_string(), "{started}");

	// With the console built in, its pages answer beside them, and an
	// address nothing claims is the console's not-found page. Two segments
	// are a project's overview (`/<org>/<project>`) and three an
	// environment's, so the unclaimed address has a fourth no route names.
	#[cfg(feature = "ssr")]
	{
		assert_eq!(get("/sign-in").await.status().as_u16(), 200, "/sign-in");
		let missing =
			get("/no-such-organisation/no-such-project/no-such-environment/or-page").await;
		assert_eq!(missing.status().as_u16(), 404);
		let page = missing.text().await.expect("text");
		assert!(page.contains("<!DOCTYPE html>"), "{page}");
	}
}

#[tokio::test]
async fn operators_are_granted_on_the_command_line() {
	let directory = tempfile::tempdir().expect("a directory");
	let database = format!("sqlite://{}", directory.path().join("cloud.db").display());
	let vars = [
		("LEPTOSKIT_CLOUD_DATABASE_URL", database.as_str()),
		("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0"),
		("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"),
	];
	let server = start(control(&vars, &["serve", "--dev"])).await;
	let ana = sign_in(&server).await;
	let whoami = async || ana.call("whoami").await;
	assert_eq!(whoami().await["operator"], false);

	let (ok, _, stderr) =
		finish(control(&vars, &["operator", "grant", "nobody@example.com"])).await;
	assert!(!ok);
	assert!(stderr.contains("sign in with it first"), "{stderr}");

	let (ok, stdout, stderr) =
		finish(control(&vars, &["operator", "grant", "ana@example.com"])).await;
	assert!(ok, "{stderr}");
	assert!(stdout.contains("is an operator"), "{stdout}");
	assert_eq!(whoami().await["operator"], true);
	let (ok, stdout, _) = finish(control(&vars, &["operator", "list"])).await;
	assert!(ok);
	assert_eq!(stdout.trim(), "ana@example.com");

	let (ok, _, stderr) = finish(control(&vars, &["operator", "revoke", "ana@example.com"])).await;
	assert!(ok, "{stderr}");
	assert_eq!(whoami().await["operator"], false);
}

/// A database that has never had an operator still gets the configured one.
#[tokio::test]
async fn a_database_that_never_had_an_operator_gets_the_configured_one() {
	let directory = tempfile::tempdir().expect("a directory");
	let database = format!("sqlite://{}", directory.path().join("cloud.db").display());
	let vars = [
		("LEPTOSKIT_CLOUD_DATABASE_URL", database.as_str()),
		(
			"LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL",
			BOOTSTRAP_OPERATOR,
		),
	];

	let (ok, stdout, stderr) = finish(control(&vars, &["migrate"])).await;
	assert!(ok, "{stderr}");
	assert!(
		stdout.contains(&format!("bootstrapped operator {BOOTSTRAP_OPERATOR}")),
		"{stdout}"
	);
	let (ok, stdout, stderr) = finish(control(&vars, &["operator", "list"])).await;
	assert!(ok, "{stderr}");
	assert_eq!(stdout.trim(), BOOTSTRAP_OPERATOR);
}

/// The configured address is made an operator once per database: a revoked
/// one stays revoked at the next start, with the variable still set.
#[tokio::test]
async fn a_revoked_bootstrap_operator_is_not_promoted_again() {
	let directory = tempfile::tempdir().expect("a directory");
	let database = format!("sqlite://{}", directory.path().join("cloud.db").display());
	let vars = [
		("LEPTOSKIT_CLOUD_DATABASE_URL", database.as_str()),
		(
			"LEPTOSKIT_CLOUD_BOOTSTRAP_OPERATOR_EMAIL",
			BOOTSTRAP_OPERATOR,
		),
	];

	let (ok, _, stderr) = finish(control(&vars, &["migrate"])).await;
	assert!(ok, "{stderr}");
	let (ok, stdout, stderr) =
		finish(control(&vars, &["operator", "revoke", BOOTSTRAP_OPERATOR])).await;
	assert!(ok, "{stderr}");
	assert!(stdout.contains("is no longer an operator"), "{stdout}");
	assert!(stdout.contains("no operator remains"), "{stdout}");

	// The next start.
	let (ok, _, stderr) = finish(control(&vars, &["migrate"])).await;
	assert!(ok, "{stderr}");
	let (ok, stdout, stderr) = finish(control(&vars, &["operator", "list"])).await;
	assert!(ok, "{stderr}");
	assert_eq!(
		stdout.trim(),
		"",
		"the revoked address is an operator again"
	);
}

/// Someone who is signed in shares a server of their own computer through the
/// relay, which knows nothing but the control plane's published keys.
#[tokio::test]
async fn a_signed_in_computer_gets_a_public_address() {
	// The two name each other, so the relay's port is chosen first.
	let port = std::net::TcpListener::bind("127.0.0.1:0")
		.and_then(|listener| listener.local_addr())
		.expect("a free port")
		.port();
	let relay = format!("http://relay.apps.localhost:{port}");
	let server = start(control(
		&[
			("LEPTOSKIT_CLOUD_DATABASE_URL", "sqlite::memory:"),
			("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0"),
			("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true"),
			("LEPTOSKIT_CLOUD_RELAY", &relay),
		],
		&["serve", "--dev"],
	))
	.await;
	let bind = format!("127.0.0.1:{port}");
	let running = start(control(
		&[
			("LEPTOSKIT_CLOUD_ORIGIN", server.origin.as_str()),
			("LEPTOSKIT_CLOUD_APPS_DOMAIN", "apps.localhost"),
			("LEPTOSKIT_CLOUD_RELAY", &relay),
			("LEPTOSKIT_CLOUD_BIND", &bind),
		],
		&["relay"],
	))
	.await;
	let ana = sign_in(&server).await;
	let shared = ana.call("share_review").await;
	assert_eq!(shared["relay"], *relay);

	let open = async |token: &str| {
		let pass = client::Pass {
			relay: running.origin.parse().expect("the relay's address"),
			token: client::Token::new(token),
		};
		client::open(client::Options {
			passes: Arc::new(move || {
				let pass = pass.clone();
				Box::pin(async move { Ok(pass) })
			}),
			key: leptoskit_relay::Key::fresh().expect("a key"),
			origins: vec![client::Origin {
				name: "after".to_owned(),
				address: server
					.origin
					.strip_prefix("http://")
					.and_then(|address| address.parse().ok())
					.expect("the server's address"),
			}],
		})
		.await
	};
	let refused = open("made up").await.expect_err("no ticket").to_string();
	assert!(refused.contains("isn't a ticket"), "{refused}");

	let tunnel = open(shared["ticket"].as_str().expect("a ticket"))
		.await
		.expect("let in");
	let host = tunnel
		.origin("after")
		.and_then(|origin| origin.strip_prefix("http://"))
		.expect("a public address")
		.to_owned();
	assert!(
		host.starts_with("r-") && host.ends_with(&format!("-after.apps.localhost:{port}")),
		"{host}"
	);
	let serving = tokio::spawn(tunnel.serve(|_| {}));
	let get = async |host: &str, path: &str| {
		ana.client
			.get(format!("{}{path}", running.origin))
			.header("host", host)
			.send()
			.await
			.expect("the relay answers")
	};
	// The relay says the address before it can pass requests on to it.
	let mut through = get(&host, "/.well-known/leptoskit-cloud").await;
	for _ in 0..100 {
		if through.status().as_u16() != 503 {
			break;
		}

		tokio::time::sleep(Duration::from_millis(50)).await;
		through = get(&host, "/.well-known/leptoskit-cloud").await;
	}
	assert_eq!(through.status().as_u16(), 200);
	assert!(
		through
			.text()
			.await
			.expect("text")
			.contains("cli_client_id")
	);
	// The kubelet asks by address, and gets the relay's own answer.
	assert_eq!(get(&bind, "/healthz").await.status().as_u16(), 200);
	assert_eq!(
		get(&bind, "/.well-known/leptoskit-cloud")
			.await
			.status()
			.as_u16(),
		404
	);
	serving.abort();
}
