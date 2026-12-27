//! Operators, against both databases: finding accounts, seeing what their
//! owners see, and disabling, enabling, unlocking, resetting, and deleting
//! them, with a fresh proof each time and never an operator's account; and
//! over the routes, from a session or an admin's access token.

#![cfg(all(feature = "postgres", feature = "sqlite", feature = "axum"))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;
#[path = "support/totp.rs"]
mod totp;

use axum::Extension;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header;
use chrono::TimeDelta;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::AccountOverview;
use leptoskit_auth::AccountSummary;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::Delegation;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Roles;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
use leptoskit_auth::Transport;
use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::Dialect;
use leptoskit_db::Id;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use postgres::PostgresCluster;
use serde_json::Value as Json;
use serde_json::json;
use totp::totp;
use tower::ServiceExt;

/// Both databases, each with every table, including the pack's.
async fn databases(cluster: Option<&PostgresCluster>) -> Vec<Db> {
	let mut databases = vec![Db::connect("sqlite::memory:").await.unwrap()];

	if let Some(cluster) = cluster {
		databases.push(Db::connect(&cluster.database()).await.unwrap());
	}

	for db in &databases {
		leptoskit_db::testing::create_tables(db).await.unwrap();
	}

	databases
}

/// Operators are anyone whose address starts with `support`.
struct Staff;

impl Roles for Staff {
	async fn roles(db: &Db, account: Id<Account>) -> leptoskit_auth::Result<Vec<String>> {
		let emails = EmailAddress::query()
			.filter(|email| email.account_id.eq(account))
			.all(db)
			.await?;
		Ok(emails
			.iter()
			.filter(|email| email.address.as_str().starts_with("support"))
			.map(|_| "admin".to_owned())
			.collect())
	}
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		user_agent: Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 14.5) Firefox/131.0".into()),
		..RequestInfo::default()
	}
}

fn auth(db: &Db, mailbox: &Mailbox) -> Auth {
	Auth::builder(db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.roles::<Staff>()
		.build()
		.unwrap()
}

fn code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	mail.subject.rsplit(' ').next().unwrap().to_owned()
}

async fn try_sign_in(
	auth: &Auth,
	mailbox: &Mailbox,
	address: &str,
	request: &RequestInfo,
) -> leptoskit_auth::Result<SignIn> {
	auth.send_email_code(address, request).await?;
	let step = auth
		.verify_email_code(address, &code(mailbox, address), request)
		.await?;
	Ok(step.signed_in().expect("no second step"))
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignIn {
	try_sign_in(auth, mailbox, address, &request())
		.await
		.unwrap()
}

/// Changes one pack row as time passing would: `SET {assignments} WHERE
/// id = $2`.
async fn age(db: &Db, table: &str, assignments: &str, values: [Value; 2]) {
	let system = db.system("test: age a row");

	let (table, first, second) = match system.dialect() {
		Dialect::Postgres => (format!("auth.{table}"), "$1", "$2"),
		Dialect::Sqlite => (format!("auth_{table}"), "?1", "?2"),
	};

	let changed = system
		.execute(Statement {
			sql: format!(
				"UPDATE {table} SET {} WHERE id = {second}",
				assignments.replace("$1", first)
			),
			args: values.to_vec(),
		})
		.await
		.unwrap();
	assert_eq!(changed, 1);
}

/// `me`, as if they signed in twenty minutes ago.
async fn stale(db: &Db, me: &SignedIn) -> SignedIn {
	let then = leptoskit_db::now() - TimeDelta::minutes(20);
	age(
		db,
		"sessions",
		"authenticated_at = $1, mfa_at = $1",
		[Value::Timestamp(then), Value::Uuid(me.session.uuid())],
	)
	.await;
	SignedIn {
		authenticated_at: then,
		mfa_at: me.mfa_at.map(|_| then),
		..me.clone()
	}
}

async fn events(db: &Db, account: Id<Account>) -> Vec<Event> {
	Event::query()
		.filter(|event| event.account_id.eq(account))
		.order_by(|event| event.created_at.asc())
		.all(&db.system("test: read events"))
		.await
		.unwrap()
}

#[tokio::test]
async fn operators_find_accounts_and_see_what_their_owners_see() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		sign_in(&auth, &mailbox, "grace@example.org").await;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;

		// Only operators.
		assert!(auth.has_operators());
		assert!(matches!(
			auth.operator(&ada.signed_in()).await,
			Err(AuthError::NotAllowed)
		));
		let operator = auth.operator(&support.signed_in()).await.unwrap();
		assert_eq!(operator.account(), Some(support.session.account_id));

		// By part of an address, whatever its case, or by ID.
		let found = operator.search("  ADA@ ").await.unwrap();
		assert_eq!(
			found
				.iter()
				.map(|summary| summary.email.as_ref().unwrap().as_str())
				.collect::<Vec<_>>(),
			["ada@example.com"]
		);
		assert_eq!(found[0].id, ada_id);
		assert!(!found[0].disabled && !found[0].locked);
		let by_id = operator.search(&ada_id.to_string()).await.unwrap();
		assert_eq!(by_id.len(), 1);
		assert_eq!(by_id[0].id, ada_id);
		assert_eq!(operator.search("example.").await.unwrap().len(), 2);

		assert_eq!(operator.search("").await.unwrap().len(), 3);
		assert!(operator.search("nobody").await.unwrap().is_empty());
		assert_eq!(operator.search("%").await.unwrap().len(), 3);

		// Everything the owner's pages show, and the account's state.
		let overview = operator.overview(ada_id).await.unwrap();
		assert_eq!(overview.id, ada_id);
		assert!(!overview.operator);
		assert_eq!(overview.disabled, None);
		assert_eq!(overview.emails[0].email.as_str(), "ada@example.com");
		assert_eq!(overview.devices.len(), 1);
		assert!(!overview.devices[0].current);
		assert_eq!(overview.devices[0].browser.as_deref(), Some("Firefox"));

		assert!(
			overview
				.activity
				.iter()
				.any(|entry| entry.kind == EventKind::SignedUp)
		);
		assert!(!overview.mfa.totp);
		assert!(
			operator
				.overview(support.session.account_id)
				.await
				.unwrap()
				.operator
		);
		assert!(matches!(
			operator.overview(Id::new()).await,
			Err(AuthError::NotFound)
		));

		// Without a roles hook, no one is an operator.
		let plain = Auth::builder(&db, Keys::single("test", [9; 32]))
			.mailer(mailbox.clone())
			.build()
			.unwrap();
		assert!(!plain.has_operators());
		assert!(matches!(
			plain.operator(&support.signed_in()).await,
			Err(AuthError::NotAllowed)
		));

		// Nor with no operator roles.
		let none = Auth::builder(&db, Keys::single("test", [9; 32]))
			.mailer(mailbox.clone())
			.roles::<Staff>()
			.operator_roles(Vec::<String>::new())
			.build()
			.unwrap();
		assert!(!none.is_operator(support.session.account_id).await.unwrap());
	}
}

#[tokio::test]
async fn operators_disable_with_a_reason_and_an_end() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let other = sign_in(&auth, &mailbox, "support2@notes.example").await;
		let operator = auth.operator(&support.signed_in()).await.unwrap();

		assert!(matches!(
			operator.disable(ada_id, "  ", None, &request()).await,
			Err(AuthError::OperatorRefused(_))
		));
		let past = leptoskit_db::now() - TimeDelta::minutes(1);
		assert!(matches!(
			operator
				.disable(ada_id, "chargebacks", Some(past), &request())
				.await,
			Err(AuthError::OperatorRefused(_))
		));

		// Never an operator's account, their own included.
		for target in [support.session.account_id, other.session.account_id] {
			assert!(matches!(
				operator.disable(target, "testing", None, &request()).await,
				Err(AuthError::OperatorRefused(_))
			));
		}

		operator
			.disable(ada_id, "chargebacks", None, &request())
			.await
			.unwrap();
		assert_eq!(auth.resolve(&ada.token).await.unwrap(), None);
		assert!(matches!(
			try_sign_in(&auth, &mailbox, "ada@example.com", &request()).await,
			Err(AuthError::Disabled)
		));
		let disabled = operator.overview(ada_id).await.unwrap().disabled.unwrap();
		assert_eq!(disabled.reason.as_deref(), Some("chargebacks"));
		assert_eq!(disabled.until, None);
		assert!(
			operator.search("ada").await.unwrap()[0].disabled,
			"the search says so"
		);

		// The trail names the operator; the owner sees an operator did it,
		// but not from where.
		let event = events(&db, ada_id)
			.await
			.into_iter()
			.find(|event| event.kind == EventKind::Disabled)
			.unwrap();
		assert_eq!(event.actor_id, Some(support.session.account_id));
		let seen = auth
			.activity(ada_id, None)
			.await
			.unwrap()
			.into_iter()
			.find(|entry| entry.kind == EventKind::Disabled)
			.unwrap();
		assert!(seen.by_operator);
		assert_eq!(
			(seen.ip_address, seen.place, seen.browser),
			(None, None, None)
		);

		operator.enable(ada_id, &request()).await.unwrap();
		sign_in(&auth, &mailbox, "ada@example.com").await;
		assert_eq!(operator.overview(ada_id).await.unwrap().disabled, None);
		assert!(
			events(&db, ada_id)
				.await
				.iter()
				.any(|event| event.kind == EventKind::Enabled
					&& event.actor_id == Some(support.session.account_id))
		);

		// With an end, it signs in again once the end comes.
		let soon = leptoskit_db::now() + TimeDelta::hours(1);
		operator
			.disable(ada_id, "cooling off", Some(soon), &request())
			.await
			.unwrap();
		assert!(matches!(
			try_sign_in(&auth, &mailbox, "ada@example.com", &request()).await,
			Err(AuthError::Disabled)
		));
		age(
			&db,
			"accounts",
			"disabled_until = $1",
			[
				Value::Timestamp(leptoskit_db::now() - TimeDelta::minutes(1)),
				Value::Uuid(ada_id.uuid()),
			],
		)
		.await;
		sign_in(&auth, &mailbox, "ada@example.com").await;
		assert_eq!(operator.overview(ada_id).await.unwrap().disabled, None);
	}
}

#[tokio::test]
async fn operators_page_through_accounts_sign_them_out_and_sum_up() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let operator = auth.operator(&support.signed_in()).await.unwrap();

		// Newest first, and the next page starts after the last one listed.
		let newest = operator.search("").await.unwrap();
		assert_eq!(
			newest.iter().map(|found| found.id).collect::<Vec<_>>(),
			[support.session.account_id, grace.session.account_id, ada_id]
		);
		let next = operator
			.search_before("", Some(newest[0].id))
			.await
			.unwrap();
		assert_eq!(next.len(), 2);
		assert_eq!(next[0].id, grace.session.account_id);
		assert!(
			operator
				.search_before("", Some(ada_id))
				.await
				.unwrap()
				.is_empty()
		);
		let example = operator
			.search_before("example.", Some(grace.session.account_id))
			.await
			.unwrap();
		assert_eq!(
			example.iter().map(|found| found.id).collect::<Vec<_>>(),
			[ada_id]
		);

		assert!(
			operator
				.search_before(&ada_id.to_string(), Some(ada_id))
				.await
				.unwrap()
				.is_empty()
		);

		// Signing someone out everywhere ends each session they have, and
		// the trail names the operator.
		let again = sign_in(&auth, &mailbox, "ada@example.com").await;
		assert_eq!(
			operator
				.sign_out_everywhere(ada_id, &request())
				.await
				.unwrap(),
			2
		);
		assert_eq!(auth.resolve(&ada.token).await.unwrap(), None);
		assert_eq!(auth.resolve(&again.token).await.unwrap(), None);
		let revoked = events(&db, ada_id)
			.await
			.into_iter()
			.rfind(|event| event.kind == EventKind::SessionRevoked)
			.unwrap();
		assert_eq!(revoked.actor_id, Some(support.session.account_id));
		assert!(matches!(
			operator
				.sign_out_everywhere(support.session.account_id, &request())
				.await,
			Err(AuthError::OperatorRefused(_))
		));

		// The app at a glance.
		let summary = operator.summary().await.unwrap();
		assert_eq!(
			(
				summary.accounts,
				summary.signed_up,
				summary.active,
				summary.days
			),
			(3, 3, 3, 30)
		);
		// Passkeys too with the `passkey` feature, as the app has an origin.
		assert_eq!(summary.methods[0], "email");
		assert!(
			summary
				.methods
				.iter()
				.all(|method| method == "email" || method == "passkey")
		);
		assert!(summary.providers.is_empty());
		assert!(!summary.second_step_required && !summary.organizations);
	}
}

#[tokio::test]
async fn changes_need_the_operator_to_have_proved_it_lately() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;

		// Without a second factor: a sign-in in the last five minutes.
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let me = stale(&db, &support.signed_in()).await;
		let operator = auth.operator(&me).await.unwrap();
		operator.search("ada").await.unwrap();
		assert!(matches!(
			operator.unlock(ada_id, &request()).await,
			Err(AuthError::Reauthenticate)
		));

		// With one: step-up in the last five minutes.
		let setup = auth.begin_totp(&support.signed_in()).await.unwrap();
		let confirmed = auth
			.confirm_totp(&support.signed_in(), &totp(&setup.secret, 0), &request())
			.await
			.unwrap();
		let me = stale(&db, &confirmed.sign_in.signed_in()).await;
		let operator = auth.operator(&me).await.unwrap();
		assert!(matches!(
			operator.unlock(ada_id, &request()).await,
			Err(AuthError::StepUpRequired)
		));
		let fresh = auth.operator(&confirmed.sign_in.signed_in()).await.unwrap();
		fresh.unlock(ada_id, &request()).await.unwrap();

		// Reset two-step verification.
		let setup = auth.begin_totp(&ada.signed_in()).await.unwrap();
		auth.confirm_totp(&ada.signed_in(), &totp(&setup.secret, 0), &request())
			.await
			.unwrap();
		assert!(fresh.overview(ada_id).await.unwrap().mfa.totp);
		fresh.reset_two_step(ada_id, &request()).await.unwrap();
		assert!(!fresh.overview(ada_id).await.unwrap().mfa.totp);
		let reset = events(&db, ada_id)
			.await
			.into_iter()
			.find(|event| event.kind == EventKind::MfaReset)
			.unwrap();
		assert_eq!(reset.actor_id, Some(support.session.account_id));

		// And delete.
		fresh.delete(ada_id, &request()).await.unwrap();
		assert!(matches!(
			fresh.overview(ada_id).await,
			Err(AuthError::NotFound)
		));
		assert!(matches!(
			fresh.delete(ada_id, &request()).await,
			Err(AuthError::NotFound)
		));
		let deleted = Event::query()
			.filter(|event| event.kind.eq(EventKind::AccountDeleted))
			.first(&db.system("test: read events"))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(deleted.actor_id, Some(support.session.account_id));
		assert_eq!(deleted.detail, Some(ada_id.to_string()));
	}
}

async fn call(
	router: &Router,
	method: &str,
	path: &str,
	access: Option<&str>,
	body: Option<Json>,
) -> (u16, Json) {
	let mut builder = Request::builder().method(method).uri(path);

	if let Some(access) = access {
		builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
	}

	if body.is_some() {
		builder = builder.header(header::CONTENT_TYPE, "application/json");
	}

	let request = builder
		.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
		.unwrap();
	let response = router.clone().oneshot(request).await.unwrap();
	let status = response.status().as_u16();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	(status, serde_json::from_slice(&bytes).unwrap_or(Json::Null))
}

#[tokio::test]
async fn the_routes_serve_operators_and_the_admins_tokens() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = auth(&db, &mailbox);
	let bearer = RequestInfo {
		transport: Transport::Bearer,
		..request()
	};
	let ada = try_sign_in(&auth, &mailbox, "ada@example.com", &bearer)
		.await
		.unwrap();
	let ada_id = ada.session.account_id;
	let ada_access = ada.tokens().unwrap().access_token;
	let support = try_sign_in(&auth, &mailbox, "support@notes.example", &bearer)
		.await
		.unwrap();

	let access = support.tokens().unwrap().access_token;
	let router = Router::new().merge(auth.router()).layer(auth.layer());

	assert_eq!(
		call(&router, "GET", "/auth/operator/accounts", None, None)
			.await
			.0,
		401
	);
	let (status, refused) = call(
		&router,
		"GET",
		"/auth/operator/accounts",
		Some(&ada_access),
		None,
	)
	.await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("not_allowed"))
	);

	let (status, found) = call(
		&router,
		"GET",
		"/auth/operator/accounts?q=ada",
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 200);
	let found: Vec<AccountSummary> = serde_json::from_value(found).unwrap();
	assert_eq!(found[0].id, ada_id);

	let (status, overview) = call(
		&router,
		"GET",
		&format!("/auth/operator/accounts/{ada_id}"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 200);
	let overview: AccountOverview = serde_json::from_value(overview).unwrap();
	assert_eq!(overview.devices.len(), 1);

	let disable = format!("/auth/operator/accounts/{ada_id}/disable");
	let (status, refused) = call(
		&router,
		"POST",
		&disable,
		Some(&access),
		Some(json!({ "reason": "" })),
	)
	.await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("operator_refused"))
	);
	assert_eq!(
		call(
			&router,
			"POST",
			&disable,
			Some(&access),
			Some(json!({ "reason": "spam" })),
		)
		.await
		.0,
		204
	);
	assert_eq!(auth.resolve(&ada.token).await.unwrap(), None);

	for action in ["enable", "unlock", "reset-two-step"] {
		let path = format!("/auth/operator/accounts/{ada_id}/{action}");
		assert_eq!(
			call(&router, "POST", &path, Some(&access), None).await.0,
			204,
			"{action}"
		);
	}

	// Without operators, there are no routes.
	let plain = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.build()
		.unwrap();
	let router = Router::new().merge(plain.router()).layer(plain.layer());
	assert_eq!(
		call(
			&router,
			"GET",
			"/auth/operator/accounts",
			Some(&access),
			None
		)
		.await
		.0,
		404
	);
}

#[tokio::test]
async fn the_admin_reaches_the_routes_with_the_operators_token() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = auth(&db, &mailbox);
	let ada_id = sign_in(&auth, &mailbox, "ada@example.com")
		.await
		.session
		.account_id;
	let support = sign_in(&auth, &mailbox, "support@notes.example").await;

	// The admin, on another site, sends the operator's own access token,
	// which needs the `operate` scope and a sign-in in the last five
	// minutes.
	let admin = |scopes: &[&str], minutes_ago: i64| {
		let delegation = Delegation {
			signed_in: Some(SignedIn {
				authenticated_at: leptoskit_db::now() - TimeDelta::minutes(minutes_ago),
				..support.signed_in()
			}),
			client_id: "admin".to_owned(),
			scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
			grant_id: None,
		};
		Router::new()
			.merge(auth.router())
			.layer(auth.layer())
			.layer(Extension(delegation))
	};
	let unlock = format!("/auth/operator/accounts/{ada_id}/unlock");
	let (status, refused) = call(&admin(&["openid"], 0), "POST", &unlock, None, None).await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("not_allowed"))
	);
	let (status, refused) = call(&admin(&["operate"], 20), "POST", &unlock, None, None).await;
	assert_eq!(
		(status, refused["error"].as_str()),
		(403, Some("reauthenticate"))
	);
	assert_eq!(
		call(
			&admin(&["operate"], 20),
			"GET",
			"/auth/operator/accounts",
			None,
			None
		)
		.await
		.0,
		200,
		"reading needs only the role"
	);
	assert_eq!(
		call(&admin(&["operate"], 1), "POST", &unlock, None, None)
			.await
			.0,
		204
	);

	assert_eq!(
		call(
			&admin(&["operate"], 1),
			"POST",
			&format!("/auth/operator/accounts/{ada_id}/delete"),
			None,
			None
		)
		.await
		.0,
		204
	);
}

#[tokio::test]
async fn an_operator_signs_in_as_someone_for_an_hour() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let support_id = support.session.account_id;
		let other = sign_in(&auth, &mailbox, "support2@notes.example").await;

		let operator = auth.operator(&support.signed_in()).await.unwrap();

		assert!(matches!(
			operator
				.impersonate(other.session.account_id, &request())
				.await,
			Err(AuthError::OperatorRefused(_))
		));

		let link = operator.impersonate(ada_id, &request()).await.unwrap();
		let token = link
			.url
			.strip_prefix("https://notes.example/auth/impersonate?token=")
			.unwrap();
		let token = leptoskit_auth::SessionToken::new(token);
		assert!(link.expires_at <= leptoskit_db::now() + TimeDelta::minutes(1));

		// Only in the operator's own browser.
		assert!(matches!(
			auth.impersonate_with(&token, Some(&ada.signed_in()), &request())
				.await,
			Err(AuthError::NotAllowed)
		));
		let as_ada = auth
			.impersonate_with(&token, Some(&support.signed_in()), &request())
			.await
			.unwrap();
		assert_eq!(as_ada.session.account_id, ada_id);
		assert_eq!(as_ada.session.impersonator_id, Some(support_id));
		assert!(as_ada.session.expires_at <= leptoskit_db::now() + TimeDelta::hours(1));
		assert_eq!(auth.resolve(&support.token).await.unwrap(), None);

		// Once.
		assert!(matches!(
			auth.impersonate_with(&token, Some(&support.signed_in()), &request())
				.await,
			Err(AuthError::SignInExpired)
		));

		// It sees what Ada sees, but can't change how she signs in, or
		// pass for a fresh sign-in.
		let me = auth.resolve(&as_ada.token).await.unwrap().unwrap();
		assert_eq!(me.account, ada_id);
		assert!(!me.authenticated_within(std::time::Duration::from_hours(24)));
		assert!(!me.stepped_up_within(std::time::Duration::from_hours(24)));
		assert!(matches!(
			auth.begin_totp(&me).await,
			Err(AuthError::OperatorRefused(_))
		));
		assert!(matches!(
			auth.delete_own_account(&me, &request()).await,
			Err(AuthError::OperatorRefused(_))
		));
		assert!(matches!(
			auth.rotate(
				&me,
				&RequestInfo {
					actor: Some(support_id),
					..request()
				}
			)
			.await,
			Err(AuthError::OperatorRefused(_))
		));

		let started = events(&db, ada_id)
			.await
			.into_iter()
			.find(|event| event.kind == EventKind::Impersonated)
			.unwrap();
		assert_eq!(started.actor_id, Some(support_id));
	}
}

#[tokio::test]
async fn an_operator_follows_the_link_in_their_browser() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let auth = auth(&db, &mailbox);
	let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
	let ada_id = ada.session.account_id;
	let support = sign_in(&auth, &mailbox, "support@notes.example").await;
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	let browser = |method: &str, path: &str, cookie: &str| {
		Request::builder()
			.method(method)
			.uri(path)
			.header(header::ORIGIN, "https://notes.example")
			.header(header::COOKIE, format!("__Host-session={cookie}"))
			.body(Body::empty())
			.unwrap()
	};

	let made = router
		.clone()
		.oneshot(browser(
			"POST",
			&format!("/auth/operator/accounts/{ada_id}/impersonate"),
			support.token.expose(),
		))
		.await
		.unwrap();
	assert_eq!(made.status().as_u16(), 200);
	let bytes = made.into_body().collect().await.unwrap().to_bytes();
	let link: leptoskit_auth::ImpersonationLink = serde_json::from_slice(&bytes).unwrap();
	let path = link.url.strip_prefix("https://notes.example").unwrap();

	let followed = router
		.clone()
		.oneshot(browser("GET", path, support.token.expose()))
		.await
		.unwrap();
	assert_eq!(followed.status().as_u16(), 303);
	assert_eq!(followed.headers()[header::LOCATION], "/");
	let cookie = followed.headers()[header::SET_COOKIE]
		.to_str()
		.unwrap()
		.split(';')
		.next()
		.unwrap()
		.strip_prefix("__Host-session=")
		.unwrap()
		.to_owned();

	let session = router
		.clone()
		.oneshot(browser("GET", "/auth/session", &cookie))
		.await
		.unwrap();
	let bytes = session.into_body().collect().await.unwrap().to_bytes();
	let session: Json = serde_json::from_slice(&bytes).unwrap();
	assert_eq!(session["impersonated"], true);
	assert_eq!(session["session"]["account_id"], ada_id.to_string());

	// What it does is the operator's doing, down to signing out.
	let out = router
		.clone()
		.oneshot(browser("POST", "/auth/sign-out", &cookie))
		.await
		.unwrap();
	assert!(out.status().is_success());
	let signed_out = events(&db, ada_id)
		.await
		.into_iter()
		.rfind(|event| event.kind == EventKind::SignedOut)
		.unwrap();
	assert_eq!(signed_out.actor_id, Some(support.session.account_id));
	let seen = auth.activity(ada_id, None).await.unwrap();
	assert!(seen[0].by_operator);
}
