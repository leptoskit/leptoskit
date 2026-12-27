//! The demo's notifications: the real `leptoskit_notifications` service,
//! with APNs over a push boundary that accepts every push and sends nothing
//! anywhere, and the people, topics, and attributes to seed it with.
//!
//! [`start`] runs the service on its own SQLite database, as `lk dev`
//! would run it beside an app, with its workers, so a send to a topic fans
//! out. The caller passes the token its callers present to count as the
//! app; nothing outside the process serving the routes should accept it.
//! [`seed`] fills it through the service's own app-only operations: eight
//! people with a plan, a language, and a country, seats on the pro plan and
//! a beta flag for some, three topics, and Ada's phone with its details.
//! [`seed_sends`] adds a week of sends, some of whose rows were read, and
//! [`seed_campaigns`] the admin's own campaigns: a draft, one scheduled for
//! later, one sent, and an opt-out, so every tab of the send list and the
//! Audiences page has something real on it.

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

/// Who a main-site account is in the notifications service, by the email
/// the demo's main site signs them in with: `ada@notes.example` is Ada.
/// The admin's "Test on my devices" asks this, so Ada's test reaches her
/// phone; an email the demo doesn't know is nobody here.
#[must_use]
pub fn person_of(email: Option<&str>) -> Option<Uuid> {
	let name = email?.strip_suffix("@notes.example")?;

	PEOPLE
		.iter()
		.find(|(known, _)| *known == name)
		.map(|(_, id)| *id)
}

/// What Ada's phone reports about itself, for device clauses to match.
fn ada_phone() -> DeviceDetails {
	DeviceDetails {
		locale: Some("en-GB".to_owned()),
		time_zone: Some("Europe/London".to_owned()),
		app_version: Some("2.4.1".to_owned()),
		..DeviceDetails::default()
	}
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
/// signed with `token`: eight people with a plan, a language, and a
/// country, seats on the pro plan and a beta flag for some, three topics,
/// and Ada's phone, an APNs device token imported as the app's server
/// would import one it already held, with its language, time zone, and
/// app version.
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

	// What the composer's sentence builder walks through: a country with a
	// space in it, the seats a pro team pays for, and who tries betas.
	for (index, country, seats, beta) in [
		(0, "United Kingdom", Some("40"), true),
		(1, "United States", Some("12"), false),
		(2, "United Kingdom", Some("3"), false),
		(3, "United States", None, true),
		(4, "United States", None, false),
		(5, "United States", None, false),
		(6, "France", None, false),
		(7, "France", None, false),
	] {
		let mut set =
			std::collections::BTreeMap::from([("country".to_owned(), country.to_owned())]);

		if let Some(seats) = seats {
			set.insert("seats".to_owned(), seats.to_owned());
		}

		if beta {
			set.insert("beta".to_owned(), "yes".to_owned());
		}

		app.call(leptoskit_notifications::SetPersonAttributes {
			persons: vec![everyone[index]],
			set: set.into_iter().collect(),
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
			device: ada_phone(),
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

/// Who made the demo's campaigns: Ada, the main site's admin.
const BY: &str = "ada@notes.example";

/// The admin's own campaigns, made through the service's app-only
/// operations as the admin's composer will make them: a draft to
/// `news.events`, a survey for the pro plan scheduled two days out, and an
/// announcement sent to `news.product`, which some people read. Frances
/// opts out of `news` first, so the Audiences page has a category someone
/// left and the announcement's results show her as a loss. Returns how
/// many campaigns it made.
pub async fn seed_campaigns(url: &str, token: &str) -> Result<usize> {
	use leptoskit_notifications::campaign::CampaignDraft;
	use leptoskit_notifications::campaign::CreateCampaign;
	use leptoskit_notifications::campaign::LaunchCampaign;

	let app = AppCaller::new(leptoskit_notifications::SERVICE, url, token);

	as_person(url, token, PEOPLE[6].1)?
		.call(
			"set_category_preference",
			serde_json::json!({ "category": "news", "opted_out": true }),
		)
		.await
		.context("opting Frances out of news")?;

	let two_days = std::time::Duration::from_hours(48);
	let campaigns = [
		(
			"Meetup invitations",
			"Come to the Notes meetup",
			SendTarget::Topic("news.events".into()),
			None,
			false,
		),
		(
			"Pro plan survey",
			"Tell us how Notes Pro is going",
			SendTarget::Condition("user.plan == 'pro'".into()),
			Some(leptoskit_db::now() + two_days),
			true,
		),
		(
			"Notes 2 announcement",
			"Notes 2 is here",
			SendTarget::Topic("news.product".into()),
			None,
			true,
		),
	];

	for (name, title, target, visible_at, launch) in &campaigns {
		let saved = app
			.call(CreateCampaign {
				draft: CampaignDraft {
					name: (*name).to_owned(),
					spec: SendSpec {
						category: "news".to_owned(),
						title: (*title).to_owned(),
						body: "Sent from the admin demo.".to_owned(),
						visible_at: *visible_at,
						..SendSpec::default()
					},
					target: Some(target.clone()),
					note: None,
				},
				by: BY.to_owned(),
			})
			.await
			.map_err(|error| anyhow::anyhow!("making {name}: {}", error.message()))?;

		if *launch {
			app.call(LaunchCampaign {
				id: saved.id,
				revision: saved.revision,
				by: BY.to_owned(),
				broadcast: false,
			})
			.await
			.map_err(|error| anyhow::anyhow!("launching {name}: {}", error.message()))?;
		}

		// A campaign's id is minted from the clock: a moment apart, so they
		// list in the order they were made.
		tokio::time::sleep(std::time::Duration::from_millis(5)).await;
	}

	// The announcement fans out on the workers; once it has, the first
	// three people read it.
	for _ in 0..100 {
		let page = app
			.call(leptoskit_notifications::ListSends {
				page: leptoskit_rpc::PageArgs::first(10),
				filter: leptoskit_notifications::SendFilter::all()
					.from_origin(leptoskit_notifications::SendOrigin::Campaign),
			})
			.await
			.map_err(|error| {
				anyhow::anyhow!("reading the campaigns' sends: {}", error.message())
			})?;

		if page
			.items
			.iter()
			.all(|send| send.state == leptoskit_notifications::SendState::Complete)
		{
			break;
		}

		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
	}

	for (_, id) in &PEOPLE[..3] {
		read_everything(url, token, *id)
			.await
			.with_context(|| format!("reading the inbox of {id}"))?;
	}

	Ok(campaigns.len())
}

/// Marks every row in `person`'s inbox read, as their own app would.
async fn read_everything(url: &str, token: &str, person: Uuid) -> Result<()> {
	let person = as_person(url, token, person)?;
	let inbox = person
		.call("inbox", serde_json::json!({ "page": { "limit": 50 } }))
		.await?;

	for item in inbox["items"].as_array().into_iter().flatten() {
		person
			.call(
				"mark_read",
				serde_json::json!({ "notification": item["id"] }),
			)
			.await?;
	}

	Ok(())
}

/// A caller of the service's own operations as `person`, under the
/// identity the app forwards for them, as their own app would call.
fn as_person(url: &str, token: &str, person: Uuid) -> Result<AsPerson> {
	let signed = leptoskit_rpc::server::IdentityKey::new(leptoskit_notifications::SERVICE, token)
		.context("the service's token is empty, so no identity can be forwarded")?
		.mint(
			person,
			std::time::SystemTime::now(),
			leptoskit_rpc::server::IDENTITY_LIFETIME,
		);

	Ok(AsPerson {
		url: url.to_owned(),
		signed,
		client: reqwest::Client::new(),
	})
}

/// One person's calls into the service: see [`as_person`].
struct AsPerson {
	url: String,
	signed: String,
	client: reqwest::Client,
}

impl AsPerson {
	/// Calls `operation` with `body`, and answers what it answered.
	async fn call(&self, operation: &str, body: serde_json::Value) -> Result<serde_json::Value> {
		let text = self
			.client
			.post(format!(
				"{}/_leptoskit/services/notifications/rpc/{operation}",
				self.url
			))
			.bearer_auth(&self.signed)
			.header(reqwest::header::CONTENT_TYPE, "application/json")
			.body(body.to_string())
			.send()
			.await?
			.error_for_status()?
			.text()
			.await?;

		Ok(if text.is_empty() {
			serde_json::Value::Null
		} else {
			serde_json::from_str(&text)?
		})
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_notifications::campaign::CampaignState;
	use leptoskit_notifications::campaign::Campaigns;
	use leptoskit_rpc::PageArgs;

	use super::*;

	const TOKEN: &str = "admin-demo-test-notifications-token-not-a-secret";

	/// The seed gives every tab of the admin's send list, and its
	/// Audiences page, something real: a draft, a scheduled campaign, a
	/// sent one, the server's own sends, and a category someone left.
	#[tokio::test]
	async fn the_seed_fills_every_tab_and_the_audiences() {
		let data = tempfile::tempdir().unwrap();
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = format!("http://{}", listener.local_addr().unwrap());
		let (router, _workers) = start(data.path(), &url, TOKEN).await.unwrap();
		tokio::spawn(leptoskit_axum::serve_listener(listener, router));

		seed(&url, TOKEN).await.unwrap();
		assert_eq!(seed_sends(&url, TOKEN).await.unwrap(), 3);
		assert_eq!(seed_campaigns(&url, TOKEN).await.unwrap(), 3);

		let app = AppCaller::new(leptoskit_notifications::SERVICE, &url, TOKEN);
		let campaigns = app
			.call(Campaigns {
				page: PageArgs::first(10),
				filter: leptoskit_notifications::campaign::CampaignFilter::all(),
			})
			.await
			.unwrap()
			.items;
		let now = leptoskit_db::now();
		let draft = campaigns
			.iter()
			.filter(|campaign| campaign.state == CampaignState::Draft)
			.count();
		let scheduled = campaigns
			.iter()
			.filter(|campaign| {
				campaign.state == CampaignState::Launched
					&& campaign.visible_at.is_some_and(|at| at > now)
			})
			.count();
		let sent = campaigns
			.iter()
			.filter(|campaign| {
				campaign.state == CampaignState::Launched
					&& campaign.visible_at.is_none_or(|at| at <= now)
			})
			.count();
		assert_eq!((draft, scheduled, sent), (1, 1, 1), "{campaigns:#?}");

		let server = app
			.call(leptoskit_notifications::CountSends {
				filter: leptoskit_notifications::SendFilter::all()
					.from_origin(leptoskit_notifications::SendOrigin::Server),
			})
			.await
			.unwrap();
		assert_eq!(server.count, 3);

		let categories = app
			.call(leptoskit_notifications::catalogue::Categories {
				page: PageArgs::first(10),
			})
			.await
			.unwrap()
			.items;
		let news = categories
			.iter()
			.find(|category| category.category == "news")
			.unwrap();
		assert_eq!(news.opted_out.count, 1);
	}

	/// The admin's "Test on my devices" reaches Ada's phone: her main-site
	/// email names her person here, the service lists her imported APNs
	/// device for that person, and a test of the seeded draft is accepted
	/// at the push boundary. Nobody the demo doesn't know is mapped.
	#[tokio::test]
	async fn a_test_from_adas_admin_reaches_her_phone() {
		let data = tempfile::tempdir().unwrap();
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = format!("http://{}", listener.local_addr().unwrap());
		let (router, _workers) = start(data.path(), &url, TOKEN).await.unwrap();
		tokio::spawn(leptoskit_axum::serve_listener(listener, router));
		seed(&url, TOKEN).await.unwrap();
		seed_campaigns(&url, TOKEN).await.unwrap();
		let app = AppCaller::new(leptoskit_notifications::SERVICE, &url, TOKEN);

		assert_eq!(person_of(Some("ada@notes.example")), Some(ada()));
		assert_eq!(person_of(Some("someone@else.example")), None);
		assert_eq!(person_of(None), None);

		let endpoints = app
			.call(leptoskit_notifications::push::PersonEndpoints {
				person: ada(),
				page: PageArgs::first(10),
			})
			.await
			.unwrap()
			.items;
		assert_eq!(endpoints.len(), 1, "{endpoints:#?}");
		assert_eq!(
			endpoints[0].platform,
			leptoskit_notifications::push::PushPlatform::Apns
		);
		assert!(endpoints[0].imported);

		let draft = app
			.call(Campaigns {
				page: PageArgs::first(10),
				filter: leptoskit_notifications::campaign::CampaignFilter::all(),
			})
			.await
			.unwrap()
			.items
			.into_iter()
			.find(|campaign| campaign.state == CampaignState::Draft)
			.unwrap();
		let outcomes = app
			.call(leptoskit_notifications::campaign::TestCampaign {
				id: draft.id,
				person: ada(),
				endpoint: None,
				by: BY.to_owned(),
			})
			.await
			.unwrap();
		assert_eq!(outcomes.len(), 1, "{outcomes:#?}");
		assert_eq!(outcomes[0].endpoint, endpoints[0].id);
		assert_eq!(
			outcomes[0].state,
			leptoskit_notifications::push::DeliveryState::Accepted
		);
	}

	/// The seed gives the composer's sentence builder something to walk
	/// through: attributes with numbers, a value with a space, a flag, and
	/// Ada's phone with its details, each narrowing the audience.
	#[tokio::test]
	async fn the_seed_makes_a_sentence_worth_building() {
		let data = tempfile::tempdir().unwrap();
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = format!("http://{}", listener.local_addr().unwrap());
		let (router, _workers) = start(data.path(), &url, TOKEN).await.unwrap();
		tokio::spawn(leptoskit_axum::serve_listener(listener, router));
		seed(&url, TOKEN).await.unwrap();
		let app = AppCaller::new(leptoskit_notifications::SERVICE, &url, TOKEN);

		let keys: Vec<String> = app
			.call(leptoskit_notifications::catalogue::AttributeKeys {
				page: PageArgs::first(20),
			})
			.await
			.unwrap()
			.items
			.into_iter()
			.map(|key| key.key)
			.collect();
		assert_eq!(keys, ["beta", "country", "locale", "plan", "seats"]);

		let countries: Vec<String> = app
			.call(leptoskit_notifications::catalogue::AttributeValues {
				key: "country".into(),
				page: PageArgs::first(20),
				prefix: None,
			})
			.await
			.unwrap()
			.items
			.into_iter()
			.map(|value| value.value)
			.collect();
		assert_eq!(countries, ["France", "United Kingdom", "United States"]);

		// Each clause of the walk-through narrows who it reaches.
		let mut walk = Vec::new();

		for condition in [
			"'news.product' in topics",
			"'news.product' in topics && user.plan == 'pro'",
			"'news.product' in topics && user.plan == 'pro' && user.seats > '10'",
			"'news.product' in topics && user.plan == 'pro' && user.seats > '10' && \
			 !(user.country == 'United Kingdom')",
			"user.country == 'United Kingdom' && has(user.beta)",
			"device.platform == 'apns' && device.app_version >= '2.4' && device.language == 'en'",
		] {
			let estimate = app
				.call(leptoskit_notifications::catalogue::EstimateAudience {
					target: SendTarget::Condition(condition.into()),
					category: None,
				})
				.await
				.unwrap();
			assert!(estimate.exact, "{condition}");
			walk.push(estimate.targeted);
		}

		assert_eq!(walk, [8, 3, 2, 1, 1, 1]);
	}
}
