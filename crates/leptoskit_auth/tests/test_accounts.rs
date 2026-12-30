//! Integration tests for synthetic test accounts, `TestInterceptMailer`,
//! `auth.test_accounts` isolation, bounded sessions, and platform-signed
//! `/auth/test/*` routes.

#![cfg(all(
	feature = "sqlite",
	feature = "axum",
	feature = "platform",
	feature = "password"
))]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::CleanupRunResult;
use leptoskit_auth::CreatedTestAccount;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::OnDeleteAccount;
use leptoskit_auth::OnSignUp;
use leptoskit_auth::PLATFORM_HEADER;
use leptoskit_auth::PasswordOptions;
use leptoskit_auth::Platform;
use leptoskit_auth::ProductionTestOptions;
use leptoskit_auth::Profile;
use leptoskit_auth::ProviderFuture;
use leptoskit_auth::ProviderHttp;
use leptoskit_auth::ProviderRequest;
use leptoskit_auth::ProviderResponse;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::Roles;
use leptoskit_auth::SessionToken;
use leptoskit_auth::TestAccountInfo;
use leptoskit_auth::TestAccountOptions;
use leptoskit_auth::TestAuthCapabilities;
use leptoskit_auth::TestEnvironmentKind;
use leptoskit_auth::TestInboxMessage;
use leptoskit_auth::TestRoles;
use leptoskit_auth::TestSignInResult;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Tx;
use ring::rand::SystemRandom;
use ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING;
use ring::signature::EcdsaKeyPair;
use ring::signature::KeyPair;
use serde_json::Value as Json;
use serde_json::json;
use tower::ServiceExt;

const ISSUER: &str = "https://cloud.example";
const AUDIENCE: &str = "env_staging_1";

static ROLE_STORE: std::sync::LazyLock<Mutex<HashMap<Id<Account>, Vec<String>>>> =
	std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static SIGN_UP_SEEN: std::sync::LazyLock<Mutex<Vec<Id<Account>>>> =
	std::sync::LazyLock::new(|| Mutex::new(Vec::new()));
static DELETED_SEEN: std::sync::LazyLock<Mutex<Vec<Id<Account>>>> =
	std::sync::LazyLock::new(|| Mutex::new(Vec::new()));

struct TestHooks;

impl OnSignUp for TestHooks {
	fn on_sign_up(
		_tx: &Tx,
		account: Id<Account>,
		_profile: &Profile,
	) -> impl Future<Output = leptoskit_auth::Result<()>> {
		SIGN_UP_SEEN.lock().unwrap().push(account);
		std::future::ready(Ok(()))
	}
}

impl OnDeleteAccount for TestHooks {
	fn on_delete_account(
		_tx: &Tx,
		account: Id<Account>,
	) -> impl Future<Output = leptoskit_auth::Result<()>> {
		DELETED_SEEN.lock().unwrap().push(account);
		ROLE_STORE.lock().unwrap().remove(&account);
		std::future::ready(Ok(()))
	}
}

impl Roles for TestHooks {
	fn roles(
		_db: &Db,
		account: Id<Account>,
	) -> impl Future<Output = leptoskit_auth::Result<Vec<String>>> {
		std::future::ready(Ok(ROLE_STORE
			.lock()
			.unwrap()
			.get(&account)
			.cloned()
			.unwrap_or_default()))
	}
}

impl TestRoles for TestHooks {
	fn assign_test_roles(
		_tx: &Tx,
		account: Id<Account>,
		roles: &[String],
	) -> impl Future<Output = leptoskit_auth::Result<()>> {
		ROLE_STORE.lock().unwrap().insert(account, roles.to_vec());
		std::future::ready(Ok(()))
	}
}

#[derive(Clone)]
struct Cloud {
	key: Arc<EcdsaKeyPair>,
}

impl Cloud {
	fn new() -> Self {
		let rng = SystemRandom::new();
		let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
		let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
			.unwrap();
		Self { key: Arc::new(key) }
	}

	fn token(&self, operation: &str, change: impl FnOnce(&mut Json)) -> String {
		let now = leptoskit_db::now().timestamp();
		let mut claims = json!({
			"iss": ISSUER,
			"aud": AUDIENCE,
			"sub": "member_1",
			"name": "QA Bot",
			"iat": now,
			"exp": now + 120,
			"auth_time": now - 10,
			"jti": Id::<Account>::new().to_string(),
			"operation": operation,
		});
		change(&mut claims);
		let header = json!({ "alg": "ES256", "typ": "lk-platform+jwt", "kid": "cloud-1" });
		let input = format!(
			"{}.{}",
			URL_SAFE_NO_PAD.encode(header.to_string()),
			URL_SAFE_NO_PAD.encode(claims.to_string())
		);
		let sig = self
			.key
			.sign(&SystemRandom::new(), input.as_bytes())
			.unwrap();
		format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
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

async fn setup(
	kind: TestEnvironmentKind,
	env_name: &str,
	test_options: TestAccountOptions,
) -> (Db, Auth, Router, Cloud, Mailbox) {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	leptoskit_db::testing::create_tables(&db).await.unwrap();
	let cloud = Cloud::new();
	let real_mailbox = Mailbox::new();
	let auth = Auth::builder(&db, Keys::single("k1", [9; 32]))
		.app_name("UAT Demo")
		.origin("http://127.0.0.1:3000")
		.mailer(real_mailbox.clone())
		.passwords(PasswordOptions {
			min_length: 12,
			breach_check: false,
			confirm_new_devices: false,
		})
		.on_sign_up::<TestHooks>()
		.on_delete_account::<TestHooks>()
		.roles::<TestHooks>()
		.on_test_roles::<TestHooks>()
		.operator_roles(["admin"])
		.platform(Platform {
			issuer: ISSUER.into(),
			audience: AUDIENCE.into(),
			name: "LeptosKit Cloud".into(),
		})
		.provider_http(cloud.clone())
		.environment_kind(kind)
		.environment_name(env_name)
		.test_accounts(test_options)
		.build()
		.unwrap();
	let router = Router::new().merge(auth.router()).layer(auth.layer());
	(db, auth, router, cloud, real_mailbox)
}

async fn send(router: &Router, req: Request<Body>) -> (StatusCode, header::HeaderMap, Json) {
	let response = router.clone().oneshot(req).await.unwrap();
	let status = response.status();
	let headers = response.headers().clone();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	let json = if bytes.is_empty() {
		Json::Null
	} else {
		serde_json::from_slice(&bytes)
			.unwrap_or_else(|_| Json::String(String::from_utf8_lossy(&bytes).into_owned()))
	};
	(status, headers, json)
}

fn platform_get(path: &str, token: &str) -> Request<Body> {
	Request::builder()
		.method("GET")
		.uri(path)
		.header(PLATFORM_HEADER, token)
		.body(Body::empty())
		.unwrap()
}

#[expect(
	clippy::needless_pass_by_value,
	reason = "ergonomic test helper accepting json!(...) literals directly"
)]
fn platform_post(path: &str, token: &str, body: Json) -> Request<Body> {
	Request::builder()
		.method("POST")
		.uri(path)
		.header(PLATFORM_HEADER, token)
		.header(header::CONTENT_TYPE, "application/json")
		.body(Body::from(body.to_string()))
		.unwrap()
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end lifecycle test covering real user isolation, mailbox capture, sign-in, and cleanup"
)]
async fn staging_lifecycle_mailbox_capture_and_real_user_isolation() {
	let (db, auth, router, cloud, real_mailbox) = setup(
		TestEnvironmentKind::Staging,
		"staging",
		TestAccountOptions::default(),
	)
	.await;

	// 1. Create a REAL customer account and verify real user emails pass
	//    through to the real mailer without being intercepted.
	let real_account_id = leptoskit_auth::ensure_verified_email_account(
		&db.system("test"),
		&leptoskit_db::Email::parse("alice@real.example").unwrap(),
	)
	.await
	.unwrap();
	auth.send_email_code("alice@real.example", &RequestInfo::default())
		.await
		.unwrap();
	let real_mail = real_mailbox.messages();
	assert_eq!(
		real_mail.len(),
		1,
		"real user email must pass through to real mailer"
	);

	// 2. Check capabilities.
	let (status, _, body) = send(
		&router,
		platform_get(
			"/auth/test/capabilities",
			&cloud.token("test_read", |c| {
				c["env_kind"] = json!("staging");
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let caps: TestAuthCapabilities = serde_json::from_value(body).unwrap();
	assert!(caps.enabled);
	assert_eq!(caps.environment_kind, TestEnvironmentKind::Staging);
	assert_eq!(caps.environment_name.as_deref(), Some("staging"));
	assert!(caps.passwords_enabled);
	assert!(caps.test_roles_hook);
	assert!(!caps.production_canary_allowed);

	// 3. Create synthetic test account with password, role, and sign_in = both.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("staging");
			}),
			json!({
				"email": "buyer@test.invalid",
				"name": "Buyer One",
				"password": "correct horse battery staple",
				"roles": ["member"],
				"run_id": "run-uat-1",
				"tag": "checkout",
				"ttl_minutes": 30,
				"sign_in": "both",
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::CREATED, "{body}");
	let created: CreatedTestAccount = serde_json::from_value(body).unwrap();
	assert_eq!(created.account.email, "buyer@test.invalid");
	assert_eq!(created.account.run_id, "run-uat-1");
	assert_eq!(created.account.roles, vec!["member"]);
	assert!(
		SIGN_UP_SEEN
			.lock()
			.unwrap()
			.contains(&created.account.account_id)
	);

	let sign_in = created.sign_in.expect("sign_in credentials");
	let bearer = sign_in.bearer_token.expect("bearer token");
	let link = sign_in.sign_in_url.expect("one-time sign-in link");

	// Bearer token resolves to the synthetic user.
	let resolved = auth
		.resolve(&SessionToken::new(bearer))
		.await
		.unwrap()
		.expect("active bearer session");
	assert_eq!(resolved.account, created.account.account_id);

	// One-time browser link rejects open redirects.
	let path_and_query = link.strip_prefix("http://127.0.0.1:3000").unwrap();
	let (status, _, _) = send(
		&router,
		Request::builder()
			.method("GET")
			.uri(format!("{path_and_query}&return_to=//evil.example/phish"))
			.body(Body::empty())
			.unwrap(),
	)
	.await;
	assert_eq!(status, StatusCode::BAD_REQUEST);

	// Valid relative return_to succeeds once, sets cookie, and refuses replay.
	let (status, headers, _) = send(
		&router,
		Request::builder()
			.method("GET")
			.uri(format!("{path_and_query}&return_to=/dashboard"))
			.body(Body::empty())
			.unwrap(),
	)
	.await;
	assert_eq!(status, StatusCode::SEE_OTHER);
	assert_eq!(headers.get(header::LOCATION).unwrap(), "/dashboard");
	assert!(headers.get(header::SET_COOKIE).is_some());
	assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");

	let (status, _, _) = send(
		&router,
		Request::builder()
			.method("GET")
			.uri(path_and_query)
			.body(Body::empty())
			.unwrap(),
	)
	.await;
	assert_eq!(
		status,
		StatusCode::BAD_REQUEST,
		"one-time sign-in link must not replay"
	);

	// 4. Emails sent to synthetic *.invalid account are captured in TestMailbox,
	//    NEVER hitting the underlying real mailer!
	auth.send_email_code("buyer@test.invalid", &RequestInfo::default())
		.await
		.unwrap();
	assert!(
		real_mailbox.latest_to("buyer@test.invalid").is_none(),
		"synthetic *.invalid mail must never reach real SMTP/mailer"
	);
	let (status, _, body) = send(
		&router,
		platform_get(
			&format!("/auth/test/users/{}/inbox", created.account.account_id),
			&cloud.token("test_read", |_| {}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let inbox: Vec<TestInboxMessage> = serde_json::from_value(body).unwrap();
	assert_eq!(inbox.len(), 1);
	assert_eq!(inbox[0].to, "buyer@test.invalid");

	// 5. Real user isolation: list_users never includes real accounts; sign-in,
	//    inbox, delete, and db_as_test_account all refuse real accounts!
	let (status, _, body) = send(
		&router,
		platform_get("/auth/test/users", &cloud.token("test_read", |_| {})),
	)
	.await;
	assert_eq!(status, StatusCode::OK);
	let listed: Vec<TestAccountInfo> = serde_json::from_value(body).unwrap();
	assert_eq!(listed.len(), 1);
	assert_eq!(listed[0].account_id, created.account.account_id);

	for (path, op) in [
		(
			format!("/auth/test/users/{real_account_id}/sign-in"),
			"test_sign_in_user",
		),
		(
			format!("/auth/test/users/{real_account_id}/delete"),
			"test_delete_user",
		),
	] {
		let (status, _, body) = send(
			&router,
			platform_post(&path, &cloud.token(op, |_| {}), json!({})),
		)
		.await;
		assert_eq!(
			status,
			StatusCode::FORBIDDEN,
			"{path} must refuse real user: {body}"
		);
		assert_eq!(body["error"], "test_refused");
	}
	let (status, _, body) = send(
		&router,
		platform_get(
			&format!("/auth/test/users/{real_account_id}/inbox"),
			&cloud.token("test_read", |_| {}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert!(auth.db_as_test_account(real_account_id).await.is_err());

	// 6. Operator role ban.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |_| {}),
			json!({ "roles": ["admin"] }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert_eq!(body["error"], "test_refused");

	// 7. Weak password rejected.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |_| {}),
			json!({ "password": "short" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
	assert_eq!(body["error"], "weak_password");

	// 8. Non-allowed email domain rejected.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |_| {}),
			json!({ "email": "someone@gmail.com" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert_eq!(body["error"], "test_refused");

	// 9. Cleanup by run_id deletes synthetic user, runs OnDeleteAccount, records
	//    TestAccountDeleted event, and leaves real account intact.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/runs/run-uat-1/cleanup",
			&cloud.token("test_cleanup_run", |_| {}),
			json!({}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let cleaned: CleanupRunResult = serde_json::from_value(body).unwrap();
	assert_eq!(cleaned.deleted_accounts, vec![created.account.account_id]);
	assert!(
		DELETED_SEEN
			.lock()
			.unwrap()
			.contains(&created.account.account_id)
	);
	assert!(
		Account::find(&db.system("test"), real_account_id)
			.await
			.unwrap()
			.is_some(),
		"real account must never be deleted by cleanup"
	);
	let events = Event::query()
		.filter(|e| e.kind.eq(EventKind::TestAccountDeleted))
		.all(&db.system("test"))
		.await
		.unwrap();
	assert!(!events.is_empty());
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "end-to-end production test covering default lock, canary opt-in, bounds, and single-use jti replay"
)]
async fn production_is_locked_by_default_and_enforces_canary_bounds_when_opted_in() {
	// A. Default production config (allow_canary = false) refuses all operations
	//    while still allowing read-only capabilities probe.
	let (_, _, router_locked, cloud_locked, _) = setup(
		TestEnvironmentKind::Production,
		"live",
		TestAccountOptions::default(),
	)
	.await;

	let (status, _, body) = send(
		&router_locked,
		platform_get(
			"/auth/test/capabilities",
			&cloud_locked.token("test_read", |c| {
				c["env_kind"] = json!("production");
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let caps: TestAuthCapabilities = serde_json::from_value(body).unwrap();
	assert!(!caps.enabled);
	assert!(!caps.production_canary_allowed);

	let (status, _, body) = send(
		&router_locked,
		platform_post(
			"/auth/test/users",
			&cloud_locked.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("trying without opt-in");
			}),
			json!({ "email": "canary@canary.invalid" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
	assert_eq!(body["error"], "test_refused");

	// B. Opted-in production (allow_canary = true) enforces env_kind match,
	//    reason requirement, domain intersection, allowed_roles, active user cap,
	//    and single-use jti replay protection.
	let (_db, auth, router, cloud, _) = setup(
		TestEnvironmentKind::Production,
		"live",
		TestAccountOptions {
			production: ProductionTestOptions {
				allow_canary: true,
				allowed_domains: vec!["canary.invalid".into(), "test.invalid".into()],
				allowed_roles: vec!["canary_reader".into()],
				max_active_users: 2,
				max_ttl_minutes: 30,
			},
			..TestAccountOptions::default()
		},
	)
	.await;

	// Claiming env_kind="staging" against a production container fails with 401!
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("staging");
				c["reason"] = json!("cross-env downgrade attempt");
			}),
			json!({ "email": "c1@canary.invalid" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

	// Missing reason fails in production.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
			}),
			json!({ "email": "c1@canary.invalid" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

	// Role outside production.allowed_roles fails.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("verify checkout #99");
			}),
			json!({ "email": "c1@canary.invalid", "roles": ["billing_editor"] }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

	// Domain intersection with Cloud test_policy restricts test.invalid out when Cloud allows only canary.invalid.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("verify checkout #99");
				c["test_policy"] = json!({
					"allowed_domains": ["canary.invalid"],
					"max_active_users": 1,
					"max_ttl_minutes": 15
				});
			}),
			json!({ "email": "c1@test.invalid" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

	// Valid canary create with single-use token succeeds, and replaying the exact
	// same token fails with 401!
	let single_use_token = cloud.token("test_create_user", |c| {
		c["env_kind"] = json!("production");
		c["reason"] = json!("verify checkout #99");
		c["test_policy"] = json!({
			"allowed_domains": ["canary.invalid"],
			"max_active_users": 1,
			"max_ttl_minutes": 15
		});
	});
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&single_use_token,
			json!({
				"email": "c1@canary.invalid",
				"roles": ["canary_reader"],
				"ttl_minutes": 999,
				"sign_in": "bearer"
			}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::CREATED, "{body}");
	let created: CreatedTestAccount = serde_json::from_value(body).unwrap();
	let bearer = created.sign_in.unwrap().bearer_token.unwrap();
	// TTL was clamped to 15 minutes (Cloud policy min app policy).
	let ttl_secs = (created.account.expires_at - created.account.created_at).num_seconds();
	assert!(ttl_secs <= 15 * 60 + 5, "ttl was not clamped: {ttl_secs}");

	// Replay fails with 401.
	let (status, _, _) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&single_use_token,
			json!({ "email": "c2@canary.invalid" }),
		),
	)
	.await;
	assert_eq!(
		status,
		StatusCode::UNAUTHORIZED,
		"replayed jti must be rejected"
	);

	// Active user cap (1 from Cloud policy) blocks a second canary user.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("second canary");
				c["test_policy"] = json!({
					"allowed_domains": ["canary.invalid"],
					"max_active_users": 1,
					"max_ttl_minutes": 15
				});
			}),
			json!({ "email": "c2@canary.invalid" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

	// Deleting the canary via HTTP immediately invalidates its live session and
	// frees the 1-user cap.
	let (status, _, _) = send(
		&router,
		platform_post(
			&format!("/auth/test/users/{}/delete", created.account.account_id),
			&cloud.token("test_delete_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("cleanup canary #99");
			}),
			json!({}),
		),
	)
	.await;
	assert_eq!(status, StatusCode::NO_CONTENT);
	assert!(
		auth.resolve(&SessionToken::new(bearer))
			.await
			.unwrap()
			.is_none(),
		"deleted canary session must stop resolving immediately"
	);

	// Verify signing in returns TestSignInResult cleanly on a newly created account.
	let (status, _, body) = send(
		&router,
		platform_post(
			"/auth/test/users",
			&cloud.token("test_create_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("fresh canary after delete");
			}),
			json!({ "email": "c3@canary.invalid", "sign_in": "none" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::CREATED, "{body}");
	let fresh: CreatedTestAccount = serde_json::from_value(body).unwrap();
	let (status, _, body) = send(
		&router,
		platform_post(
			&format!("/auth/test/users/{}/sign-in", fresh.account.account_id),
			&cloud.token("test_sign_in_user", |c| {
				c["env_kind"] = json!("production");
				c["reason"] = json!("mint fresh link");
			}),
			json!({ "mode": "link" }),
		),
	)
	.await;
	assert_eq!(status, StatusCode::OK, "{body}");
	let signed: TestSignInResult = serde_json::from_value(body).unwrap();
	assert!(signed.sign_in_url.is_some());
	assert!(signed.bearer_token.is_none());
}
