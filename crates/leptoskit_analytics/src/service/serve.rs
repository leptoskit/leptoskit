//! What only the service builds: ingestion's two ways in (the `capture`
//! and `register_events` operations, and `POST v1/batch`), and the routes
//! the binary serves.

use std::future::Future;
use std::io::Read as _;
use std::sync::Arc;

use leptoskit_axum::axum;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Bytes;
use leptoskit_axum::axum::extract::DefaultBodyLimit;
use leptoskit_axum::axum::extract::State;
use leptoskit_axum::axum::http::HeaderMap;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::response::IntoResponse;
use leptoskit_axum::axum::response::Response;
use leptoskit_axum::axum::routing::post;
use leptoskit_db::Db;
use leptoskit_rpc as rpc;
use leptoskit_rpc::server::Identify;
use leptoskit_rpc::server::Identity;
use leptoskit_rpc::server::IdentityLease;
use serde::Deserialize;
use serde::Serialize;

use super::accept;
pub use super::accept::JsonBatch;
pub use super::accept::JsonEvent;
pub use super::accept::Refused;
pub use super::accept::Source;
use super::catalogue;
pub use super::catalogue::Catalogue;
use super::crash_store;
use super::crash_store::Crashes;
pub use super::ingest::Ack;
pub use super::ingest::Committed;
pub use super::ingest::Ingest;
pub use super::ingest::IngestConfig;
pub use super::ingest::IngestError;
pub use super::limits::Rate;
use super::managed;
use super::otlp;
pub use super::persons::PersonProfiles;
pub use super::tables::MIGRATIONS;
#[cfg(feature = "postgres")]
pub use super::tables::POSTGRES_MIGRATIONS;
use crate::SERVICE;
use crate::wire;

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The largest request body `v1/batch` reads, compressed.
pub const MAX_BODY_BYTES: usize = 4 << 20;

/// The largest a batch may be once decompressed, so a small compressed body
/// can't expand without limit.
pub const MAX_DECOMPRESSED_BYTES: u64 = 16 << 20;

/// What a batch came to: what's now stored, and which entries were refused
/// and why. A refused entry will never be accepted, so clients drop it
/// rather than retry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CaptureResult {
	pub stored: u32,
	/// Entries an earlier attempt already stored.
	pub duplicates: u32,
	/// Entries dropped by a visitor or managed collector rate limit.
	/// Like refused ones, they're not worth retrying.
	#[serde(default)]
	pub rate_limited: u32,
	pub refused: Vec<Refused>,
}

/// Records a batch of events sent as JSON, and answers once they're stored.
/// Anyone may call it, as a browser would.
#[rpc::action(service = "analytics")]
pub async fn capture(
	cx: &rpc::ActionCx,
	#[serde(default)] sent_at: Option<String>,
	batch: Vec<JsonEvent>,
) -> rpc::Result<CaptureResult> {
	let admission = cx.get::<managed::Admission>();

	if let Some(admission) = admission {
		admission.analytics().await?;
	}

	let Some(ingest) = cx.get::<Ingest>() else {
		return Err(rpc::Error::server("the analytics service isn't ingesting"));
	};
	let received_at = leptoskit_db::now();
	let source = if cx.identity().caller.as_deref() == Some(rpc::server::APP_CALLER) {
		Source::Server
	} else {
		Source::Http
	};

	let accepted = accept::json_batch(JsonBatch { sent_at, batch }, received_at, source);
	let refused = accepted.refused.clone();
	let committed = ingest
		.submit_with(accepted, received_at, admission)
		.await
		.map_err(|error| match error {
			IngestError::StorageFull => rpc::Error::too_many(managed::storage::FULL),
			other => rpc::Error::retry(other.to_string()),
		})?;

	Ok(CaptureResult {
		stored: committed.stored,
		duplicates: committed.duplicates,
		rate_limited: committed.rate_limited,
		refused,
	})
}

/// Adds typed events' schemas to the event catalogue, as the app: the app's
/// server calls it when it starts, with the events it was built with
/// ([`crate::client::server::Analytics`] does). Versions are added, never
/// replaced or removed, so events from clients built against an older one
/// still read. At most [`catalogue::MAX_SCHEMAS`] at once.
#[rpc::action(service = "analytics")]
pub async fn register_events(
	cx: &rpc::ActionCx,
	schemas: Vec<catalogue::SchemaInput>,
) -> rpc::Result<catalogue::Registered> {
	if cx.identity().caller.as_deref() != Some(rpc::server::APP_CALLER) {
		return Err(rpc::Error::forbidden(
			"only the app registers events: call this from its server, with the service's token",
		));
	}

	let admission = cx.get::<managed::Admission>();

	if let Some(admission) = admission {
		admission.analytics().await?;
	}

	let Some(catalogue) = cx.get::<Catalogue>() else {
		return Err(rpc::Error::server(
			"the analytics service has no event catalogue",
		));
	};
	catalogue.register_with(schemas, admission).await
}

/// Identifies callers with `inner`, and gives every request the ingest
/// queue, which the `capture` operation reads, and the event catalogue.
struct WithIngest<I> {
	policy: Option<managed::Source>,
	inner: I,
	ingest: Ingest,
	catalogue: Catalogue,
}

impl<I: Identify> Identify for WithIngest<I> {
	fn identify<'a>(
		&'a self,
		request: &'a axum::http::request::Parts,
	) -> BoxFuture<'a, rpc::Result<Identity>> {
		Box::pin(self.with_ingest(self.inner.identify(request)))
	}

	fn lease<'a>(&'a self, identity: &'a Identity) -> BoxFuture<'a, rpc::Result<IdentityLease>> {
		self.inner.lease(identity)
	}

	fn identify_token<'a>(&'a self, token: &'a str) -> BoxFuture<'a, rpc::Result<Identity>> {
		Box::pin(self.with_ingest(self.inner.identify_token(token)))
	}
}

impl<I> WithIngest<I> {
	async fn with_ingest(
		&self,
		resolve_caller: impl Future<Output = rpc::Result<Identity>>,
	) -> rpc::Result<Identity> {
		let admission = match &self.policy {
			Some(source) => Some(source.admit().await?),
			None => None,
		};

		let mut identity = resolve_caller.await?;

		if let Some(admission) = admission {
			identity.context = identity.context.with(admission);
		}

		identity.context = identity
			.context
			.with(self.ingest.clone())
			.with(self.catalogue.clone());
		Ok(identity)
	}
}

#[derive(Clone)]
struct BatchState {
	ingest: Ingest,
	identify: Arc<dyn Identify>,
	db: Db,
	catalogue: Catalogue,
}

/// The service's routes, under `/_leptoskit/services/analytics`, with the
/// batch writer started on `db`. Callers presenting `LEPTOSKIT_SERVICE_TOKEN`
/// are the app.
///
/// Returns the live socket with the router: start it with
/// [`rpc::server::Live::start`] before serving, so live insights refresh
/// and the `live_events` stream flows (§10, §11).
pub fn routes(db: Db, origin: Option<&str>, config: IngestConfig) -> (Router, rpc::server::Live) {
	use rpc::server::Anonymous;
	use rpc::server::ServiceCallers;

	routes_with(db, origin, config, ServiceCallers::for_service(Anonymous))
}

/// [`routes`], identifying callers with `callers`.
pub fn routes_with(
	db: Db,
	origin: Option<&str>,
	config: IngestConfig,
	callers: impl Identify,
) -> (Router, rpc::server::Live) {
	build(db, origin, config, callers, None)
}

pub(super) fn build(
	db: Db,
	origin: Option<&str>,
	config: IngestConfig,
	callers: impl Identify,
	mut managed: Option<(managed::Source, &managed::HttpCapacity)>,
) -> (Router, rpc::server::Live) {
	if let Some((policy, _)) = &mut managed {
		policy.usage_storage_bytes = config.managed_usage_storage_bytes;
	}

	let ingest = Ingest::start_writer(db.clone(), config, managed.is_some());

	if let Some((policy, _)) = &managed {
		policy.start_cleanup(db.clone(), ingest.managed_caches());
	}

	let crashes = Crashes::start(db.clone(), config.crashes);
	let catalogue = Catalogue::new(db.clone());
	let identify = Arc::new(callers);
	let with_ingest = Arc::new(WithIngest {
		policy: managed.as_ref().map(|(policy, _)| policy.clone()),
		inner: Arc::clone(&identify),
		ingest: ingest.clone(),
		catalogue: catalogue.clone(),
	});
	let identify: Arc<dyn Identify> = identify;
	let server = rpc::server::Server::new(db.clone())
		.service(SERVICE)
		.identify(with_ingest);

	let live = match origin {
		Some(origin) => server.live().origin(origin),
		None => server.live(),
	};

	let (reports, names) = crash_store::routers(crashes, Arc::clone(&identify));
	let batch = Router::new()
		.route("/v1/batch", post(receive_batch))
		.route("/otlp/v1/metrics", post(receive_metrics))
		.layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
		.with_state(BatchState {
			ingest,
			identify,
			db,
			catalogue,
		});

	let operations = server.router();

	let (http, live) = match managed {
		Some((policy, process)) => (
			process.routes(&policy, operations, batch, reports, names),
			process.limit_live(live),
		),
		None => (operations.merge(batch).merge(reports).merge(names), live),
	};

	let router = Router::new().nest(&rpc::service_prefix(SERVICE), http.merge(live.router()));
	(router, live)
}

/// `POST v1/batch`: a binary batch, optionally gzipped.
async fn receive_batch(
	State(state): State<BatchState>,
	request: axum::extract::Request,
) -> Response {
	let received_at = leptoskit_db::now();
	let (parts, body) = request.into_parts();

	let identity = match state.identify.identify(&parts).await {
		Ok(identity) => identity,
		Err(error) => return error_response(StatusCode::UNAUTHORIZED, &error.to_string()),
	};

	let Ok(body) = axum::body::to_bytes(body, MAX_BODY_BYTES).await else {
		return error_response(StatusCode::PAYLOAD_TOO_LARGE, "the batch is too large");
	};

	let admission = match managed::after_body(&parts).await {
		Ok(admission) => admission,
		Err(response) => return *response,
	};

	let bytes = match decompress(&parts.headers, &body) {
		Ok(bytes) => bytes,
		Err((status, message)) => return error_response(status, message),
	};

	let batch = match wire::decode(&bytes, &wire::Limits::default()) {
		Ok(batch) => batch,
		Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
	};

	let source = if identity.caller.as_deref() == Some(rpc::server::APP_CALLER) {
		Source::Server
	} else {
		Source::Client
	};

	// Typed events' schemas, from the database when this replica hasn't
	// seen them yet.
	let schema_ids: Vec<u64> = batch
		.entries
		.iter()
		.filter_map(|entry| match &entry.body {
			wire::Body::TypedEvent { schema_id, .. } => Some(*schema_id),
			_ => None,
		})
		.collect();

	if let Err(error) = state.catalogue.load(&schema_ids).await {
		let mut response = error_response(StatusCode::SERVICE_UNAVAILABLE, &error.to_string());
		response
			.headers_mut()
			.insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));

		return response;
	}

	let accepted = accept::batch(batch, received_at, source, &state.catalogue);
	let refused = accepted.refused.clone();

	match state
		.ingest
		.submit_with(accepted, received_at, admission)
		.await
	{
		Ok(committed) => axum::Json(CaptureResult {
			stored: committed.stored,
			duplicates: committed.duplicates,
			rate_limited: committed.rate_limited,
			refused,
		})
		.into_response(),
		Err(IngestError::StorageFull) => {
			error_response(StatusCode::TOO_MANY_REQUESTS, managed::storage::FULL)
		}
		Err(error) => {
			let mut response = error_response(StatusCode::SERVICE_UNAVAILABLE, &error.to_string());
			response
				.headers_mut()
				.insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
			response
		}
	}
}

/// `POST otlp/v1/metrics`: `leptoskit_apm`'s OTLP/HTTP JSON export, from
/// the app only. Answers as OTLP does: `{}`, or `partialSuccess` with the
/// data points it didn't store and why.
async fn receive_metrics(
	State(state): State<BatchState>,
	request: axum::extract::Request,
) -> Response {
	let received_at = leptoskit_db::now();
	let (parts, body) = request.into_parts();

	let identity = match state.identify.identify(&parts).await {
		Ok(identity) => identity,
		Err(error) => return error_response(StatusCode::UNAUTHORIZED, &error.to_string()),
	};

	if identity.caller.as_deref() != Some(rpc::server::APP_CALLER) {
		return error_response(
			StatusCode::FORBIDDEN,
			"only the app sends metrics: sign the export with the service's token",
		);
	}

	let Ok(body) = axum::body::to_bytes(body, MAX_BODY_BYTES).await else {
		return error_response(StatusCode::PAYLOAD_TOO_LARGE, "the export is too large");
	};

	let admission = match managed::after_body(&parts).await {
		Ok(admission) => admission,
		Err(response) => return *response,
	};

	let bytes = match decompress(&parts.headers, &body) {
		Ok(bytes) => bytes,
		Err((status, message)) => return error_response(status, message),
	};

	let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
		return error_response(StatusCode::BAD_REQUEST, "the export isn't OTLP JSON");
	};
	let parsed = otlp::parse(&json);

	if let Err(error) = otlp::write_with(&state.db, &parsed.windows, received_at, admission).await {
		if managed::storage::is_full(&error) {
			return error_response(StatusCode::TOO_MANY_REQUESTS, managed::storage::FULL);
		}

		let mut response = error_response(StatusCode::SERVICE_UNAVAILABLE, &error.to_string());
		response
			.headers_mut()
			.insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));

		return response;
	}
	let answer = if parsed.rejected == 0 {
		serde_json::json!({})
	} else {
		serde_json::json!({ "partialSuccess": {
			"rejectedDataPoints": parsed.rejected.to_string(),
			"errorMessage": parsed.reason.unwrap_or_default(),
		}})
	};

	axum::Json(answer).into_response()
}

/// The body, gunzipped when `Content-Encoding` says so, within
/// [`MAX_DECOMPRESSED_BYTES`].
fn decompress(headers: &HeaderMap, body: &Bytes) -> Result<Vec<u8>, (StatusCode, &'static str)> {
	let encoding = headers
		.get(header::CONTENT_ENCODING)
		.and_then(|value| value.to_str().ok())
		.unwrap_or("identity")
		.trim()
		.to_ascii_lowercase();

	match encoding.as_str() {
		"identity" | "" => Ok(body.to_vec()),
		"gzip" => {
			let mut out = Vec::new();
			let read = flate2::read::GzDecoder::new(&body[..])
				.take(MAX_DECOMPRESSED_BYTES + 1)
				.read_to_end(&mut out);
			match read {
				Ok(_) if out.len() as u64 > MAX_DECOMPRESSED_BYTES => Err((
					StatusCode::PAYLOAD_TOO_LARGE,
					"the batch is too large once decompressed",
				)),
				Ok(_) => Ok(out),
				Err(_) => Err((StatusCode::BAD_REQUEST, "the body isn't valid gzip")),
			}
		}
		_ => Err((
			StatusCode::UNSUPPORTED_MEDIA_TYPE,
			"only gzip and identity encodings are accepted",
		)),
	}
}

pub(super) fn error_response(status: StatusCode, message: &str) -> Response {
	(status, axum::Json(serde_json::json!({ "error": message }))).into_response()
}
