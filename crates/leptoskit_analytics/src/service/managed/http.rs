//! Admission for managed requests, Live sessions and their frame POSTs. Only
//! process semaphores are shared between collectors. Router clones share both
//! sets of permits.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::task::Poll;
use std::time::Duration;

use futures::StreamExt as _;
use leptoskit_axum::axum;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::body::Body;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::http::HeaderValue;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::http::header;
use leptoskit_axum::axum::middleware;
use leptoskit_axum::axum::response::IntoResponse as _;
use leptoskit_axum::axum::response::Response;
use leptoskit_rpc as rpc;
use tokio::sync::Semaphore;

use super::Source;
use super::serve;

const PER_COLLECTOR: usize = 2;
const PER_PROCESS: usize = 8;
// A names file can expand to 64 MiB, four times the largest ordinary batch.
const NAMES_PER_COLLECTOR: usize = 1;
const NAMES_PER_PROCESS: usize = 2;
// Starting limits for dashboard viewers across both Live transports.
const LIVE_PER_COLLECTOR: usize = 4;
const LIVE_PER_PROCESS: usize = 32;
// Each POST to an event stream can buffer 1 MiB of frames.
const FRAMES_PER_COLLECTOR: usize = 2;
const FRAMES_PER_PROCESS: usize = 8;
const RETRY_AFTER: u64 = 1;
const BODY_TIMEOUT: Duration = Duration::from_secs(30);

pub(in crate::service) struct HttpCapacity {
	ordinary: Arc<Semaphore>,
	reports: Arc<Semaphore>,
	names: Arc<Semaphore>,
	pub(super) live: Arc<Semaphore>,
	pub(super) frames: Arc<Semaphore>,
	pub(super) body_timeout: Duration,
}

impl HttpCapacity {
	pub(super) fn new() -> Self {
		Self {
			ordinary: Arc::new(Semaphore::new(PER_PROCESS)),
			reports: Arc::new(Semaphore::new(PER_PROCESS)),
			names: Arc::new(Semaphore::new(NAMES_PER_PROCESS)),
			live: Arc::new(Semaphore::new(LIVE_PER_PROCESS)),
			frames: Arc::new(Semaphore::new(FRAMES_PER_PROCESS)),
			body_timeout: BODY_TIMEOUT,
		}
	}

	pub(in crate::service) fn limit_live(&self, live: rpc::server::Live) -> rpc::server::Live {
		live.connection_limit(Arc::new(Semaphore::new(LIVE_PER_COLLECTOR)))
			.connection_limit(Arc::clone(&self.live))
			.frame_limit(Arc::new(Semaphore::new(FRAMES_PER_COLLECTOR)))
			.frame_limit(Arc::clone(&self.frames))
	}

	pub(in crate::service) fn routes(
		&self,
		policy: &Source,
		operations: Router,
		batch: Router,
		reports: Router,
		names: Router,
	) -> Router {
		let gate = |process: &Arc<Semaphore>, limit| Gate {
			process: Arc::clone(process),
			collector: Arc::new(Semaphore::new(limit)),
			body_timeout: self.body_timeout,
		};
		let ordinary = gate(&self.ordinary, PER_COLLECTOR);
		let reports = gate(&self.reports, PER_COLLECTOR)
			.wrap(policy.guard(reports, |p| p.crashes), Format::Json);
		let names = gate(&self.names, NAMES_PER_COLLECTOR)
			.wrap(policy.guard(names, |p| p.crashes), Format::Json);

		// RPC identifies callers and checks policy inside the operation router.
		ordinary
			.wrap(operations, Format::Rpc)
			.merge(ordinary.wrap(policy.guard(batch, |p| p.analytics), Format::Json))
			.merge(reports)
			.merge(names)
	}
}

#[derive(Clone)]
struct Gate {
	process: Arc<Semaphore>,
	collector: Arc<Semaphore>,
	body_timeout: Duration,
}

impl Gate {
	fn wrap(&self, router: Router, format: Format) -> Router {
		let gate = self.clone();
		router.route_layer(middleware::from_fn(move |request, next| {
			gate.clone().run(request, next, format)
		}))
	}

	async fn run(self, request: Request, next: middleware::Next, format: Format) -> Response {
		let Ok(_local) = self.collector.try_acquire() else {
			return format.busy();
		};
		let Ok(_shared) = self.process.try_acquire() else {
			return format.busy();
		};

		let expired = Arc::new(AtomicBool::new(false));
		let request =
			request.map(|body| with_deadline(body, self.body_timeout, Arc::clone(&expired)));
		let response = next.run(request).await;

		// The existing body readers map all stream errors to 413. Only
		// translate the deadline we triggered, leaving size errors intact.
		if expired.load(Relaxed) {
			return format.timeout();
		}

		response
	}
}

// Start one deadline on the first body poll. Never time out the handler
// itself: it may already be committing a write.
fn with_deadline(body: Body, limit: Duration, expired: Arc<AtomicBool>) -> Body {
	let mut data = body.into_data_stream();
	let mut deadline = Box::pin(async move { tokio::time::sleep(limit).await });
	Body::from_stream(futures::stream::poll_fn(move |cx| {
		if deadline.as_mut().poll(cx).is_ready() {
			expired.store(true, Relaxed);
			let error = std::io::Error::from(std::io::ErrorKind::TimedOut);
			return Poll::Ready(Some(Err(axum::Error::new(error))));
		}

		data.poll_next_unpin(cx)
	}))
}

#[derive(Clone, Copy)]
enum Format {
	Rpc,
	Json,
}

impl Format {
	fn busy(self) -> Response {
		self.retry(&rpc::Error::rate_limited(Duration::from_secs(RETRY_AFTER)))
	}

	fn timeout(self) -> Response {
		self.retry(&rpc::Error::Refused {
			status: 408,
			code: "request_timeout".into(),
			message: "the request body took too long".into(),
		})
	}

	fn retry(self, error: &rpc::Error) -> Response {
		let status = StatusCode::from_u16(error.status()).expect("valid refusal status");

		let mut response = match self {
			Self::Json => serve::error_response(status, error.message()),
			Self::Rpc => {
				// Admission runs outside the RPC protocol layer.
				let support = rpc::ProtocolSupport::default();
				let mut response = (status, error.to_wire()).into_response();
				let headers = response.headers_mut();
				headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
				headers.insert(rpc::protocol::MINIMUM, support.protocol_minimum().into());
				headers.insert(rpc::protocol::CURRENT, support.current_protocol().into());
				response
			}
		};

		response
			.headers_mut()
			.insert(header::RETRY_AFTER, RETRY_AFTER.into());
		response
	}
}
