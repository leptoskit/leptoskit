//! Axum adapter. Mount once, after adding application routes. The read API
//! requires a server-only bearer key. Browser ingestion is public, bounded,
//! origin-checked and always tagged as untrusted browser evidence.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::extract::MatchedPath;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use serde::Deserialize;
use sha2::Digest as _;
use subtle::ConstantTimeEq as _;

use crate::aggregate::valid_operation;
use crate::*;

const PREFIX: &str = "/_leptoskit/analytics";
/// A dependency-free browser module, served by [`mount`]. No cookies,
/// persistent identifiers, arbitrary event properties or exception messages.
pub const BROWSER_SDK: &str = include_str!("browser.mjs");

/// Server-only settings. The key is never sent in browser configuration.
pub struct ServerConfig {
	pub export: Option<export::Config>,
	pub resource: Resource,
	pub limits: Limits,
	pub read_key: String,
	pub public_origin: String,
	pub browser_routes: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
	#[error("invalid analytics export configuration: {0}")]
	Export(&'static str),
	#[error(transparent)]
	Analytics(#[from] AnalyticsError),
	#[error(
		"analytics read key must contain at least 32 and at most 256 printable non-space ASCII \
		 characters"
	)]
	Key,
	#[error("analytics public origin must be an HTTPS origin (HTTP is allowed on localhost)")]
	Origin,
	#[error("analytics browser routes need at most 32 distinct operation templates")]
	Routes,
	#[error("missing or invalid analytics environment setting: {0}")]
	Environment(&'static str),
}

#[derive(Clone)]
struct Api {
	export: Option<Arc<export::Driver>>,
	analytics: Analytics,
	key_hash: [u8; 32],
	origin: String,
	routes: BTreeSet<String>,
	budget: Arc<Mutex<(Instant, u32)>>,
}

/// Installs request instrumentation and analytics routes. Returns the same
/// collector used by the API for explicit database/RPC/live instrumentation.
///
/// # Errors
/// Rejects invalid secrets, origins, route allowlists, identities or limits.
pub fn mount(router: Router, config: ServerConfig) -> Result<(Router, Analytics), ServerError> {
	if !(32..=256).contains(&config.read_key.len())
		|| !config.read_key.bytes().all(|b| (33..127).contains(&b))
	{
		return Err(ServerError::Key);
	}
	let origin = url::Url::parse(&config.public_origin).map_err(|_| ServerError::Origin)?;
	let local = matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));

	if !(origin.scheme() == "https" || (origin.scheme() == "http" && local))
		|| origin.host_str().is_none()
		|| origin.path() != "/"
		|| origin.query().is_some()
		|| origin.fragment().is_some()
		|| !origin.username().is_empty()
		|| origin.password().is_some()
	{
		return Err(ServerError::Origin);
	}

	if config.browser_routes.len() > 32 || config.browser_routes.iter().any(|r| !valid_operation(r))
	{
		return Err(ServerError::Routes);
	}
	let allowlist: BTreeSet<_> = config.browser_routes.into_iter().collect();
	let analytics = Analytics::new(config.resource, config.limits, unix_seconds)?;
	let exporter = config
		.export
		.map(|config| export::start(analytics.clone(), config))
		.transpose()
		.map_err(ServerError::Export)?;
	let state = Api {
		export: exporter,
		analytics: analytics.clone(),
		key_hash: sha2::Sha256::digest(config.read_key.as_bytes()).into(),
		origin: origin.origin().ascii_serialization(),
		routes: allowlist,
		budget: Arc::new(Mutex::new((Instant::now(), 30))),
	};
	let api = Router::new()
		.route(PREFIX, get(evidence))
		.route(&format!("{PREFIX}/browser"), post(ingest))
		.route(&format!("{PREFIX}.mjs"), get(sdk))
		.layer(DefaultBodyLimit::max(16 * 1024))
		.with_state(state);
	let router = router
		.merge(api)
		.layer(axum::middleware::from_fn_with_state(
			analytics.clone(),
			observe,
		));
	Ok((router, analytics))
}

/// Reads the managed plugin's bindings. Disabled unless `LEPTOSKIT_APM=1`;
/// an enabled but invalid setup fails startup.
///
/// Each binding is also read under its old name, `LEPTOSKIT_ANALYTICS_*`
/// for `LEPTOSKIT_APM_*`, with a warning on standard error naming the new
/// one. The old names are accepted until the next release.
///
/// # Errors
/// Reports only setting names, never values or bearer credentials.
pub fn from_env() -> Result<Option<ServerConfig>, ServerError> {
	from_settings(&|name| {
		match std::env::var(name) {
			Ok(value) => Ok(Some(value)),
			Err(std::env::VarError::NotPresent) => Ok(None),
			Err(_) => Err(ServerError::Environment(name)),
		}
	})
}

/// Each APM binding, beside the name it had before APM and product
/// analytics were told apart.
const RENAMED: &[(&str, &str)] = &[
	("LEPTOSKIT_APM", "LEPTOSKIT_ANALYTICS"),
	("LEPTOSKIT_APM_SERVICE", "LEPTOSKIT_ANALYTICS_SERVICE"),
	(
		"LEPTOSKIT_APM_ENVIRONMENT",
		"LEPTOSKIT_ANALYTICS_ENVIRONMENT",
	),
	("LEPTOSKIT_APM_ORIGIN", "LEPTOSKIT_ANALYTICS_ORIGIN"),
	("LEPTOSKIT_APM_WINDOWS", "LEPTOSKIT_ANALYTICS_WINDOWS"),
	("LEPTOSKIT_APM_MAX_SERIES", "LEPTOSKIT_ANALYTICS_MAX_SERIES"),
	("LEPTOSKIT_APM_ROUTES", "LEPTOSKIT_ANALYTICS_ROUTES"),
	("LEPTOSKIT_APM_READ_KEY", "LEPTOSKIT_ANALYTICS_READ_KEY"),
	("LEPTOSKIT_APM_WRITE_KEY", "LEPTOSKIT_ANALYTICS_WRITE_KEY"),
	(
		"LEPTOSKIT_APM_EXPORT_ENDPOINT",
		"LEPTOSKIT_ANALYTICS_EXPORT_ENDPOINT",
	),
	(
		"LEPTOSKIT_APM_EXPORT_PROTOCOL",
		"LEPTOSKIT_ANALYTICS_EXPORT_PROTOCOL",
	),
];

/// Looks a setting up by its name, then by its old name, if it has one.
type Lookup<'a> = &'a dyn Fn(&'static str) -> Result<Option<String>, ServerError>;

/// A binding's value under `name`, or else under its old name, saying on
/// standard error which name to use instead.
fn setting(lookup: Lookup<'_>, name: &'static str) -> Result<Option<String>, ServerError> {
	if let Some(value) = lookup(name)? {
		return Ok(Some(value));
	}
	let Some((_, old)) = RENAMED.iter().find(|(new, _)| *new == name) else {
		return Ok(None);
	};
	let value = lookup(old)?;
	if value.is_some() {
		eprintln!("warning: {old} is now {name}; the old name is accepted until the next release");
	}
	Ok(value)
}

fn from_settings(lookup: Lookup<'_>) -> Result<Option<ServerConfig>, ServerError> {
	let Some(enabled) = setting(lookup, "LEPTOSKIT_APM")? else {
		return Ok(None);
	};

	if enabled != "1" {
		return Err(ServerError::Environment("LEPTOSKIT_APM"));
	}

	let required = |name| setting(lookup, name)?.ok_or(ServerError::Environment(name));
	let parse = |name| {
		required(name)?
			.parse::<usize>()
			.map_err(|_| ServerError::Environment(name))
	};
	let routes = required("LEPTOSKIT_APM_ROUTES")?;
	Ok(Some(ServerConfig {
		export: export_config(&|name| setting(lookup, name))?,

		resource: Resource {
			service: required("LEPTOSKIT_APM_SERVICE")?,
			environment: required("LEPTOSKIT_APM_ENVIRONMENT")?,
			release: required("LEPTOSKIT_RELEASE")?,
			instance: lookup("HOSTNAME")?.unwrap_or_else(|| "local".into()),
		},
		limits: Limits {
			retained_windows: parse("LEPTOSKIT_APM_WINDOWS")?,
			max_series: parse("LEPTOSKIT_APM_MAX_SERIES")?,
			..Limits::default()
		},
		read_key: required("LEPTOSKIT_APM_READ_KEY")?,
		public_origin: required("LEPTOSKIT_APM_ORIGIN")?,
		browser_routes: route_names(&routes),
	}))
}

/// The analytics service's OTLP route, under its private URL.
const SERVICE_METRICS: &str = "/_leptoskit/services/analytics/otlp/v1/metrics";

/// Where metrics go: the endpoint the app configured, or else, when the app
/// runs the analytics service (`leptoskit dev` and `leptoskit serve` set its
/// private URL and token), that service, signed with its token. The token
/// stays in this server process; nothing sends it to a browser.
fn export_config(optional: Lookup<'_>) -> Result<Option<export::Config>, ServerError> {
	let Some(endpoint) = optional("LEPTOSKIT_APM_EXPORT_ENDPOINT")? else {
		let url = optional("LEPTOSKIT_SERVICE_ANALYTICS_URL")?.filter(|url| !url.trim().is_empty());
		let token =
			optional("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN")?.filter(|token| !token.trim().is_empty());
		return Ok(url.zip(token).map(|(url, token)| {
			export::Config {
				endpoint: format!("{}{SERVICE_METRICS}", url.trim_end_matches('/')),
				key: Some(token),
				protocol: export::Protocol::OtlpMetrics,
			}
		}));
	};

	let protocol = match optional("LEPTOSKIT_APM_EXPORT_PROTOCOL")?.as_deref() {
		None | Some("leptoskit") => export::Protocol::Leptoskit,
		Some("otlp") => export::Protocol::OtlpMetrics,
		_ => {
			return Err(ServerError::Environment("LEPTOSKIT_APM_EXPORT_PROTOCOL"));
		}
	};

	Ok(Some(export::Config {
		endpoint,
		protocol,
		key: optional("LEPTOSKIT_APM_WRITE_KEY")?.filter(|key| !key.is_empty()),
	}))
}

fn route_names(value: &str) -> Vec<String> {
	// Bindings use a delimiter excluded by operation validation. No general
	// JSON parser or TOML parser is needed at application startup.
	if value.is_empty() {
		Vec::new()
	} else {
		value.split(',').map(str::to_owned).collect()
	}
}

fn unix_seconds() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_secs()
}

async fn evidence(State(api): State<Api>, headers: HeaderMap) -> Response {
	let authorized = headers
		.get(axum::http::header::AUTHORIZATION)
		.and_then(|h| h.to_str().ok())
		.and_then(|s| s.strip_prefix("Bearer "))
		.filter(|s| s.len() <= 256)
		.is_some_and(|s| bool::from(api.key_hash.ct_eq(&sha2::Sha256::digest(s.as_bytes()))));
	let mut response = if authorized {
		let mut evidence = api.analytics.evidence();
		evidence.snapshot.host = Some(host::sample());

		if let Some(exporter) = &api.export {
			evidence.snapshot.export = exporter.health.lock().ok().map(|health| health.clone());
		}

		evidence
			.snapshot
			.limitations
			.retain(|text| !text.starts_with("No CPU, memory, disk"));
		evidence.snapshot.limitations.push(
			"Host fields are platform-dependent; cgroup and filesystem values do not prove \
			 database-pool or relay saturation."
				.into(),
		);

		Json(evidence).into_response()
	} else {
		StatusCode::UNAUTHORIZED.into_response()
	};

	response
		.headers_mut()
		.insert("cache-control", HeaderValue::from_static("no-store"));
	response
		.headers_mut()
		.insert("vary", HeaderValue::from_static("Authorization"));
	response
}

async fn sdk() -> impl IntoResponse {
	(
		[
			("content-type", "text/javascript; charset=utf-8"),
			("cache-control", "no-store"),
		],
		BROWSER_SDK,
	)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowserBatch {
	events: Vec<BrowserEvent>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowserEvent {
	kind: BrowserKind,
	route: String,
	duration_ms: f64,
	traceparent: Option<TraceContext>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BrowserKind {
	PageView,
	Navigation,
	Error,
	Request,
	RequestFailed,
}

async fn ingest(
	State(api): State<Api>,
	headers: HeaderMap,
	batch: Result<Json<BrowserBatch>, axum::extract::rejection::JsonRejection>,
) -> StatusCode {
	let batch = match batch {
		Ok(Json(batch)) => batch,
		Err(rejection) => {
			api.analytics.reject_browser_batch();
			return rejection.status();
		}
	};

	let origin_ok =
		headers.get("origin").and_then(|v| v.to_str().ok()) == Some(api.origin.as_str());

	if !origin_ok
		|| batch.events.is_empty()
		|| batch.events.len() > 32
		|| batch.events.iter().any(|e| {
			!api.routes.contains(&e.route)
				|| !e.duration_ms.is_finite()
				|| !(0.0..=86_400_000.0).contains(&e.duration_ms)
		}) {
		api.analytics.reject_browser_batch();

		return StatusCode::BAD_REQUEST;
	}
	let allowed = {
		let mut budget = api
			.budget
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		if budget.0.elapsed().as_secs() >= 1 {
			*budget = (Instant::now(), 30);
		}
		if budget.1 == 0 {
			false
		} else {
			budget.1 -= 1;
			true
		}
	};

	if !allowed {
		api.analytics.reject_browser_batch();

		return StatusCode::TOO_MANY_REQUESTS;
	}

	for event in batch.events {
		let (signal, outcome) = match event.kind {
			BrowserKind::PageView => (Signal::PageView, Outcome::Ok),
			BrowserKind::Navigation => (Signal::Navigation, Outcome::Ok),
			BrowserKind::Error => (Signal::BrowserError, Outcome::ClientError),
			BrowserKind::Request => (Signal::Http, Outcome::Ok),
			BrowserKind::RequestFailed => (Signal::Http, Outcome::ClientError),
		};

		api.analytics.record(
			SeriesKey {
				source: Source::Browser,
				signal,
				operation: event.route,
				outcome,
			},
			event.duration_ms,
			event.traceparent,
		);
	}

	StatusCode::NO_CONTENT
}

async fn observe(State(analytics): State<Analytics>, mut request: Request, next: Next) -> Response {
	if request.uri().path().starts_with(PREFIX)
		|| matches!(
			request.uri().path(),
			"/healthz" | "/readyz" | "/_leptoskit/health"
		) {
		return next.run(request).await;
	}
	let operation = request
		.extensions()
		.get::<MatchedPath>()
		.map_or("unmatched", MatchedPath::as_str)
		.to_owned();
	let parent = request
		.headers()
		.get("traceparent")
		.and_then(|h| h.to_str().ok())
		.and_then(TraceContext::parse);
	let context = TraceContext::child(parent.as_ref()).ok();

	if let Some(context) = &context {
		request.extensions_mut().insert(context.clone());
	}

	request.extensions_mut().insert(analytics.clone());

	let timer = Timer::new(analytics, Signal::Http, operation, context.clone());
	let mut response = next.run(request).await;
	let outcome = if response.status().is_server_error() {
		Outcome::ServerError
	} else if response.status().is_client_error() {
		Outcome::ClientError
	} else {
		Outcome::Ok
	};

	timer.finish(outcome);

	if let Some(context) = context
		&& let Ok(value) = HeaderValue::from_str(context.as_str())
	{
		response.headers_mut().insert("traceparent", value);
	}
	response
}

/// An explicit backend operation timer for database, RPC, jobs or live work.
/// Finishing or dropping records once; dropped operations are cancelled.
pub struct Timer {
	analytics: Analytics,
	key: Option<SeriesKey>,
	context: Option<TraceContext>,
	started: Instant,
}

impl Timer {
	#[must_use]
	pub fn new(
		analytics: Analytics,
		signal: Signal,
		operation: impl Into<String>,
		context: Option<TraceContext>,
	) -> Self {
		Self {
			analytics,
			key: Some(SeriesKey {
				source: Source::Backend,
				signal,
				operation: operation.into(),
				outcome: Outcome::Cancelled,
			}),
			context,
			started: Instant::now(),
		}
	}

	pub fn finish(mut self, outcome: Outcome) {
		if let Some(key) = &mut self.key {
			key.outcome = outcome;
		}

		self.record();
	}

	fn record(&mut self) {
		if let Some(key) = self.key.take() {
			self.analytics.record(
				key,
				self.started.elapsed().as_secs_f64() * 1000.0,
				self.context.take(),
			);
		}
	}
}

impl Drop for Timer {
	fn drop(&mut self) {
		self.record();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn lookup(
		settings: &[(&str, &str)],
	) -> impl Fn(&'static str) -> Result<Option<String>, ServerError> {
		let settings: Vec<(String, String)> = settings
			.iter()
			.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
			.collect();
		move |name| {
			Ok(settings
				.iter()
				.find(|(have, _)| have == name)
				.map(|(_, value)| value.clone()))
		}
	}

	fn config(settings: &[(&str, &str)]) -> Option<export::Config> {
		export_config(&lookup(settings)).unwrap()
	}

	const PLUGIN: &[(&str, &str)] = &[
		("LEPTOSKIT_APM", "1"),
		("LEPTOSKIT_APM_SERVICE", "notes"),
		("LEPTOSKIT_APM_ENVIRONMENT", "production"),
		("LEPTOSKIT_APM_ORIGIN", "https://notes.example"),
		("LEPTOSKIT_APM_WINDOWS", "15"),
		("LEPTOSKIT_APM_MAX_SERIES", "128"),
		("LEPTOSKIT_APM_ROUTES", "/notes/{id}"),
		(
			"LEPTOSKIT_APM_READ_KEY",
			"a-read-key-of-thirty-two-characters!",
		),
		("LEPTOSKIT_RELEASE", "r1"),
	];

	#[test]
	fn the_plugin_s_bindings_configure_the_server() {
		let config = from_settings(&lookup(PLUGIN)).unwrap().unwrap();
		assert_eq!(config.resource.service, "notes");
		assert_eq!(config.limits.max_series, 128);
		assert_eq!(config.browser_routes, ["/notes/{id}"]);
		assert!(from_settings(&lookup(&[])).unwrap().is_none());
	}

	#[test]
	fn the_old_binding_names_still_configure_the_server() {
		let old: Vec<(String, &str)> = PLUGIN
			.iter()
			.map(|(name, value)| (name.replace("LEPTOSKIT_APM", "LEPTOSKIT_ANALYTICS"), *value))
			.collect();
		let old: Vec<(&str, &str)> = old
			.iter()
			.map(|(name, value)| (name.as_str(), *value))
			.collect();
		let config = from_settings(&lookup(&old)).unwrap().unwrap();
		assert_eq!(config.resource.service, "notes");
		assert_eq!(config.resource.environment, "production");
		assert_eq!(config.public_origin, "https://notes.example");
		assert_eq!(config.limits.retained_windows, 15);
		assert_eq!(config.read_key, "a-read-key-of-thirty-two-characters!");
		assert_eq!(config.browser_routes, ["/notes/{id}"]);
	}

	#[test]
	fn a_missing_binding_is_named_by_its_new_name() {
		let partial: Vec<(&str, &str)> = PLUGIN
			.iter()
			.copied()
			.filter(|(name, _)| *name != "LEPTOSKIT_APM_ROUTES")
			.collect();
		let Err(error) = from_settings(&lookup(&partial)) else {
			panic!("the server started without its routes");
		};
		assert_eq!(
			error.to_string(),
			ServerError::Environment("LEPTOSKIT_APM_ROUTES").to_string()
		);
	}

	#[test]
	fn an_app_running_the_analytics_service_exports_to_it() {
		let config = config(&[
			("LEPTOSKIT_SERVICE_ANALYTICS_URL", "http://127.0.0.1:3110/"),
			("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN", "service-token"),
		])
		.unwrap();
		assert_eq!(
			config.endpoint,
			"http://127.0.0.1:3110/_leptoskit/services/analytics/otlp/v1/metrics"
		);
		assert_eq!(config.key.as_deref(), Some("service-token"));
		assert_eq!(config.protocol, export::Protocol::OtlpMetrics);
	}

	#[test]
	fn an_explicit_export_wins_over_the_service() {
		let config = config(&[
			(
				"LEPTOSKIT_APM_EXPORT_ENDPOINT",
				"https://collector.example/v1/metrics",
			),
			("LEPTOSKIT_APM_EXPORT_PROTOCOL", "otlp"),
			("LEPTOSKIT_APM_WRITE_KEY", "collector-key"),
			("LEPTOSKIT_SERVICE_ANALYTICS_URL", "http://127.0.0.1:3110"),
			("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN", "service-token"),
		])
		.unwrap();
		assert_eq!(config.endpoint, "https://collector.example/v1/metrics");
		assert_eq!(config.key.as_deref(), Some("collector-key"));
	}

	#[test]
	fn without_the_service_s_token_nothing_is_exported() {
		assert!(config(&[]).is_none());
		assert!(config(&[("LEPTOSKIT_SERVICE_ANALYTICS_URL", "http://127.0.0.1:3110")]).is_none());
		assert!(
			config(&[
				("LEPTOSKIT_SERVICE_ANALYTICS_URL", "http://127.0.0.1:3110"),
				("LEPTOSKIT_SERVICE_ANALYTICS_TOKEN", " "),
			])
			.is_none()
		);
	}
}
