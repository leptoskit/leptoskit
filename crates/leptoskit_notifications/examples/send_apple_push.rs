//! Sends one push to one Apple device through a real notifications service, for
//! `setup/scripts/notifications_apple_check.sh`.
//!
//! ```text
//! send_apple_push apple --token <device token> --topic <bundle id>
//!     --environment <sandbox|production>
//!     --key-file <path> --key-id-file <path> --team-id-file <path> [--check <name>]
//! ```
//!
//! sends it through Apple and prints the status and `apns-id` Apple answers.
//! The files hold the `.p8` key, its Key ID, and the Team ID. It never prints
//! what is in them, the token it signs with the key, or the device token.
//!
//! ```text
//! send_apple_push simctl --simulator <udid> --bundle-id <bundle id> --check <name>
//! ```
//!
//! hands it to a simulator on this Mac with `xcrun simctl push` and needs no key.
//!
//! Both enroll the device and call `send_test` on a service of their own, so the
//! device receives the payload the service makes; only the last step differs.
//! The check's name, `apple` unless given, is in the title, the data, and the
//! link.

use std::collections::BTreeMap;
use std::error::Error;
use std::future::Future;
use std::io::Write as _;
use std::pin::Pin;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;

use base64::Engine as _;
use leptoskit_notifications::MIGRATIONS;
use leptoskit_notifications::SERVICE;
use leptoskit_notifications::service::config::ApnsConfig;
use leptoskit_notifications::service::config::ApnsEnvironment;
use leptoskit_notifications::service::config::PushConfig;
use leptoskit_notifications::service::push;
use leptoskit_notifications::service::transport::Boundary;
use leptoskit_notifications::service::transport::HttpBoundary;
use leptoskit_notifications::service::transport::PushRuntime;
use leptoskit_notifications::service::transport::WireError;
use leptoskit_notifications::service::transport::WireRequest;
use leptoskit_notifications::service::transport::WireResponse;
use leptoskit_rpc as rpc;
use ring::rand::SystemRandom;
use ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING;
use ring::signature::EcdsaKeyPair;
use rpc::server::Anonymous;
use rpc::server::ServiceCallers;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

/// The service's own token. The service listens on this machine only, for as
/// long as the one send takes.
const TOKEN: &str = "send-apple-push";
const PERSON: Uuid = Uuid::from_u128(1);

type Failure = Box<dyn Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
	let mut arguments = std::env::args().skip(1);
	let mode = arguments.next().unwrap_or_default();
	let mut flags = Flags::parse(arguments)?;

	let (runtime, device_token, check) = match mode.as_str() {
		"simctl" => {
			let simulator = Simulator {
				udid: flags.take("--simulator")?,
				bundle: flags.take("--bundle-id")?,
			};
			let config = PushConfig {
				apns: Some(unused_key(&simulator.bundle)?),
				..PushConfig::default()
			};

			// `simctl` names the simulator itself, so no real token is needed.
			(
				PushRuntime::build_over(&config, Arc::new(simulator))?,
				"00".repeat(32),
				flags.take("--check")?,
			)
		}
		"apple" => {
			// Read by the service's own rules, as if they were its environment.
			let config = PushConfig::from_vars(
				[
					("APNS_KEY_P8", flags.take_file("--key-file")?),
					("APNS_KEY_ID", flags.take_file("--key-id-file")?),
					("APNS_TEAM_ID", flags.take_file("--team-id-file")?),
					("APNS_TOPIC", flags.take("--topic")?),
					("APNS_ENVIRONMENT", flags.take("--environment")?),
				]
				.map(|(name, value)| (format!("LEPTOSKIT_NOTIFICATIONS_{name}"), value)),
			)?;
			let apple = Apple(HttpBoundary::new()?);

			(
				PushRuntime::build_over(&config, Arc::new(apple))?,
				flags.take("--token")?,
				flags.take("--check").unwrap_or_else(|_| "apple".to_owned()),
			)
		}
		_ => return Err("say `apple` or `simctl` first; the top of this file has both".into()),
	};

	flags.finish()?;
	send(runtime, &device_token, &check).await
}

/// The command's `--name value` pairs.
struct Flags(BTreeMap<String, String>);

impl Flags {
	fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Self, Failure> {
		let mut flags = BTreeMap::new();

		while let Some(name) = arguments.next() {
			let value = arguments
				.next()
				.ok_or_else(|| format!("{name} needs a value"))?;
			flags.insert(name, value);
		}

		Ok(Self(flags))
	}

	fn take(&mut self, name: &str) -> Result<String, Failure> {
		self.0
			.remove(name)
			.ok_or_else(|| format!("{name} is missing").into())
	}

	/// What the file a flag names holds. An error has the path, never the text.
	fn take_file(&mut self, name: &str) -> Result<String, Failure> {
		let path = self.take(name)?;

		std::fs::read_to_string(&path)
			.map_err(|error| format!("{name} {path} can't be read: {error}").into())
	}

	fn finish(self) -> Result<(), Failure> {
		match self.0.into_keys().next() {
			Some(name) => Err(format!("{name} is not one of this command's flags").into()),
			None => Ok(()),
		}
	}
}

/// Enrolls the token on a new service, sends it one push, and fails unless the
/// provider took it.
async fn send(runtime: PushRuntime, device_token: &str, check: &str) -> Result<(), Failure> {
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let callers = ServiceCallers::new(Anonymous)
		.caller(TOKEN, rpc::server::APP_CALLER)
		.forwarded_identity(SERVICE, TOKEN);
	let push = push::Push {
		runtime: Some(Arc::new(runtime)),
		paused: push::Paused::default(),
	};
	let (router, live) =
		leptoskit_notifications::service::routes_with_push(db, None, callers, push);
	live.start().await?;
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
	let service = format!(
		"http://{}{}/rpc",
		listener.local_addr()?,
		rpc::service_prefix(SERVICE)
	);
	tokio::spawn(async move { leptoskit_axum::axum::serve(listener, router).await });

	let person = rpc::server::IdentityKey::new(SERVICE, TOKEN)
		.ok_or("the service's own token signs identities")?
		.mint(
			PERSON,
			std::time::SystemTime::now(),
			rpc::server::IDENTITY_LIFETIME,
		);
	call(
		&format!("{service}/register_push_endpoint"),
		&person,
		json!({ "credential": { "apns": { "device_token": device_token } } }),
	)
	.await?;

	let outcomes = call(
		&format!("{service}/send_test"),
		TOKEN,
		json!({
			"person": PERSON,
			"spec": {
				"category": "checks",
				"title": format!("Check {check}"),
				"body": "Tap me.",
				"data": json!({ "check": check }).to_string(),
				"options": { "link": format!("/checks/{check}"), "priority": "high" },
			},
		}),
	)
	.await?;

	match &outcomes[0] {
		outcome if outcome["state"] == "accepted" => {
			println!("The push was accepted: Check {check}");

			Ok(())
		}
		outcome => Err(format!(
			"the push was {}, reason {}",
			outcome["state"], outcome["reason"]
		)
		.into()),
	}
}

/// Calls one of the service's operations.
async fn call(url: &str, token: &str, arguments: Value) -> Result<Value, Failure> {
	let response = reqwest::Client::new()
		.post(url)
		.bearer_auth(token)
		.json(&arguments)
		.send()
		.await?;
	let status = response.status();
	let body = response.text().await?;

	if !status.is_success() {
		return Err(format!("the notifications service answered {status}: {body}").into());
	}

	Ok(serde_json::from_str(&body)?)
}

/// A key made for this run, for the service to sign requests nobody checks.
fn unused_key(bundle: &str) -> Result<ApnsConfig, Failure> {
	let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
		.map_err(|_| "this machine made no signing key")?;
	let label = "PRIVATE KEY";

	Ok(ApnsConfig {
		key_p8: format!(
			"-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
			base64::engine::general_purpose::STANDARD.encode(key.as_ref())
		),
		key_id: "SIMCTL".to_owned(),
		team_id: "SIMCTL".to_owned(),
		topic: bundle.to_owned(),
		environment: ApnsEnvironment::Sandbox,
	})
}

/// The real boundary, saying what Apple answered.
struct Apple(HttpBoundary);

impl Boundary for Apple {
	fn post(
		&self,
		request: WireRequest,
	) -> Pin<Box<dyn Future<Output = Result<WireResponse, WireError>> + Send + '_>> {
		Box::pin(async move {
			let answer = self.0.post(request).await;

			match &answer {
				Ok(response) => println!("{}", answer_line(response)),
				Err(error) => println!("Apple did not answer: {error:?}"),
			}

			answer
		})
	}
}

/// Apple's answer in one line: its status, its reason when it refused, and the
/// ids its own delivery log finds the push by.
fn answer_line(response: &WireResponse) -> String {
	let mut line = format!("Apple answered {}", response.status);

	if let Some(reason) = serde_json::from_slice::<Value>(&response.body)
		.ok()
		.as_ref()
		.and_then(|body| body["reason"].as_str())
	{
		line.push(' ');
		line.push_str(reason);
	}

	for (name, value) in &response.headers {
		// The sandbox adds the unique id.
		if name == "apns-id" || name == "apns-unique-id" {
			line.push_str(", ");
			line.push_str(name);
			line.push(' ');
			line.push_str(value);
		}
	}

	line
}

/// Delivers what the service would post to Apple with `xcrun simctl push`.
struct Simulator {
	udid: String,
	bundle: String,
}

impl Simulator {
	fn push(&self, payload: &[u8]) -> std::io::Result<bool> {
		let mut simctl = Command::new("xcrun")
			.args(["simctl", "push", &self.udid, &self.bundle, "-"])
			.stdin(Stdio::piped())
			.spawn()?;

		if let Some(mut stdin) = simctl.stdin.take() {
			stdin.write_all(payload)?;
		}

		Ok(simctl.wait()?.success())
	}
}

impl Boundary for Simulator {
	fn post(
		&self,
		request: WireRequest,
	) -> Pin<Box<dyn Future<Output = Result<WireResponse, WireError>> + Send + '_>> {
		// The send is all this process does, so waiting here blocks nothing.
		let pushed = self.push(&request.body);

		Box::pin(async move {
			match pushed {
				Ok(true) => Ok(WireResponse {
					status: 200,
					headers: Vec::new(),
					body: Vec::new(),
				}),
				Ok(false) => Err(WireError::Unreachable),
				Err(error) => {
					eprintln!("xcrun simctl push did not run: {error}");
					Err(WireError::Unreachable)
				}
			}
		})
	}
}
