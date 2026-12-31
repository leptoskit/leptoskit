//! LeptosKit's own notifications service, on a local port, sending through
//! its own Web Push code to the real internet. The only thing added is a
//! boundary that passes each request on unchanged and notes what Google said.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use leptoskit_notifications::MIGRATIONS;
use leptoskit_notifications::SERVICE;
use leptoskit_notifications::service;
use leptoskit_notifications::service::config;
use leptoskit_notifications::service::transport::Boundary;
use leptoskit_notifications::service::transport::HttpBoundary;
use leptoskit_notifications::service::transport::PushRuntime;
use leptoskit_notifications::service::transport::WireError;
use leptoskit_notifications::service::transport::WireRequest;
use leptoskit_notifications::service::transport::WireResponse;
use leptoskit_rpc::server::APP_CALLER;
use leptoskit_rpc::server::Anonymous;
use leptoskit_rpc::server::IDENTITY_LIFETIME;
use leptoskit_rpc::server::IdentityKey;
use leptoskit_rpc::server::ServiceCallers;
use ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING;
use ring::signature::EcdsaKeyPair;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

const BETWEEN_LOOKS: Duration = Duration::from_millis(100);
/// How long a send waits for Google's answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);

/// Where a P-256 PKCS#8 document keeps its scalar and its point.
const SCALAR: std::ops::Range<usize> = 36..68;
const POINT: std::ops::Range<usize> = 73..138;

/// Google's answer to one push: the HTTP status, and its words when it
/// refused.
#[derive(Clone, Debug)]
pub struct Said {
	pub status: u16,
	pub reason: String,
}

impl Said {
	pub fn accepted(&self) -> bool {
		(200..300).contains(&self.status)
	}

	/// Whether Google says there is nothing at this address, which it also
	/// says for some seconds about an address it has only just given out.
	pub fn gone(&self) -> bool {
		matches!(self.status, 404 | 410)
	}
}

impl std::fmt::Display for Said {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "{} {}", self.status, self.reason)
	}
}

struct Watching {
	inner: HttpBoundary,
	said: Arc<Mutex<Vec<Said>>>,
}

impl Boundary for Watching {
	fn post(
		&self,
		request: WireRequest,
	) -> Pin<Box<dyn Future<Output = Result<WireResponse, WireError>> + Send + '_>> {
		Box::pin(async move {
			let answer = self.inner.post(request).await;
			let said = match &answer {
				Ok(response) => Said {
					status: response.status,
					reason: String::from_utf8_lossy(&response.body)
						.trim()
						.chars()
						.take(200)
						.collect(),
				},
				Err(error) => Said {
					status: 0,
					reason: format!("no answer: {error:?}"),
				},
			};

			self.said.lock().expect("no one panics here").push(said);
			answer
		})
	}
}

pub struct Server {
	address: std::net::SocketAddr,
	token: String,
	said: Arc<Mutex<Vec<Said>>>,
	http: reqwest::Client,
	/// The person whose phone this is.
	person: Uuid,
	/// What the app registers with. The private half never leaves this
	/// process, and is gone when it ends.
	pub vapid_public: String,
}

impl Server {
	/// Starts a service with a pair of keys made here and now.
	pub async fn start() -> Self {
		let pkcs8 = EcdsaKeyPair::generate_pkcs8(
			&ECDSA_P256_SHA256_FIXED_SIGNING,
			&ring::rand::SystemRandom::new(),
		)
		.expect("a key pair");
		let vapid_public = URL_SAFE_NO_PAD.encode(&pkcs8.as_ref()[POINT]);
		let config = config::PushConfig {
			web: Some(config::WebPushConfig {
				vapid_private_key: URL_SAFE_NO_PAD.encode(&pkcs8.as_ref()[SCALAR]),
				vapid_public_key: vapid_public.clone(),
				subject: "https://example.com/push-check".into(),
				extra_hosts: Vec::new(),
			}),
			..Default::default()
		};
		let said = Arc::new(Mutex::new(Vec::new()));
		let watching = Watching {
			inner: HttpBoundary::new().expect("a boundary"),
			said: said.clone(),
		};
		let runtime = PushRuntime::build_over(&config, Arc::new(watching)).expect("a push runtime");
		let push = service::push::Push {
			paused: service::push::Paused::default(),
			runtime: Some(Arc::new(runtime)),
		};
		let token = Uuid::new_v4().to_string();

		Self {
			address: serve(&token, push).await,
			token,
			said,
			http: reqwest::Client::builder()
				.no_proxy()
				.build()
				.expect("a client"),
			person: Uuid::new_v4(),
			vapid_public,
		}
	}

	async fn call(&self, operation: &str, args: Value, bearer: &str) -> Result<(), String> {
		let response = self
			.http
			.post(format!(
				"http://{}/_leptoskit/services/{SERVICE}/rpc/{operation}",
				self.address
			))
			.bearer_auth(bearer)
			.json(&args)
			.send()
			.await
			.map_err(|error| error.to_string())?;
		let status = response.status();

		if status.is_success() {
			return Ok(());
		}

		let text = response.text().await.unwrap_or_default();
		Err(format!("{operation} answered {status}: {text}"))
	}

	/// Enrolls the phone's subscription, as the person who holds the phone.
	pub async fn enroll(&self, subscription: &Value) -> Result<(), String> {
		let me = IdentityKey::new(SERVICE, &self.token)
			.expect("an identity key")
			.mint(self.person, SystemTime::now(), IDENTITY_LIFETIME);
		let args = json!({ "credential": { "web_push": subscription } });
		self.call("register_push_endpoint", args, &me).await
	}

	/// Sends one notification and answers what Google said to it.
	pub async fn send(&self, title: &str, link: &str) -> Result<Said, String> {
		let before = self.said.lock().expect("no one panics here").len();
		let args = json!({
			"idempotency_key": Uuid::new_v4().to_string(),
			"spec": {
				"category": "check",
				"title": title,
				"body": "Sent by LeptosKit's own Web Push code",
				"options": { "priority": "high", "link": link },
			},
			"target": { "recipients": [self.person] },
		});
		self.call("send", args, &self.token).await?;
		let answered = async {
			loop {
				let said = self
					.said
					.lock()
					.expect("no one panics here")
					.get(before)
					.cloned();

				if let Some(said) = said {
					return said;
				}

				tokio::time::sleep(BETWEEN_LOOKS).await;
			}
		};

		tokio::time::timeout(ANSWER_LIMIT, answered)
			.await
			.map_err(|_| "LeptosKit's service posted nothing to Google in 30 s".to_owned())
	}
}

/// Runs the service with its workers until this process ends.
async fn serve(token: &str, push: service::push::Push) -> std::net::SocketAddr {
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let callers = ServiceCallers::new(Anonymous)
		.caller(token, APP_CALLER)
		.forwarded_identity(SERVICE, token);
	let (router, live) =
		service::routes_with_push(db.clone(), Some("http://app.test"), callers, push.clone());
	live.start().await.expect("live starts");
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
		.await
		.expect("a port");
	let address = listener.local_addr().expect("an address");

	tokio::spawn(async move { leptoskit_axum::axum::serve(listener, router).await });
	// Dropping the handle would stop the workers, and they are wanted until
	// the process ends.
	std::mem::forget(
		service::workers_with_push(db, push)
			.poll(BETWEEN_LOOKS)
			.start(),
	);
	address
}
