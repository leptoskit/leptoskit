//! The demo's notifications: the real `leptoskit_notifications` service,
//! with APNs over a push boundary that accepts every push and sends nothing
//! anywhere, and the people, topics, and attributes to seed it with.
//!
//! [`start`] runs the service on its own SQLite database, as `lk dev`
//! would run it beside an app, with its workers, so a send to a topic fans
//! out. The caller passes the token its callers present to count as the
//! app; nothing outside the process serving the routes should accept it.
//! [`seed`] fills it through the service's own app-only operations: eight
//! people with a plan and a language, three topics, and Ada's phone.
//! [`seed_sends`] adds a week of sends, some of whose rows were read.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Context as _;
use anyhow::Result;
use axum::Router;
use leptoskit_db::Db;
use leptoskit_notifications::DeviceDetails;
use leptoskit_notifications::SendSpec;
use leptoskit_notifications::SendTarget;
use leptoskit_notifications::push::ImportEndpoint;
use leptoskit_notifications::push::PushCredential;
use leptoskit_notifications::service::config;
use leptoskit_notifications::service::push;
use leptoskit_notifications::service::transport::Boundary;
use leptoskit_notifications::service::transport::PushRuntime;
use leptoskit_notifications::service::transport::WireError;
use leptoskit_notifications::service::transport::WireRequest;
use leptoskit_notifications::service::transport::WireResponse;
use leptoskit_rpc::client::AppCaller;
use leptoskit_rpc::server::APP_CALLER;
use leptoskit_rpc::server::Anonymous;
use leptoskit_rpc::server::JobsHandle;
use leptoskit_rpc::server::ServiceCallers;
use uuid::Uuid;

/// The demo's people, as the notifications service knows them: the main
/// site's two accounts, and six members who never sign in to the admin.
///
/// The service names people by the app's own ids. The demo's main site
/// makes a fresh account for Ada each run, so the service knows her by
/// this fixed id instead.
pub const PEOPLE: [(&str, Uuid); 8] = [
	("ada", person(1)),
	("grace", person(2)),
	("alan", person(3)),
	("edsger", person(4)),
	("barbara", person(5)),
	("donald", person(6)),
	("frances", person(7)),
	("john", person(8)),
];

const fn person(n: u128) -> Uuid {
	Uuid::from_u128(0x0A0A_0000_0000_7000_8000_0000_0000_0000 | n)
}

/// Ada's id in the notifications service.
#[must_use]
pub fn ada() -> Uuid {
	PEOPLE[0].1
}

/// The push boundary: every push the service makes ends here, accepted,
/// and goes nowhere. The demo has no provider credentials, and needs none.
struct Nowhere;

impl Boundary for Nowhere {
	fn post(
		&self,
		_request: WireRequest,
	) -> Pin<Box<dyn Future<Output = Result<WireResponse, WireError>> + Send + '_>> {
		Box::pin(async {
			Ok(WireResponse {
				status: 200,
				headers: Vec::new(),
				body: Vec::new(),
			})
		})
	}
}

/// An APNs signing key made for this run: the service needs one to build
/// its APNs transport, and the boundary never shows it to anyone.
fn stand_in_key() -> Result<String> {
	let document = ring::signature::EcdsaKeyPair::generate_pkcs8(
		&ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
		&ring::rand::SystemRandom::new(),
	)
	.map_err(|_| anyhow::anyhow!("couldn't make the demo's stand-in APNs key"))?;

	Ok(format!(
		"-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
		base64::Engine::encode(
			&base64::engine::general_purpose::STANDARD,
			document.as_ref()
		)
	))
}

/// The service's routes and its running workers, its database migrated,
/// its files under `data`. APNs is configured over a boundary that sends
/// nothing; FCM and Web Push are not configured. `token` is the service's
/// token for the app's own callers.
pub async fn start(data: &Path, origin: &str, token: &str) -> Result<(Router, JobsHandle)> {
	let db = Db::connect(&format!(
		"sqlite://{}?mode=rwc",
		data.join("notifications.sqlite3").display()
	))
	.await?;
	db.migrate(leptoskit_notifications::MIGRATIONS).await?;
	let config = config::PushConfig {
		apns: Some(config::ApnsConfig {
			key_p8: stand_in_key()?,
			key_id: "DEMOKEY".into(),
			team_id: "DEMOTEAM".into(),
			topic: "example.notes".into(),
			environment: config::ApnsEnvironment::Sandbox,
		}),
		fcm: None,
		web: None,
	};
	let push = push::Push {
		paused: push::Paused::default(),
		runtime: Some(Arc::new(
			PushRuntime::build_over(&config, Arc::new(Nowhere))
				.map_err(|error| anyhow::anyhow!("the demo's push runtime: {error}"))?,
		)),
	};
	let callers = ServiceCallers::new(Anonymous)
		.caller(token, APP_CALLER)
		.forwarded_identity(leptoskit_notifications::SERVICE, token);
	let (router, live) = leptoskit_notifications::service::routes_with_push(
		db.clone(),
		Some(origin),
		callers,
		push.clone(),
	);
	live.start().await?;
	let workers = leptoskit_notifications::service::workers_with_push(db, push).start();
	Ok((router, workers))
}

/// Who the service knows, through its own app-only operations at `url`,
/// signed with `token`: eight people with a plan and a language, three
/// topics, and Ada's phone, an APNs device token imported as the app's
/// server would import one it already held.
pub async fn seed(url: &str, token: &str) -> Result<()> {
	let app = AppCaller::new(leptoskit_notifications::SERVICE, url, token);
	let everyone: Vec<Uuid> = PEOPLE.iter().map(|(_, id)| *id).collect();
	let fail = |what: &'static str| {
		move |error: leptoskit_rpc::FnError| anyhow::anyhow!("{what}: {}", error.message())
	};

	for (people, plan, locale) in [
		(&everyone[..3], "pro", "en-GB"),
		(&everyone[3..6], "free", "en-US"),
		(&everyone[6..], "free", "fr-FR"),
	] {
		app.call(leptoskit_notifications::SetPersonAttributes {
			persons: people.to_vec(),
			set: [
				("plan".to_owned(), plan.to_owned()),
				("locale".to_owned(), locale.to_owned()),
			]
			.into(),
			remove: Vec::new(),
		})
		.await
		.map_err(fail("setting attributes"))?;
	}

	for (topic, people) in [
		("news.product", &everyone[..]),
		("news.events", &everyone[2..5]),
		("billing", &everyone[..3]),
	] {
		app.call(leptoskit_notifications::SubscribeToTopic {
			topic: topic.into(),
			persons: people.to_vec(),
		})
		.await
		.map_err(fail("subscribing to topics"))?;
	}

	app.call(leptoskit_notifications::push::ImportPushEndpoints {
		endpoints: vec![ImportEndpoint {
			person: ada(),
			credential: PushCredential::Apns {
				// A made-up device token: the boundary takes it, and no
				// phone has it.
				device_token: format!("{:0<64}", "ada0dead0beef"),
			},
			device: DeviceDetails::default(),
		}],
	})
	.await
	.map_err(fail("importing Ada's phone"))?;

	Ok(())
}

/// A week of sends: a welcome to the three newest members, release notes
/// to `news.product`, and a receipt for Ada, with some rows read by their
/// people. Returns how many sends it made.
pub async fn seed_sends(url: &str, token: &str) -> Result<usize> {
	let app = AppCaller::new(leptoskit_notifications::SERVICE, url, token);
	let sends = [
		(
			"demo-welcome",
			"account",
			"Welcome to Notes",
			SendTarget::Recipients(PEOPLE[5..].iter().map(|(_, id)| *id).collect()),
		),
		(
			"demo-release-notes",
			"news",
			"What's new in Notes",
			SendTarget::Topic("news.product".into()),
		),
		(
			"demo-receipt",
			"billing",
			"Your receipt",
			SendTarget::Recipients(vec![ada()]),
		),
	];

	for (key, category, title, target) in &sends {
		app.call(leptoskit_notifications::Send {
			idempotency_key: (*key).to_owned(),
			spec: SendSpec {
				category: (*category).to_owned(),
				title: (*title).to_owned(),
				body: "Sent by the admin demo.".to_owned(),
				..SendSpec::default()
			},
			target: target.clone(),
			validate_only: false,
		})
		.await
		.map_err(|error| anyhow::anyhow!("sending {key}: {}", error.message()))?;
	}

	// The topic send fans out on the workers; wait for it before reading.
	for _ in 0..100 {
		let status = app
			.call(leptoskit_notifications::SendStatus {
				idempotency_key: "demo-release-notes".to_owned(),
			})
			.await
			.map_err(|error| anyhow::anyhow!("reading the release notes: {}", error.message()))?;

		if status.state == leptoskit_notifications::SendState::Complete {
			break;
		}

		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
	}

	// Some people read what they got, in their own app, under the identity
	// the app forwards for them.
	for (_, id) in &PEOPLE[..4] {
		read_everything(url, token, *id)
			.await
			.with_context(|| format!("reading the inbox of {id}"))?;
	}

	Ok(sends.len())
}

/// Marks every row in `person`'s inbox read, as their own app would.
async fn read_everything(url: &str, token: &str, person: Uuid) -> Result<()> {
	let signed = leptoskit_rpc::server::IdentityKey::new(leptoskit_notifications::SERVICE, token)
		.context("the service's token is empty, so no identity can be forwarded")?
		.mint(
			person,
			std::time::SystemTime::now(),
			leptoskit_rpc::server::IDENTITY_LIFETIME,
		);
	let client = reqwest::Client::new();
	let call = |operation: &str, body: serde_json::Value| {
		client
			.post(format!(
				"{url}/_leptoskit/services/notifications/rpc/{operation}"
			))
			.bearer_auth(&signed)
			.header(reqwest::header::CONTENT_TYPE, "application/json")
			.body(body.to_string())
			.send()
	};
	let inbox = call("inbox", serde_json::json!({ "page": { "limit": 50 } }))
		.await?
		.error_for_status()?
		.text()
		.await?;
	let inbox: serde_json::Value = serde_json::from_str(&inbox)?;

	for item in inbox["items"].as_array().into_iter().flatten() {
		call(
			"mark_read",
			serde_json::json!({ "notification": item["id"] }),
		)
		.await?
		.error_for_status()?;
	}

	Ok(())
}
