//! The platform hosting an app, such as LeptosKit Cloud, acting on its
//! accounts through the `/auth/operator` routes, against both databases:
//! with a token it signed for this deployment and one operation, used once,
//! from someone who proved who they are lately, never on an operator's
//! account, and named in the audit trail as the platform names them.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "platform"
))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::AccountOverview;
use leptoskit_auth::AccountSummary;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::AuthSummary;
use leptoskit_auth::EmailAddress;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::Platform;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Roles;
use leptoskit_auth::SignIn;
use leptoskit_db::Db;
use leptoskit_db::Id;
use postgres::PostgresCluster;
use ring::rand::SystemRandom;
use ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING;
use ring::signature::EcdsaKeyPair;
use ring::signature::KeyPair;
use serde_json::Value as Json;
use serde_json::json;
use tower::ServiceExt;

const ISSUER: &str = "https://cloud.example";
const AUDIENCE: &str = "env_production";
const NAME: &str = "LeptosKit Cloud: Ana Lima";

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

fn key() -> EcdsaKeyPair {
	let rng = SystemRandom::new();
	let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
	EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap()
}

/// The platform: its discovery document and key set, answered from
/// memory, and the tokens it signs.
#[derive(Clone)]
struct Cloud {
	key: Arc<EcdsaKeyPair>,
	/// A key it never published.
	stranger: Arc<EcdsaKeyPair>,
}

impl Cloud {
	fn new() -> Self {
		Self {
			key: Arc::new(key()),
			stranger: Arc::new(key()),
		}
	}

	/// A token for `operation`, as the platform signs one now, with
	/// `change` made to its claims first.
	fn token(&self, operation: &str, change: impl FnOnce(&mut Json)) -> String {
		let now = leptoskit_db::now().timestamp();
		let mut claims = json!({
			"iss": ISSUER,
			"aud": AUDIENCE,
			"sub": "member_7",
			"name": "Ana Lima",
			"iat": now,
			"exp": now + 120,
			"auth_time": now - 30,
			"jti": Id::<Account>::new().to_string(),
			"operation": operation,
		});
		change(&mut claims);
		sign(
			&self.key,
			&json!({ "alg": "ES256", "typ": "lk-platform+jwt", "kid": "cloud-1" }),
			&claims,
		)
	}

	fn jwks(&self) -> Json {
		let point = self.key.public_key().as_ref();
		json!({
			"keys": [{
				"kty": "EC",
				"crv": "P-256",
				"kid": "cloud-1",
				"use": "sig",
				"alg": "ES256",
				"x": URL_SAFE_NO_PAD.encode(&point[1..33]),
				"y": URL_SAFE_NO_PAD.encode(&point[33..]),
			}]
		})
	}
}

fn sign(key: &EcdsaKeyPair, header: &Json, claims: &Json) -> String {
	let input = format!(
		"{}.{}",
		URL_SAFE_NO_PAD.encode(header.to_string()),
		URL_SAFE_NO_PAD.encode(claims.to_string())
	);
	let signature = key.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
	format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()))
}

impl ProviderHttp for Cloud {
	fn send(&self, request: ProviderRequest) -> ProviderFuture<'_> {
		let answer = match request.url.as_str() {
			"https://cloud.example/.well-known/openid-configuration" => Some(json!({
				"issuer": ISSUER,
				"authorization_endpoint": "https://cloud.example/authorize",
				"token_endpoint": "https://cloud.example/token",
				"jwks_uri": "https://cloud.example/jwks",
			})),
			"https://cloud.example/jwks" => Some(self.jwks()),
			_ => None,
		};

		Box::pin(async move {
			Ok(match answer {
				Some(body) => ProviderResponse {
					status: 200,
					body: body.to_string().into_bytes(),
				},
				None => ProviderResponse {
					status: 404,
					body: Vec::new(),
				},
			})
		})
	}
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

fn platform() -> Platform {
	Platform {
		issuer: ISSUER.into(),
		audience: AUDIENCE.into(),
		name: "LeptosKit Cloud".into(),
	}
}

/// An app that trusts the platform, and whose own operators are its
/// support team.
fn auth(db: &Db, mailbox: &Mailbox, cloud: &Cloud) -> Auth {
	Auth::builder(db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.roles::<Staff>()
		.provider_http(cloud.clone())
		.platform(platform())
		.build()
		.unwrap()
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		user_agent: Some("Mozilla/5.0 (Macintosh; Intel Mac OS X 14.5) Firefox/131.0".into()),
		..RequestInfo::default()
	}
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignIn {
	auth.send_email_code(address, &request()).await.unwrap();
	let mail = mailbox.latest_to(address).unwrap();
	let code = mail.subject.rsplit(' ').next().unwrap();
	auth.verify_email_code(address, code, &request())
		.await
		.unwrap()
		.signed_in()
		.expect("no second step")
}

async fn events(db: &Db, account: Id<Account>) -> Vec<Event> {
	Event::query()
		.filter(|event| event.account_id.eq(account))
		.order_by(|event| event.created_at.asc())
		.all(&db.system("test: read events"))
		.await
		.unwrap()
}

/// Calls the routes as the platform's control plane does: with its token
/// in [`PLATFORM_HEADER`], and no cookie or origin.
async fn call(
	router: &Router,
	method: &str,
	path: &str,
	token: Option<&str>,
	body: Option<Json>,
) -> (u16, Json) {
	let mut builder = Request::builder().method(method).uri(path);

	if let Some(token) = token {
		builder = builder.header(PLATFORM_HEADER, token);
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

fn refused(answer: &(u16, Json)) -> (u16, Option<&str>) {
	(answer.0, answer.1["error"].as_str())
}

#[tokio::test]
async fn the_platform_acts_with_tokens_it_signed_for_one_operation() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let cloud = Cloud::new();
		let auth = auth(&db, &mailbox, &cloud);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		let support = sign_in(&auth, &mailbox, "support@notes.example").await;
		let router = Router::new().merge(auth.router()).layer(auth.layer());

		assert!(auth.has_platform());

		// Reading.
		let read = cloud.token("read", |_| {});
		let (status, found) = call(
			&router,
			"GET",
			"/auth/operator/accounts?q=ada",
			Some(&read),
			None,
		)
		.await;
		assert_eq!(status, 200);
		let found: Vec<AccountSummary> = serde_json::from_value(found).unwrap();
		assert_eq!(found[0].id, ada_id);

		// Once.
		assert_eq!(
			refused(&call(&router, "GET", "/auth/operator/accounts", Some(&read), None).await),
			(401, Some("platform_token"))
		);

		// Only for what it says.
		let disable = format!("/auth/operator/accounts/{ada_id}/disable");
		let reason = Some(json!({ "reason": "chargebacks" }));
		assert_eq!(
			refused(
				&call(
					&router,
					"POST",
					&disable,
					Some(&cloud.token("read", |_| {})),
					reason.clone()
				)
				.await
			),
			(401, Some("platform_token"))
		);

		// Never another platform's, another deployment's, an old one, or
		// one it never signed.
		let others = [
			cloud.token("disable", |claims| {
				claims["iss"] = json!("https://evil.example");
			}),
			cloud.token("disable", |claims| claims["aud"] = json!("env_staging")),
			cloud.token("disable", |claims| {
				claims["iat"] = json!(claims["iat"].as_i64().unwrap() - 600);
				claims["exp"] = json!(claims["exp"].as_i64().unwrap() - 600);
			}),
			cloud.token("disable", |claims| claims["jti"] = json!("short")),
			sign(
				&cloud.stranger,
				&json!({ "alg": "ES256", "typ": "lk-platform+jwt", "kid": "cloud-1" }),
				&json!({ "iss": ISSUER }),
			),
			// An ID token the issuer signed isn't one for the platform.
			{
				let token = cloud.token("disable", |_| {});
				let (_, rest) = token.split_once('.').unwrap();
				format!(
					"{}.{rest}",
					URL_SAFE_NO_PAD.encode(json!({ "alg": "ES256", "kid": "cloud-1" }).to_string())
				)
			},
			"not a token".to_owned(),
		];

		for token in &others {
			assert_eq!(
				refused(&call(&router, "POST", &disable, Some(token), reason.clone()).await),
				(401, Some("platform_token")),
				"{token}"
			);
		}

		// Changes need a sign-in at the platform in the last five minutes.
		let stale = cloud.token("disable", |claims| {
			claims["auth_time"] = json!(claims["iat"].as_i64().unwrap() - 600);
		});
		assert_eq!(
			refused(&call(&router, "POST", &disable, Some(&stale), reason.clone()).await),
			(403, Some("reauthenticate"))
		);

		// Never an operator's account.
		let support_id = support.session.account_id;
		assert_eq!(
			refused(
				&call(
					&router,
					"POST",
					&format!("/auth/operator/accounts/{support_id}/disable"),
					Some(&cloud.token("disable", |_| {})),
					reason.clone()
				)
				.await
			),
			(403, Some("operator_refused"))
		);
	}
}

#[tokio::test]
async fn the_platform_changes_accounts_and_the_trail_names_who() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let cloud = Cloud::new();
		let auth = auth(&db, &mailbox, &cloud);
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let ada_id = ada.session.account_id;
		let router = Router::new().merge(auth.router()).layer(auth.layer());
		let disable = format!("/auth/operator/accounts/{ada_id}/disable");

		let reason = Some(json!({ "reason": "chargebacks" }));

		let disabled = call(
			&router,
			"POST",
			&disable,
			Some(&cloud.token("disable", |_| {})),
			reason.clone(),
		)
		.await;
		assert_eq!(disabled.0, 204);
		assert_eq!(auth.resolve(&ada.token).await.unwrap(), None);

		// The trail names the platform and the person, with no account of
		// theirs here; the owner sees only that an operator did it.
		let event = events(&db, ada_id)
			.await
			.into_iter()
			.find(|event| event.kind == EventKind::Disabled)
			.unwrap();
		assert_eq!(event.actor_id, None);
		assert_eq!(event.actor_name.as_deref(), Some(NAME));
		let seen = auth
			.activity(ada_id, None)
			.await
			.unwrap()
			.into_iter()
			.find(|entry| entry.kind == EventKind::Disabled)
			.unwrap();
		assert!(seen.by_operator);
		assert_eq!(seen.actor_name, None);

		// Operators see who.
		let (status, overview) = call(
			&router,
			"GET",
			&format!("/auth/operator/accounts/{ada_id}"),
			Some(&cloud.token("read", |_| {})),
			None,
		)
		.await;
		assert_eq!(status, 200);
		let overview: AccountOverview = serde_json::from_value(overview).unwrap();
		assert!(overview.disabled.is_some());
		let entry = overview
			.activity
			.iter()
			.find(|entry| entry.kind == EventKind::Disabled)
			.unwrap();
		assert_eq!(entry.actor_name.as_deref(), Some(NAME));

		for (operation, action) in [
			("enable", "enable"),
			("unlock", "unlock"),
			("reset_two_step", "reset-two-step"),
			("sign_out", "sign-out"),
			("delete", "delete"),
		] {
			let path = format!("/auth/operator/accounts/{ada_id}/{action}");
			assert_eq!(
				call(
					&router,
					"POST",
					&path,
					Some(&cloud.token(operation, |_| {})),
					None
				)
				.await
				.0,
				204,
				"{action}"
			);
		}

		let deleted = Event::query()
			.filter(|event| event.kind.eq(EventKind::AccountDeleted))
			.first(&db.system("test: read events"))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(deleted.detail, Some(ada_id.to_string()));
		assert_eq!(deleted.actor_name.as_deref(), Some(NAME));
	}
}

#[tokio::test]
async fn the_platform_signs_in_as_someone_for_a_reason() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let cloud = Cloud::new();
	let auth = auth(&db, &mailbox, &cloud);
	let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
	let ada_id = ada.session.account_id;
	let router = Router::new().merge(auth.router()).layer(auth.layer());

	let (status, link) = call(
		&router,
		"POST",
		&format!("/auth/operator/accounts/{ada_id}/impersonate"),
		Some(&cloud.token("impersonate", |claims| {
			claims["reason"] = json!("  Ticket 4412: can't see her notes  ");
		})),
		None,
	)
	.await;
	assert_eq!(status, 200);
	let link: leptoskit_auth::ImpersonationLink = serde_json::from_value(link).unwrap();
	let path = link
		.url
		.strip_prefix("https://notes.example")
		.unwrap()
		.to_owned();
	let browser = |path: &str, cookie: Option<&str>| {
		let mut builder = Request::builder()
			.method("GET")
			.uri(path)
			.header(header::ORIGIN, "https://notes.example");

		if let Some(cookie) = cookie {
			builder = builder.header(header::COOKIE, format!("__Host-session={cookie}"));
		}

		builder.body(Body::empty()).unwrap()
	};

	// Followed in a browser that isn't signed in here, as the platform's
	// person's is.
	let followed = router.clone().oneshot(browser(&path, None)).await.unwrap();
	assert_eq!(followed.status().as_u16(), 303);
	let cookie = followed.headers()[header::SET_COOKIE]
		.to_str()
		.unwrap()
		.split(';')
		.next()
		.unwrap()
		.strip_prefix("__Host-session=")
		.unwrap()
		.to_owned();

	// Once.
	let again = router.clone().oneshot(browser(&path, None)).await.unwrap();
	assert_eq!(again.status().as_u16(), 400);

	let session = router
		.clone()
		.oneshot(browser("/auth/session", Some(&cookie)))
		.await
		.unwrap();
	let bytes = session.into_body().collect().await.unwrap().to_bytes();
	let session: Json = serde_json::from_slice(&bytes).unwrap();
	assert_eq!(session["impersonated"], true);
	assert_eq!(session["session"]["account_id"], ada_id.to_string());

	// It can't change how Ada signs in, or pass for a fresh sign-in.
	let token = leptoskit_auth::SessionToken::new(cookie.clone());
	let me = auth.resolve(&token).await.unwrap().unwrap();
	assert!(!me.authenticated_within(std::time::Duration::from_hours(24)));
	assert!(matches!(
		auth.begin_totp(&me).await,
		Err(AuthError::OperatorRefused(_))
	));

	// The reason is in the trail, with who gave it; what the session does
	// is theirs too, down to signing out.
	let started = events(&db, ada_id)
		.await
		.into_iter()
		.find(|event| event.kind == EventKind::Impersonated)
		.unwrap();
	assert_eq!(
		started.detail.as_deref(),
		Some("Ticket 4412: can't see her notes")
	);
	assert_eq!(started.actor_name.as_deref(), Some(NAME));
	let out = router
		.clone()
		.oneshot(
			Request::builder()
				.method("POST")
				.uri("/auth/sign-out")
				.header(header::ORIGIN, "https://notes.example")
				.header(header::COOKIE, format!("__Host-session={cookie}"))
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert!(out.status().is_success());
	let signed_out = events(&db, ada_id)
		.await
		.into_iter()
		.rfind(|event| event.kind == EventKind::SignedOut)
		.unwrap();
	assert_eq!(signed_out.actor_name.as_deref(), Some(NAME));
}

#[tokio::test]
async fn only_an_app_that_trusts_a_platform_takes_its_tokens() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let cloud = Cloud::new();
	let token = cloud.token("read", |_| {});

	// With operators of its own, the routes are there, but refuse it.
	let own = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.roles::<Staff>()
		.provider_http(cloud.clone())
		.build()
		.unwrap();
	assert!(!own.has_platform());
	let router = Router::new().merge(own.router()).layer(own.layer());
	assert_eq!(
		refused(
			&call(
				&router,
				"GET",
				"/auth/operator/accounts",
				Some(&token),
				None
			)
			.await
		),
		(401, Some("platform_token"))
	);

	// With a platform and no operators of its own, the routes are there
	// for it alone.
	let hosted = Auth::builder(&db, Keys::single("test", [9; 32]))
		.mailer(mailbox.clone())
		.provider_http(cloud.clone())
		.platform(platform())
		.build()
		.unwrap();
	assert!(!hosted.has_operators());
	let router = Router::new().merge(hosted.router()).layer(hosted.layer());
	assert_eq!(
		call(
			&router,
			"GET",
			"/auth/operator/accounts",
			Some(&token),
			None
		)
		.await
		.0,
		200
	);
	assert_eq!(
		call(&router, "GET", "/auth/operator/accounts", None, None)
			.await
			.0,
		401
	);
	let (status, summary) = call(
		&router,
		"GET",
		"/auth/operator/summary",
		Some(&cloud.token("read", |_| {})),
		None,
	)
	.await;
	assert_eq!(status, 200);
	let summary: AuthSummary = serde_json::from_value(summary).unwrap();

	assert_eq!((summary.accounts, summary.days), (0, 30));

	// A platform needs its audience and name, and an issuer at `https`.
	for platform in [
		Platform {
			audience: " ".into(),
			..platform()
		},
		Platform {
			name: String::new(),
			..platform()
		},
		Platform {
			issuer: "http://cloud.example".into(),
			..platform()
		},
	] {
		assert!(matches!(
			Auth::builder(&db, Keys::single("test", [9; 32]))
				.mailer(mailbox.clone())
				.platform(platform)
				.build(),
			Err(AuthError::Config(_))
		));
	}
}

#[cfg(feature = "organizations")]
#[tokio::test]
async fn the_platform_fixes_organizations_and_the_trail_names_who() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let cloud = Cloud::new();
		let auth = Auth::builder(&db, Keys::single("test", [9; 32]))
			.mailer(mailbox.clone())
			.origin("https://notes.example")
			.provider_http(cloud.clone())
			.platform(platform())
			.organizations(leptoskit_auth::OrganizationOptions::default())
			.build()
			.unwrap();
		let ada = sign_in(&auth, &mailbox, "ada@example.com").await;
		let grace = sign_in(&auth, &mailbox, "grace@example.org").await;
		let grace_id = grace.session.account_id;
		let acme = auth
			.create_organization(
				&ada.signed_in(),
				&leptoskit_auth::CreateOrganization {
					name: "Acme".into(),
					slug: None,
				},
				&request(),
			)
			.await
			.unwrap()
			.id;

		let invitation = auth
			.invite(
				&ada.signed_in(),
				acme,
				&leptoskit_auth::InviteMember {
					email: "grace@example.org".into(),
					role: None,
				},
				&request(),
			)
			.await
			.unwrap();
		auth.accept_invitation_by_id(&grace.signed_in(), invitation.id, &request())
			.await
			.unwrap();
		let router = Router::new().merge(auth.router()).layer(auth.layer());
		let base = format!("/auth/operator/organizations/{acme}");
		let named = async |kind: EventKind| {
			let event = Event::query()
				.filter(|event| event.kind.eq(kind))
				.first(&db.system("test: read events"))
				.await
				.unwrap()
				.unwrap();
			assert_eq!(event.actor_id, None, "{kind:?}");
			assert_eq!(event.actor_name.as_deref(), Some(NAME), "{kind:?}");
			event
		};

		let (status, found) = call(
			&router,
			"GET",
			"/auth/operator/organizations?q=acme",
			Some(&cloud.token("read", |_| {})),
			None,
		)
		.await;
		assert_eq!(status, 200);
		assert_eq!(found[0]["id"], json!(acme));

		// Reading lets it change nothing.
		let role = format!("{base}/members/{grace_id}/role");
		let owner = Some(json!({ "role": "owner" }));
		assert_eq!(
			refused(
				&call(
					&router,
					"POST",
					&role,
					Some(&cloud.token("read", |_| {})),
					owner.clone(),
				)
				.await
			),
			(401, Some("platform_token"))
		);

		let (status, member) = call(
			&router,
			"POST",
			&role,
			Some(&cloud.token("manage_members", |_| {})),
			owner,
		)
		.await;
		assert_eq!((status, member["role"].as_str()), (200, Some("owner")));
		let changed = named(EventKind::OrganizationRoleChanged).await;
		assert_eq!(changed.account_id, Some(grace_id));

		// A setup link names neither the platform's person nor an account.
		let (status, made) = call(
			&router,
			"POST",
			&format!("{base}/setup-link"),
			Some(&cloud.token("manage_setup_links", |_| {})),
			Some(json!({ "parts": { "domains": true }, "email": "it@acme.example" })),
		)
		.await;
		assert_eq!(status, 200, "{made}");
		assert_eq!(made["setup"]["created_by"], Json::Null);
		assert!(mailbox.latest_to("it@acme.example").is_some());
		assert_eq!(named(EventKind::SetupLinkCreated).await.account_id, None);

		for (operation, action) in [
			("manage_setup_links", "setup-link/revoke"),
			("delete_organization", "delete"),
		] {
			assert_eq!(
				call(
					&router,
					"POST",
					&format!("{base}/{action}"),
					Some(&cloud.token(operation, |_| {})),
					None,
				)
				.await
				.0,
				204,
				"{action}"
			);
		}

		named(EventKind::SetupLinkRevoked).await;
		let deleted = named(EventKind::OrganizationDeleted).await;
		assert_eq!(deleted.detail.as_deref(), Some("Acme"));
		assert_eq!(auth.organization_role(grace_id, acme).await.unwrap(), None);
	}
}
