//! The remote client against a scripted server: what it sends, how it
//! signs and re-signs requests, when it sends again, and how it reads the
//! answers.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_query::BoxFuture;
use serde_json::json;

use super::Api;
use super::Args;
use super::CallOptions;
use super::ClientConfig;
use super::Credentials;
use super::Key;
use super::protocol::Http;
use super::protocol::HttpMethod;
use super::protocol::HttpRequest;
use super::protocol::HttpResponse;
use super::protocol::Remote;
use super::protocol::Unreachable;
use super::protocol::decode;
use crate::FnError;

/// Answers each request with the next scripted response, and keeps what it
/// was sent.
#[derive(Clone, Default)]
struct Script {
	answers: Arc<Mutex<VecDeque<Result<HttpResponse, FnError>>>>,
	sent: Arc<Mutex<Vec<HttpRequest>>>,
}

impl Script {
	fn answer(self, status: u16, body: &str) -> Self {
		self.answers.lock().unwrap().push_back(Ok(HttpResponse {
			status,
			body: bytes::Bytes::copy_from_slice(body.as_bytes()),
			etag: None,
		}));
		self
	}

	fn answer_with_etag(self, status: u16, body: &str, etag: Option<&str>) -> Self {
		self.answers.lock().unwrap().push_back(Ok(HttpResponse {
			status,
			body: bytes::Bytes::copy_from_slice(body.as_bytes()),
			etag: etag.map(str::to_owned),
		}));
		self
	}

	fn drop_connection(self) -> Self {
		self.answers
			.lock()
			.unwrap()
			.push_back(Err(FnError::Network("reset".to_owned())));
		self
	}

	fn sent(&self) -> Vec<HttpRequest> {
		self.sent.lock().unwrap().clone()
	}
}

impl Http for Script {
	fn send(&self, request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>> {
		self.sent.lock().unwrap().push(request);
		let answer = self
			.answers
			.lock()
			.unwrap()
			.pop_front()
			.expect("a scripted answer");
		Box::pin(std::future::ready(answer))
	}
}

#[cfg(all(feature = "server", feature = "sqlite"))]
mod configured_roundtrip {
	use http_body_util::BodyExt as _;
	use tower::ServiceExt as _;

	use super::*;

	#[crate::query(crate = "crate")]
	async fn remote_mount_count(_cx: &crate::QueryCx) -> crate::Result<u32> {
		Ok(3)
	}

	#[derive(Clone)]
	struct RouterHttp(axum::Router);

	impl Http for RouterHttp {
		fn send(&self, request: HttpRequest) -> BoxFuture<'static, Result<HttpResponse, FnError>> {
			let router = self.0.clone();
			Box::pin(async move {
				let mut builder = match request.method {
					HttpMethod::Get => http::Request::get(&request.url),
					HttpMethod::Post => http::Request::post(&request.url),
				};
				for (name, value) in request.headers() {
					builder = builder.header(name, value);
				}

				let response = router
					.oneshot(builder.body(axum::body::Body::from(request.body)).unwrap())
					.await
					.unwrap();
				let status = response.status().as_u16();
				let etag = response
					.headers()
					.get(http::header::ETAG)
					.and_then(|value| value.to_str().ok())
					.map(str::to_owned);
				let body = response.into_body().collect().await.unwrap().to_bytes();
				Ok(HttpResponse { status, body, etag })
			})
		}
	}

	#[tokio::test]
	async fn protocol_headerless_client_accepts_an_old_server_without_advertising() {
		let old = axum::Router::new().route(
			"/rpc/count",
			axum::routing::post(|headers: http::HeaderMap| async move {
				assert!(!headers.contains_key(crate::protocol::REQUEST));
				"3"
			}),
		);
		let client = Remote::new(ClientConfig::new(), NonZeroU32::MIN, RouterHttp(old));
		assert_eq!(
			client.call("count", json!({}), Key::None).await.unwrap(),
			json!(3)
		);
	}

	#[tokio::test]
	async fn generated_operation_round_trips_through_a_configured_server() {
		let db = leptoskit_db::testing::sqlite().await;
		let config = leptoskit_config::RpcConfig {
			path: "/gateway".to_owned(),
			..leptoskit_config::RpcConfig::default()
		};
		let router = crate::server::Server::new(db).rpc_config(&config).router();
		let client = Remote::new(
			ClientConfig::new().rpc_path(&config.path),
			NonZeroU32::MIN,
			RouterHttp(router),
		);
		let arguments = serde_json::to_value(RemoteMountCount {}).unwrap();
		let result = client
			.call(
				<RemoteMountCount as crate::Operation>::NAME,
				arguments,
				Key::None,
			)
			.await
			.unwrap();
		assert_eq!(result, json!(3));

		// Also verify end-to-end LKW v1 binary wire negotiation and decoding.
		let wire_config = leptoskit_config::RpcConfig {
			path: "/gateway".to_owned(),
			transports: vec!["json".to_owned(), "wire".to_owned()],
			..leptoskit_config::RpcConfig::default()
		};
		let wire_db = leptoskit_db::testing::sqlite().await;
		let wire_router = crate::server::Server::new(wire_db)
			.rpc_config(&wire_config)
			.router();
		let wire_client = Remote::new(
			ClientConfig::new().rpc_path(&wire_config.path).wire_lz4(),
			NonZeroU32::MIN,
			RouterHttp(wire_router),
		);
		let args = bytes::Bytes::from(leptoskit_wire::to_bytes(&RemoteMountCount {}).unwrap());
		let raw = wire_client
			.call_wire(
				<RemoteMountCount as crate::Operation>::NAME,
				args,
				Key::None,
			)
			.await
			.unwrap();
		let decoded: u32 = leptoskit_wire::from_bytes(&raw).unwrap();
		assert_eq!(decoded, 3);
	}
}

/// A bearer token that renews once after a `401`.
struct Token {
	current: Mutex<String>,
	renewals: Mutex<u32>,
}

impl Credentials for Token {
	fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>> {
		let header = format!("Bearer {}", self.current.lock().unwrap());
		Box::pin(std::future::ready(Ok(Some(header))))
	}

	fn refused(&self, _sent: Option<String>) -> BoxFuture<'_, Result<bool, FnError>> {
		let mut renewals = self.renewals.lock().unwrap();
		*renewals += 1;
		*self.current.lock().unwrap() = "fresh".to_owned();
		Box::pin(std::future::ready(Ok(*renewals == 1)))
	}
}

fn remote(script: &Script, config: ClientConfig) -> Remote<Script> {
	Remote::new(config, NonZeroU32::MIN, script.clone())
}

#[tokio::test]
async fn calls_post_the_arguments_to_the_operations_route() {
	let script = Script::default().answer(200, r#"["milk"]"#);
	let client = remote(
		&script,
		ClientConfig::new().origin("https://notes.example/"),
	);
	let value = client
		.call("notes", json!({ "starting": "m" }), Key::None)
		.await
		.unwrap();
	assert_eq!(value, json!(["milk"]));

	let sent = script.sent();
	assert_eq!(sent.len(), 1);
	assert_eq!(sent[0].url, "https://notes.example/rpc/notes");
	assert_eq!(sent[0].body.as_ref(), br#"{"starting":"m"}"#);
	assert_eq!(
		sent[0].headers(),
		[
			("accept", "application/json"),
			("content-type", "application/json"),
		]
	);
}

#[tokio::test]
async fn protocol_opt_in_never_replays_a_write_after_an_error() {
	let refusal = crate::Error::refused(crate::protocol::UNSUPPORTED, "unsupported").to_wire();
	for script in [
		Script::default().answer(409, &refusal),
		Script::default().answer(500, "ServerError|failed"),
		Script::default().answer(401, "ServerError|expired"),
		Script::default().answer(200, "broken JSON"),
		Script::default().drop_connection(),
	] {
		let config = ClientConfig::new().credentials(Token {
			current: Mutex::new("stale".to_owned()),
			renewals: Mutex::new(0),
		});
		let client = Remote::new(config, NonZeroU32::new(2).unwrap(), script.clone());
		assert!(
			client
				.call("write", json!({}), Key::Given("key".into()))
				.await
				.is_err()
		);
		let sent = script.sent();
		assert_eq!(sent.len(), 1);
		assert!(sent[0].headers().contains(&("leptoskit-protocol", "2")));
	}
}

#[tokio::test]
async fn protocol_error_does_not_trigger_a_v1_retry_or_a_wire_downgrade() {
	let refusal = crate::Error::refused(crate::protocol::UNSUPPORTED, "unsupported").to_wire();
	let script = Script::default().answer(409, &refusal);
	let client = remote(&script, ClientConfig::new());
	let error = client
		.call("write", json!({}), Key::Fresh)
		.await
		.unwrap_err();
	assert_eq!(error.code(), Some(crate::protocol::UNSUPPORTED));
	assert_eq!(script.sent().len(), 1);

	let script = Script::default().answer(409, &refusal);
	let client = Remote::new(
		ClientConfig::new().wire(),
		NonZeroU32::new(3).unwrap(),
		script.clone(),
	);
	let error = client
		.call_wire("write", bytes::Bytes::new(), Key::Fresh)
		.await
		.unwrap_err();
	assert_eq!(error.code(), Some(crate::protocol::UNSUPPORTED));
	let sent = script.sent();
	assert_eq!(sent.len(), 1);
	assert!(sent[0].headers().contains(&(crate::protocol::REQUEST, "3")));
	assert_eq!(sent[0].content_type, crate::WIRE_CONTENT_TYPE);
}

#[tokio::test]
async fn a_configured_rpc_path_moves_the_operations_route() {
	let script = Script::default().answer(200, "3");
	let client = remote(&script, ClientConfig::new().rpc_path("/gateway"));
	client.call("count", json!({}), Key::None).await.unwrap();
	assert_eq!(script.sent()[0].url, "/gateway/count");

	// Slashes around the value name the same mount, whichever way they lean.
	let script = Script::default().answer(200, "3");
	let client = remote(
		&script,
		ClientConfig::new()
			.origin("https://app.example/")
			.rpc_path("ops/v1/"),
	);
	client.call("count", json!({}), Key::None).await.unwrap();
	assert_eq!(script.sent()[0].url, "https://app.example/ops/v1/count");

	// The default keeps the route every app has served.
	let script = Script::default().answer(200, "3");
	let client = remote(&script, ClientConfig::new().origin("https://app.example"));
	client.call("count", json!({}), Key::None).await.unwrap();
	assert_eq!(script.sent()[0].url, "https://app.example/rpc/count");
}

#[tokio::test]
async fn credentials_sign_requests_and_renew_after_a_refusal() {
	let token = Arc::new(Token {
		current: Mutex::new("stale".to_owned()),
		renewals: Mutex::new(0),
	});
	let script = Script::default()
		.answer(401, "ServerError|expired")
		.answer(200, "1")
		.answer(401, "ServerError|expired");
	let client = remote(
		&script,
		ClientConfig {
			credentials: Some(token.clone()),
			..ClientConfig::default()
		},
	);

	assert_eq!(
		client.call("count", json!({}), Key::None).await.unwrap(),
		json!(1)
	);
	let sent = script.sent();
	assert_eq!(sent[0].authorization.as_deref(), Some("Bearer stale"));
	assert_eq!(sent[1].authorization.as_deref(), Some("Bearer fresh"));
	assert_eq!(sent[1].url, "/rpc/count");

	// A second refusal that renewing can't fix reaches the caller.
	assert_eq!(
		client.call("count", json!({}), Key::None).await,
		Err(FnError::Server("expired".to_owned()))
	);
	assert_eq!(*token.renewals.lock().unwrap(), 2);
}

#[tokio::test]
async fn a_keyed_call_is_sent_again_with_the_same_key_when_the_network_drops_it() {
	let script = Script::default()
		.drop_connection()
		.drop_connection()
		.answer(200, r#""id-1""#);
	let client = remote(&script, ClientConfig::new());
	let value = client
		.call(
			"add_note",
			json!({ "title": "milk" }),
			Key::Given("k".to_owned()),
		)
		.await
		.unwrap();
	assert_eq!(value, json!("id-1"));
	let sent = script.sent();
	assert_eq!(sent.len(), 3);
	assert!(
		sent.iter()
			.all(|request| request.idempotency_key.as_deref() == Some("k"))
	);
	assert!(sent[0].headers().contains(&("idempotency-key", "k")));

	// Without a key, a dropped call isn't sent again: it might have run.
	let script = Script::default().drop_connection();
	let client = remote(&script, ClientConfig::new());
	assert!(matches!(
		client.call("add_note", json!({}), Key::None).await,
		Err(FnError::Network(_))
	));
	assert_eq!(script.sent().len(), 1);
}

#[test]
fn answers_decode_as_values_or_classified_errors() {
	let response = |status: u16, body: &str| HttpResponse {
		status,
		body: bytes::Bytes::copy_from_slice(body.as_bytes()),
		etag: None,
	};
	assert_eq!(decode(&response(200, "")), Ok(json!(null)));
	assert_eq!(decode(&response(200, "[1]")), Ok(json!([1])));
	assert!(matches!(
		decode(&response(200, "{")),
		Err(FnError::Decode(_))
	));
	assert_eq!(
		decode(&response(400, "Args|too long")),
		Err(FnError::Invalid("too long".to_owned()))
	);
	assert_eq!(
		decode(&response(404, " ")),
		Err(FnError::Other("the server answered HTTP 404".to_owned()))
	);
}

#[tokio::test]
async fn a_build_with_no_way_to_the_server_says_so() {
	let client = Remote::new(ClientConfig::new(), NonZeroU32::MIN, Unreachable);
	let error = client
		.call("notes", json!({}), Key::None)
		.await
		.unwrap_err();
	assert!(error.message().contains("`web` feature"), "{error}");
}

#[test]
fn config_and_options_build_up() {
	let config = ClientConfig::new()
		.origin("https://a.example")
		.credentials(Token {
			current: Mutex::new(String::new()),
			renewals: Mutex::new(0),
		});
	assert_eq!(config.origin.as_deref(), Some("https://a.example"));
	assert!(format!("{config:?}").contains("credentials: true"));
	assert_eq!(
		CallOptions::new().idempotency_key("k").idempotency_key,
		Some("k".to_owned())
	);
}

/// A server build without a database can't run queries, so it has no
/// context to give one.
#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Search {
	text: String,
	score: f64,
}

#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
impl crate::Operation for Search {
	#[cfg(feature = "server")]
	type Context = crate::QueryCx;
	type Output = Vec<String>;

	const KIND: crate::Kind = crate::Kind::Query;
	const NAME: &'static str = "search";

	#[cfg(feature = "server")]
	fn run(self, _cx: &crate::QueryCx) -> impl Future<Output = crate::Result<Vec<String>>> + Send {
		std::future::ready(Ok(vec![self.text]))
	}
}

#[cfg(any(not(feature = "server"), feature = "postgres", feature = "sqlite"))]
#[test]
fn query_keys_compare_by_their_arguments() {
	use std::hash::BuildHasher;

	let key = |text: &str| {
		Args::new(Search {
			text: text.to_owned(),
			score: 0.5,
		})
	};
	let state = std::collections::hash_map::RandomState::new();
	assert_eq!(key("a"), key("a"));
	assert_ne!(key("a"), key("b"));
	assert_eq!(state.hash_one(key("a")), state.hash_one(key("a")));
	assert_eq!(format!("{:?}", key("a")), r#"{"text":"a","score":0.5}"#);
	let cloned = key("c").clone();
	assert_eq!(cloned.get().text, "c");

	assert_eq!(Args::from(cloned.into_inner()), key("c"));
	assert_eq!(
		super::query_scope::<Search>().name(),
		"rpc:search",
		"scopes are named after the operation, so the browser picks up the server's data"
	);
	let _ = super::mutation_scope::<Search>();
}

/// A page for something that isn't there, or isn't yours, says so at once.
#[test]
fn a_query_asks_again_only_when_the_answer_may_change() {
	use leptoskit_query::QueryDefaults;
	use leptoskit_query::ResolvedQueryOptions;

	let scope = super::query_scope::<Search>();
	let browser = ResolvedQueryOptions::resolve(&QueryDefaults::new(), scope.options(), false);

	for error in [
		FnError::Refused {
			status: 404,
			code: "note_not_found".to_owned(),
			message: "There's no such note.".to_owned(),
			retry_after: None,
		},
		FnError::Invalid("bad arguments".to_owned()),
		FnError::from_wire("ServerError|project_not_found: there's no such project"),
	] {
		assert!(!browser.retry.should_retry(0, &error), "{error:?}");
	}

	for error in [
		FnError::Network("offline".to_owned()),
		FnError::Other("the gateway answered 502".to_owned()),
	] {
		assert!(browser.retry.should_retry(0, &error), "{error:?}");
	}
}

#[tokio::test]
async fn keys_are_long_random_and_fresh() {
	let first = Key::Fresh.resolve().await.unwrap();
	let second = Key::Fresh.resolve().await.unwrap();
	assert_eq!(Key::None.resolve().await, None);
	assert_eq!(first.len(), 32);
	assert!(first.chars().all(|character| character.is_ascii_hexdigit()));
	assert_ne!(first, second);
}

#[cfg(all(feature = "services", not(target_arch = "wasm32")))]
#[tokio::test]
async fn protocol_service_clients_keep_their_generation_across_reconfiguration() {
	use super::services;

	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	let router = axum::Router::new().route(
		"/_leptoskit/services/echo/rpc/version",
		axum::routing::post(|headers: http::HeaderMap| async move {
			axum::Json(
				headers
					.get(crate::protocol::REQUEST)
					.map(|v| v.to_str().unwrap().to_owned()),
			)
		}),
	);
	let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
	let caller = || services::as_app_at("echo", url.clone(), "test".into());

	super::configure_http_protocol(ClientConfig::new(), 2).unwrap();
	let cached = services::api("echo");
	assert!(super::configure_http_protocol(ClientConfig::new(), 0).is_err());
	assert!(Arc::ptr_eq(&cached, &services::api("echo")));
	let v2 = caller();
	super::configure(ClientConfig::new());
	assert!(!Arc::ptr_eq(&cached, &services::api("echo")));
	let v1 = caller();

	for (api, expected) in [(v2, json!("2")), (v1, json!(null))] {
		assert_eq!(
			api.call("version", json!({}), Key::None).await.unwrap(),
			expected
		);
	}

	server.abort();
}

/// A server's client for a service: where it sends, and how it signs.
#[tokio::test]
async fn a_server_calls_a_service_at_its_url_anonymously_unless_as_the_app() {
	use super::services::FromEnvironment;

	let lookup = |name: &str| match name {
		"LEPTOSKIT_SERVICE_EVENT_STORE_URL" => Some("http://127.0.0.1:3100/".to_owned()),
		"LEPTOSKIT_SERVICE_EVENT_STORE_TOKEN" => Some("t0k3n".to_owned()),
		_ => None,
	};

	// What `call`, the query scopes and the server's rendering send: no
	// token, though the server has one, so a page only ever renders what
	// the browser could fetch itself.
	let script = Script::default().answer(200, r#""pong""#);
	let client = FromEnvironment::new("event-store", NonZeroU32::MIN, script.clone(), lookup);
	let value = client
		.call("ping", json!({ "word": "hi" }), Key::None)
		.await
		.unwrap();
	assert_eq!(value, json!("pong"));
	let sent = script.sent();
	assert_eq!(
		sent[0].url,
		"http://127.0.0.1:3100/_leptoskit/services/event-store/rpc/ping"
	);
	assert_eq!(sent[0].authorization, None, "anonymous by default");

	// `call_as_app`: signed with the service's token.
	let script = Script::default().answer(200, r#""pong""#);
	let as_app = FromEnvironment::new("event-store", NonZeroU32::MIN, script.clone(), lookup)
		.signed_as_app();
	as_app.call("ping", json!({}), Key::None).await.unwrap();
	assert_eq!(
		script.sent()[0].authorization.as_deref(),
		Some("Bearer t0k3n")
	);

	// As the app without a token: refused before anything is sent.
	let script = Script::default();
	let tokenless = FromEnvironment::new("cards", NonZeroU32::MIN, script.clone(), |name| {
		(name == "LEPTOSKIT_SERVICE_CARDS_URL").then(|| "http://cards:1".to_owned())
	})
	.signed_as_app();
	let error = tokenless
		.call("count", json!({}), Key::None)
		.await
		.unwrap_err();
	assert!(
		error
			.message()
			.contains("LEPTOSKIT_SERVICE_CARDS_TOKEN isn't set"),
		"{error}"
	);
	assert_eq!(script.sent().len(), 0);

	let script = Script::default();
	let missing = FromEnvironment::new("cards", NonZeroU32::MIN, script.clone(), |_| {
		Some("  ".to_owned())
	});
	let error = missing
		.call("count", json!({}), Key::None)
		.await
		.unwrap_err();
	assert!(
		error
			.message()
			.contains("LEPTOSKIT_SERVICE_CARDS_URL isn't set"),
		"{error}"
	);
	assert_eq!(script.sent().len(), 0, "nothing is sent without a URL");
}

/// What the browser and a native app sign a service's calls with: the
/// person's token for that service, from the app, kept until the sign-in
/// changes. One test, because the sign-in's generation is the process's.
#[tokio::test]
async fn a_service_is_signed_with_the_persons_token_for_it_until_the_sign_in_changes() {
	use super::services::IdentityToken;
	use super::services::forget_identities;

	let app = Script::default()
		.answer(200, r#"{"token":"lkid1.first","expires_in":300}"#)
		.answer(200, r#"{"token":"lkid1.second","expires_in":300}"#)
		.answer(200, "null")
		.answer(500, "ServerError|the app is down")
		.answer(200, r#"{"token":"lkid1.third","expires_in":300}"#);
	let api: Arc<dyn Api> = Arc::new(remote(
		&app,
		ClientConfig::new().origin("https://app.example"),
	));
	let token = IdentityToken::new("analytics", move || Arc::clone(&api));
	let first = Some("Bearer lkid1.first".to_owned());

	// The first call asks the app, through the app's own client, for this
	// service's token; the next one uses what it kept.
	assert_eq!(token.authorization().await, Ok(first.clone()));
	assert_eq!(token.authorization().await, Ok(first.clone()));
	let sent = app.sent();
	assert_eq!(sent.len(), 1);
	assert_eq!(sent[0].url, "https://app.example/rpc/rpc.service_token");
	assert_eq!(
		serde_json::from_slice::<serde_json::Value>(&sent[0].body).unwrap(),
		json!({ "service": "analytics" })
	);

	// The service refused it, or its live connection asked for a new one:
	// the app is asked again, and the call is worth sending again.
	assert_eq!(token.refused(first.clone()).await, Ok(true));
	assert_eq!(
		token.authorization().await,
		Ok(Some("Bearer lkid1.second".to_owned()))
	);
	// Another call refused with the old token just sends again.
	assert_eq!(token.refused(first).await, Ok(true));
	assert_eq!(app.sent().len(), 2);

	// Signing out forgets it, and the app has nothing for nobody: calls go
	// anonymously, without asking each time, and a service refusing an
	// anonymous call doesn't ask again either.
	forget_identities();
	assert_eq!(token.authorization().await, Ok(None));
	assert_eq!(token.authorization().await, Ok(None));
	assert_eq!(token.refused(None).await, Ok(false));
	assert_eq!(app.sent().len(), 3);

	// When the app can't be asked, the call goes anonymously too, never
	// failing and never more than anonymous; it asks again seconds later,
	// not minutes.
	forget_identities();
	assert_eq!(token.authorization().await, Ok(None));
	assert_eq!(app.sent().len(), 4);
	assert_eq!(token.authorization().await, Ok(None));
	assert_eq!(app.sent().len(), 4, "it waits before asking again");
	tokio::time::sleep(std::time::Duration::from_millis(2_100)).await;
	assert_eq!(
		token.authorization().await,
		Ok(Some("Bearer lkid1.third".to_owned()))
	);
	assert_eq!(app.sent().len(), 5);

	// Calls that need a token at once wait for one answer between them.
	let slow = Arc::new(Slow::default());
	let api = Arc::clone(&slow);
	let token = IdentityToken::new("analytics", move || Arc::clone(&api) as Arc<dyn Api>);
	let (a, b, c) = futures::join!(
		token.authorization(),
		token.authorization(),
		token.authorization()
	);
	assert_eq!((a.clone(), b, c), (a.clone(), a.clone(), a));
	assert_eq!(
		slow.calls.load(std::sync::atomic::Ordering::SeqCst),
		1,
		"one question for all three"
	);
}

/// An app that takes a moment to answer with a token, and counts how often
/// it's asked.
#[derive(Default)]
struct Slow {
	calls: std::sync::atomic::AtomicU32,
}

impl Api for Slow {
	fn call(
		&self,
		_name: &'static str,
		_arguments: serde_json::Value,
		_key: Key,
	) -> BoxFuture<'static, Result<serde_json::Value, FnError>> {
		self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
		Box::pin(async {
			tokio::time::sleep(std::time::Duration::from_millis(50)).await;
			Ok(json!({ "token": "lkid1.slow", "expires_in": 300 }))
		})
	}
}

#[tokio::test]
async fn a_browser_or_native_app_calls_a_service_on_the_apps_origin() {
	use super::services::at_service;
	use super::services::service_origin;

	// In the browser: the page's own origin, with the cookie and no token.
	let script = Script::default().answer(200, "1");
	let browser = remote(&script, at_service(&ClientConfig::new(), "analytics"));
	browser.call("capture", json!({}), Key::None).await.unwrap();
	assert_eq!(
		script.sent()[0].url,
		"/_leptoskit/services/analytics/rpc/capture"
	);

	// In a native app: the configured origin, and none of the app's own
	// credentials: the person's access token stays with the app.
	let token = Arc::new(Token {
		current: Mutex::new("person".to_owned()),
		renewals: Mutex::new(0),
	});
	let app = ClientConfig {
		credentials: Some(Arc::clone(&token) as Arc<dyn Credentials>),
		..ClientConfig::new()
			.origin("https://app.example")
			.offline_store(super::MemoryQueue::default())
	};
	let service = at_service(&app, "analytics");
	assert!(service.credentials.is_none());
	// The queue, where it's kept, and its status are the app's: a service's
	// live client never restores or saves them, and sends its mutations
	// over HTTP while its socket is down.
	assert!(!service.offline_queue, "the offline queue is the app's own");
	assert!(service.offline_store.is_none());
	let script = Script::default().answer(401, "\"who are you?\"");
	let native = remote(&script, service);

	let _ = native.call("capture", json!({}), Key::None).await;
	assert_eq!(
		script.sent()[0].url,
		"https://app.example/_leptoskit/services/analytics/rpc/capture"
	);
	assert_eq!(script.sent()[0].authorization, None);
	assert_eq!(script.sent().len(), 1, "a service's 401 renews nothing");
	assert_eq!(
		*token.renewals.lock().unwrap(),
		0,
		"the app's credentials are never asked to renew for a service"
	);

	// Credentials the app names for the service go to that service only.
	let mut app = app;
	app.service_credentials.insert(
		"analytics".to_owned(),
		Arc::clone(&token) as Arc<dyn Credentials>,
	);
	let script = Script::default().answer(200, "1");
	remote(&script, at_service(&app, "analytics"))
		.call("capture", json!({}), Key::None)
		.await
		.unwrap();
	assert_eq!(
		script.sent()[0].authorization.as_deref(),
		Some("Bearer person")
	);
	assert!(at_service(&app, "search").credentials.is_none());

	assert_eq!(
		service_origin(None, "analytics"),
		"/_leptoskit/services/analytics"
	);
	assert_eq!(
		service_origin(Some("https://app.example/"), "analytics"),
		"https://app.example/_leptoskit/services/analytics"
	);
}

#[tokio::test]
async fn query_calls_use_get_with_etag_304_cache_and_invalidate_on_reauth() {
	let script = Script::default()
		.answer_with_etag(200, "[\"one\"]", Some("W/\"abc123\""))
		.answer_with_etag(304, "", Some("W/\"abc123\""))
		.answer_with_etag(200, "[\"two\"]", Some("W/\"def456\""));
	let client = remote(&script, ClientConfig::new());

	// 1st call: GET without If-None-Match or Content-Type.
	let first = client
		.call_query("notes", json!({ "limit": 10 }))
		.await
		.unwrap();
	assert_eq!(first, json!(["one"]));
	let sent = script.sent();
	assert_eq!(sent[0].method, HttpMethod::Get);
	assert!(sent[0].url.starts_with("/rpc/notes?input="));
	assert_eq!(sent[0].if_none_match, None);
	assert!(sent[0].body.is_empty());
	assert!(
		!sent[0]
			.headers()
			.iter()
			.any(|(name, _)| *name == "content-type"),
		"GET request must omit Content-Type"
	);

	// 2nd call: sends If-None-Match and serves cached body on 304.
	let second = client
		.call_query("notes", json!({ "limit": 10 }))
		.await
		.unwrap();
	assert_eq!(second, json!(["one"]));
	let sent = script.sent();
	assert_eq!(sent[1].if_none_match.as_deref(), Some("W/\"abc123\""));

	// Auth change invalidates cached ETag so the next call sends no If-None-Match.
	super::protocol::invalidate_http_cache();
	let third = client
		.call_query("notes", json!({ "limit": 10 }))
		.await
		.unwrap();
	assert_eq!(third, json!(["two"]));
	let sent = script.sent();
	assert_eq!(sent[2].if_none_match, None);
}

#[tokio::test]
async fn query_get_falls_back_to_post_on_405_and_oversized_url() {
	// 1. 405 from an older POST-only server falls back cleanly to POST.
	let script = Script::default().answer(405, "").answer(200, "\"ok\"");
	let client = remote(&script, ClientConfig::new());
	let value = client.call_query("legacy", json!({})).await.unwrap();
	assert_eq!(value, json!("ok"));
	let sent = script.sent();
	assert_eq!(sent.len(), 2);
	assert_eq!(sent[0].method, HttpMethod::Get);
	assert_eq!(sent[0].url, "/rpc/legacy");
	assert_eq!(sent[1].method, HttpMethod::Post);
	assert_eq!(sent[1].url, "/rpc/legacy");

	// 2. Oversized arguments exceed MAX_GET_URL_BYTES and go straight to POST.
	let script = Script::default().answer(200, "\"big\"");
	let client = remote(&script, ClientConfig::new());
	let huge = "x".repeat(3_000);
	let value = client
		.call_query("search", json!({ "q": huge }))
		.await
		.unwrap();
	assert_eq!(value, json!("big"));
	let sent = script.sent();
	assert_eq!(sent.len(), 1);
	assert_eq!(sent[0].method, HttpMethod::Post);
}
