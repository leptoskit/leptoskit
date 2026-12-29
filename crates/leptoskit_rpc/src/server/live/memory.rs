//! A session over an in-memory pipe, for tests: the client's frames go
//! straight to the session, and its frames straight back, with no socket.
//!
//! Each connection is identified the way the WebSocket's upgrade would be,
//! from the headers the test set, so a test can sign in by setting a
//! cookie or by handing the client a bearer token.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use axum::http::HeaderMap;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use leptoskit_query::BoxFuture;
use tokio::sync::mpsc;
use tokio::sync::watch;

use super::INCOMING;
use super::Incoming;
use super::Live;
use super::OUTGOING;
use super::Opened;
use super::Outbound;
use crate::client::live::Connection;
use crate::client::live::Transport;
use crate::server::transport::socket::read;

/// Cumulative wire traffic observed on an in-memory [`Pipe`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveTraffic {
	/// Total transport connect attempts (including failed ones during outages).
	pub connects: u64,
	/// Client-to-server frames written by the client.
	pub frames_sent: u64,
	/// Server-to-client frames delivered to the client.
	pub frames_received: u64,
	/// Total client-to-server frame bytes written by the client.
	pub tx_bytes: u64,
	/// Total server-to-client frame bytes delivered to the client.
	pub rx_bytes: u64,
}

#[derive(Default)]
struct TrafficCounters {
	connects: AtomicU64,
	frames_sent: AtomicU64,
	frames_received: AtomicU64,
	tx_bytes: AtomicU64,
	rx_bytes: AtomicU64,
}

impl TrafficCounters {
	fn snapshot(&self) -> LiveTraffic {
		LiveTraffic {
			connects: self.connects.load(Ordering::Relaxed),
			frames_sent: self.frames_sent.load(Ordering::Relaxed),
			frames_received: self.frames_received.load(Ordering::Relaxed),
			tx_bytes: self.tx_bytes.load(Ordering::Relaxed),
			rx_bytes: self.rx_bytes.load(Ordering::Relaxed),
		}
	}
}

/// Opens in-memory sessions on a [`Live`].
#[derive(Clone)]
pub(crate) struct Pipe {
	live: Live,
	headers: Arc<Mutex<HeaderMap>>,
	/// Bumped to drop every open connection; `true` while new ones fail.
	down: watch::Sender<(u64, bool)>,
	/// Any connection opened before this generation silently blackholes frames
	/// without closing, simulating a half-open socket after sleep or roaming.
	silent_before: Arc<AtomicU64>,
	/// When true, all connections (including newly opened ones) silently
	/// blackhole frames without closing.
	silent_all: Arc<AtomicBool>,
	traffic: Arc<TrafficCounters>,
}

impl Pipe {
	pub(crate) fn new(live: &Live) -> Self {
		Self {
			live: live.clone(),
			headers: Arc::new(Mutex::new(HeaderMap::new())),
			down: watch::channel((0, false)).0,
			silent_before: Arc::new(AtomicU64::new(0)),
			silent_all: Arc::new(AtomicBool::new(false)),
			traffic: Arc::new(TrafficCounters::default()),
		}
	}

	/// Sets a header every new connection's request carries.
	pub(crate) fn header(&self, name: &str, value: Option<&str>) {
		let Ok(name) = HeaderName::try_from(name) else {
			return;
		};
		let mut headers = self.headers.lock().unwrap_or_else(PoisonError::into_inner);

		match value.and_then(|value| HeaderValue::try_from(value).ok()) {
			Some(value) => {
				headers.insert(name, value);
			}
			None => {
				headers.remove(name);
			}
		}
	}

	/// Drops every open connection, and with `offline`, fails new ones
	/// until it is called again without.
	pub(crate) fn outage(&self, offline: bool) {
		self.down.send_modify(|(epoch, down)| {
			*epoch += 1;
			*down = offline;
		});
	}

	/// Blackholes frames on every currently open connection without closing
	/// them, while allowing newly dialed connections to communicate normally.
	pub(crate) fn silence_existing(&self) {
		self.silent_before.fetch_add(1, Ordering::SeqCst);
	}

	/// When `silent` is true, blackholes frames on every open and newly dialed
	/// connection without closing them.
	pub(crate) fn silent(&self, silent: bool) {
		self.silent_all.store(silent, Ordering::SeqCst);
	}

	/// Snapshot of wire frames, bytes, and connect attempts observed so far.
	pub(crate) fn traffic(&self) -> LiveTraffic {
		self.traffic.snapshot()
	}

	/// Whether new connections fail.
	pub(crate) fn is_down(&self) -> bool {
		self.down.borrow().1
	}
}

impl Transport for Pipe {
	fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
		let pipe = self.clone();
		Box::pin(async move {
			pipe.traffic.connects.fetch_add(1, Ordering::Relaxed);
			if pipe.is_down() {
				return Err("the network is down".to_owned());
			}

			let mut request = http::Request::builder().uri("/live");

			for (name, value) in pipe
				.headers
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.iter()
			{
				request = request.header(name, value);
			}

			let (parts, ()) = request
				.body(())
				.map_err(|error| error.to_string())?
				.into_parts();
			let identity = pipe
				.live
				.inner
				.identify
				.identify(&parts)
				.await
				.map_err(|error| error.message().to_owned())?;

			let number = pipe.live.next_number();
			let (out, outgoing) = mpsc::channel::<Outbound>(OUTGOING);
			let (frames, incoming) = mpsc::channel::<Incoming>(INCOMING);
			let live = pipe.live.clone();
			tokio::spawn(async move {
				live.serve(Opened {
					number,
					connection: format!("live-{number}"),
					identity,
					frames: incoming,
					out,
					resume_floor: None,
					caller: Arc::new(Mutex::new(None)),
					address: None,
				})
				.await;
			});

			let mut down = pipe.down.subscribe();
			down.mark_unchanged();
			let generation = pipe.silent_before.load(Ordering::SeqCst);
			Ok(Box::new(Memory {
				frames,
				outgoing: Arc::new(tokio::sync::Mutex::new(outgoing)),
				down: Arc::new(tokio::sync::Mutex::new(down)),
				generation,
				silent_before: Arc::clone(&pipe.silent_before),
				silent_all: Arc::clone(&pipe.silent_all),
				traffic: Arc::clone(&pipe.traffic),
			}) as Box<dyn Connection>)
		})
	}
}

/// One in-memory connection.
struct Memory {
	frames: mpsc::Sender<Incoming>,
	outgoing: Arc<tokio::sync::Mutex<mpsc::Receiver<Outbound>>>,
	down: Arc<tokio::sync::Mutex<watch::Receiver<(u64, bool)>>>,
	generation: u64,
	silent_before: Arc<AtomicU64>,
	silent_all: Arc<AtomicBool>,
	traffic: Arc<TrafficCounters>,
}

impl Memory {
	fn is_silenced(&self) -> bool {
		self.silent_all.load(Ordering::SeqCst)
			|| self.silent_before.load(Ordering::SeqCst) > self.generation
	}
}

impl Connection for Memory {
	fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
		let frames = self.frames.clone();
		let silenced = self.is_silenced();
		let traffic = Arc::clone(&self.traffic);
		Box::pin(async move {
			traffic.frames_sent.fetch_add(1, Ordering::Relaxed);
			traffic
				.tx_bytes
				.fetch_add(text.len() as u64, Ordering::Relaxed);
			if silenced {
				return Ok(());
			}
			frames
				.send(read(&text))
				.await
				.map_err(|_| "the session closed".to_owned())
		})
	}

	fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
		let outgoing = Arc::clone(&self.outgoing);
		let down = Arc::clone(&self.down);
		let generation = self.generation;
		let silent_before = Arc::clone(&self.silent_before);
		let silent_all = Arc::clone(&self.silent_all);
		let traffic = Arc::clone(&self.traffic);
		Box::pin(async move {
			let mut outgoing = outgoing.lock().await;
			let mut down = down.lock().await;

			loop {
				tokio::select! {
					outbound = outgoing.recv() => match outbound {
						Some(Outbound::Frame { text, .. }) => {
							if silent_all.load(Ordering::SeqCst)
								|| silent_before.load(Ordering::SeqCst) > generation
							{
								continue;
							}
							traffic.frames_received.fetch_add(1, Ordering::Relaxed);
							traffic.rx_bytes.fetch_add(text.len() as u64, Ordering::Relaxed);
							return Ok(Some(text));
						}
						Some(Outbound::Heartbeat) => {}
						None => return Ok(None),
					},

					// An outage drops the connection.
					_ = down.changed() => return Ok(None),
				}
			}
		})
	}
}
