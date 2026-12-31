//! The analytics service: it opens and migrates its own database, starts
//! the batch writer, and serves under `/_leptoskit/services/analytics`.
//!
//! `lk dev` and `lk serve` start it with everything it reads from the
//! environment: its address, its database, its token, and the app's origin.

use leptoskit_analytics::SERVICE;
use leptoskit_analytics::service;
use leptoskit_axum::axum::Router;
use leptoskit_axum::service::ServiceEnv;
use leptoskit_db::Db;
use leptoskit_db::PoolOptions;

leptoskit_axum::service::main!(leptoskit_analytics, run);

type Error = Box<dyn std::error::Error + Send + Sync>;

async fn run(env: ServiceEnv) -> Result<Router, Error> {
	env.expect_name(SERVICE)?;

	let url = env
		.database_url()
		.ok_or("the analytics service needs a database: set `database = true`")?;

	let db = match env.database_pool() {
		Some(max_connections) => Db::connect_with(url, PoolOptions { max_connections }).await?,
		None => Db::connect(url).await?,
	};

	#[cfg(feature = "postgres")]
	let migrations = if url.starts_with("postgres") {
		service::POSTGRES_MIGRATIONS
	} else {
		service::MIGRATIONS
	};

	#[cfg(not(feature = "postgres"))]
	let migrations = if url.starts_with("postgres") {
		return Err(
			"this build has no Postgres support: add `postgres` to the service's features".into(),
		);
	} else {
		service::MIGRATIONS
	};

	for name in db.migrate(migrations).await? {
		println!("applied migration {name}");
	}

	// `LEPTOSKIT_ANALYTICS_ACK=queued` answers once events are queued rather
	// than committed, for an app that prefers latency to durability.
	let ack = match std::env::var("LEPTOSKIT_ANALYTICS_ACK") {
		Ok(value) => service::Ack::parse(&value).ok_or_else(|| {
			format!("LEPTOSKIT_ANALYTICS_ACK is {value:?}: use \"committed\" or \"queued\"")
		})?,
		Err(_) => service::Ack::Committed,
	};

	// `LEPTOSKIT_ANALYTICS_PERSON_PROFILES` decides who gets a person: the
	// default, `identified_only`, is PostHog's.
	let person_profiles = match std::env::var("LEPTOSKIT_ANALYTICS_PERSON_PROFILES") {
		Ok(value) => service::persons::PersonProfiles::parse(&value).ok_or_else(|| {
			format!(
				"LEPTOSKIT_ANALYTICS_PERSON_PROFILES is {value:?}: use \"identified_only\", \
					 \"all\", or \"never\""
			)
		})?,
		Err(_) => service::persons::PersonProfiles::default(),
	};

	// `LEPTOSKIT_ANALYTICS_CRASH_DAYS` is how long crash reports are kept. 0
	// takes none, and deletes those already kept.
	let mut crashes = service::crash_store::Config::default();

	if let Ok(value) = std::env::var("LEPTOSKIT_ANALYTICS_CRASH_DAYS") {
		crashes.days = value.trim().parse().map_err(|_| {
			format!("LEPTOSKIT_ANALYTICS_CRASH_DAYS is {value:?}: use a number of days, or 0")
		})?;
	}

	let (router, live) = service::routes(
		db,
		env.public_origin(),
		service::IngestConfig {
			ack,
			person_profiles,
			crashes,
			..service::IngestConfig::default()
		},
	);
	live.start().await?;
	Ok(router)
}
