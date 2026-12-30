//! Ranked multi-route failover, make-before-break route upgrades, preflight
//! identity verification, and zero-packet local egress IP change detection.
//!
//! Apps that can reach their backend over more than one path (for example
//! loopback, LAN, tailnet, public HTTPS, and relay) rank endpoints with
//! [`RouteKind`]. [`MultiRouteTransport`] remembers the last-working route,
//! runs bounded parallel preflights that verify `expected_env_id` and block
//! `https -> http` security downgrades, backs off silent routes up to 30
//! minutes, enforces a 5-minute anti-flap cooldown on unstable higher-ranked
//! routes, and upgrades back to a better route make-before-break while leaving
//! in-flight actions and non-resumable streams uninterrupted.
#![cfg_attr(
	not(any(
		test,
		feature = "postgres",
		feature = "sqlite",
		all(
			target_arch = "wasm32",
			target_os = "unknown",
			any(feature = "web", feature = "guest")
		)
	)),
	allow(
		dead_code,
		reason = "MultiRouteTransport is instantiated only on wasm clients or in database/unit tests"
	)
)]

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::task::Poll;
use std::time::Duration;

use leptoskit_query::BoxFuture;
use serde::Deserialize;
use serde::Serialize;

use super::live::Connection;
use super::live::MonotonicInstant;
use super::live::Transport;

/// Default parallel preflight timeout before falling back to an already-ready
/// lower-ranked route (`2.5 s`).
pub const DEFAULT_PREFLIGHT_TIMEOUT_MS: u64 = 2_500;

/// Default cooldown before attempting a make-before-break upgrade back to a
/// higher-ranked route that recently dropped or flapped (`5 min`).
pub const DEFAULT_UPGRADE_COOLDOWN_MS: u64 = 5 * 60 * 1_000;

/// Default base backoff applied to a route that fails preflight or dial (`10 s`).
pub const DEFAULT_SILENT_BACKOFF_BASE_MS: u64 = 10_000;

/// Default maximum backoff applied to a repeatedly silent route (`30 min`).
pub const DEFAULT_SILENT_BACKOFF_MAX_MS: u64 = 30 * 60 * 1_000;

/// Connections that survive less than this duration before dropping are
/// treated as flapping and enter [`RoutePolicy::upgrade_cooldown`].
const FLAP_UPTIME_THRESHOLD_MS: u64 = 30_000;

/// Priority tier of a backend route. Lower variants are preferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
	/// Same-device loopback (`127.0.0.1`, `::1`, `localhost`).
	Loopback = 0,
	/// Direct local-area network endpoint.
	Lan = 1,
	/// Mesh / VPN overlay endpoint (for example Tailscale or `WireGuard`).
	Tailnet = 2,
	/// Direct public internet endpoint.
	Public = 3,
	/// Relayed fallback endpoint.
	Relay = 4,
}

/// One candidate backend endpoint in a multi-route list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteEndpoint {
	/// Stable caller-chosen identifier used for remembering last-working routes
	/// and per-route backoff state.
	pub id: String,
	/// Origin URL, such as `https://macbook.local:4242` or `http://127.0.0.1:4242`.
	pub origin: String,
	/// Route priority tier (`Loopback` highest, `Relay` lowest).
	pub kind: RouteKind,
	/// Expected server environment identity verified by preflight before
	/// sending credentials or upgrading the WebSocket.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub expected_env_id: Option<String>,
}

impl RouteEndpoint {
	/// Builds a route endpoint with no `expected_env_id` assertion.
	#[must_use]
	pub fn new(id: impl Into<String>, origin: impl Into<String>, kind: RouteKind) -> Self {
		Self {
			id: id.into(),
			origin: origin.into(),
			kind,
			expected_env_id: None,
		}
	}

	/// Requires preflight to report `env_id` before credentials are sent.
	#[must_use]
	pub fn expected_env_id(mut self, env_id: impl Into<String>) -> Self {
		self.expected_env_id = Some(env_id.into());
		self
	}

	/// Returns `true` when the endpoint uses TLS (`https://` or `wss://`).
	#[must_use]
	pub fn is_tls(&self) -> bool {
		let lower = self.origin.trim().to_ascii_lowercase();
		lower.starts_with("https://") || lower.starts_with("wss://")
	}

	/// Returns `true` when the endpoint explicitly targets a local loopback host.
	#[must_use]
	pub fn is_loopback_origin(&self) -> bool {
		if self.kind != RouteKind::Loopback {
			return false;
		}
		let lower = self.origin.trim().to_ascii_lowercase();
		let rest = lower
			.strip_prefix("http://")
			.or_else(|| lower.strip_prefix("https://"))
			.or_else(|| lower.strip_prefix("ws://"))
			.or_else(|| lower.strip_prefix("wss://"))
			.unwrap_or(&lower);
		let authority = rest.split('/').next().unwrap_or("");
		let host = if authority.starts_with('[') {
			authority.split(']').next().unwrap_or("")
		} else {
			authority.split(':').next().unwrap_or("")
		};
		matches!(host, "localhost" | "127.0.0.1" | "[::1")
	}
}

/// Failover, anti-flap, and security policy for [`MultiRouteTransport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePolicy {
	/// Maximum time to wait for higher-ranked preflights before falling back
	/// to an already-ready lower-ranked route.
	pub preflight_timeout: Duration,
	/// Minimum wait before retrying a make-before-break upgrade to a route
	/// that recently dropped or flapped.
	pub upgrade_cooldown: Duration,
	/// Initial exponential backoff applied to a silent or failing route.
	pub silent_backoff_base: Duration,
	/// Upper bound on per-route exponential silence backoff.
	pub silent_backoff_max: Duration,
	/// When `true` and any configured route uses TLS (`https://` / `wss://`),
	/// refuses non-TLS network routes so failover never downgrades `https` to
	/// cleartext `http`.
	pub refuse_tls_downgrade: bool,
	/// Permits cleartext `http://127.0.0.1` / `localhost` / `[::1]` loopback
	/// routes alongside TLS remote routes when [`refuse_tls_downgrade`] is set.
	pub allow_plaintext_loopback: bool,
}

impl Default for RoutePolicy {
	fn default() -> Self {
		Self {
			preflight_timeout: Duration::from_millis(DEFAULT_PREFLIGHT_TIMEOUT_MS),
			upgrade_cooldown: Duration::from_millis(DEFAULT_UPGRADE_COOLDOWN_MS),
			silent_backoff_base: Duration::from_millis(DEFAULT_SILENT_BACKOFF_BASE_MS),
			silent_backoff_max: Duration::from_millis(DEFAULT_SILENT_BACKOFF_MAX_MS),
			refuse_tls_downgrade: true,
			allow_plaintext_loopback: true,
		}
	}
}

/// Identity metadata returned by a [`RoutePreflight`] probe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreflightResult {
	/// Optional server environment identifier returned by the endpoint's
	/// health/identity probe.
	pub env_id: Option<String>,
}

/// Checks route reachability and server environment identity before credentials
/// are transmitted over a candidate route.
pub trait RoutePreflight: Send + Sync + 'static {
	/// Probes `endpoint` and returns its reported identity metadata or an error.
	fn check(
		&self,
		endpoint: &RouteEndpoint,
	) -> BoxFuture<'static, Result<PreflightResult, String>>;
}

/// Default preflight that accepts routes without an `expected_env_id` assertion
/// and rejects routes that demand environment verification when no verifier is
/// installed.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopPreflight;

impl RoutePreflight for NoopPreflight {
	fn check(
		&self,
		endpoint: &RouteEndpoint,
	) -> BoxFuture<'static, Result<PreflightResult, String>> {
		let result = if endpoint.expected_env_id.is_some() {
			Err(
				"route requires expected_env_id verification but no preflight is installed"
					.to_owned(),
			)
		} else {
			Ok(PreflightResult { env_id: None })
		};
		Box::pin(std::future::ready(result))
	}
}

/// Zero-PII runtime counters and active route state for observability and tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteMetrics {
	/// Currently active route ID, if connected.
	pub active_route_id: Option<String>,
	/// Priority tier of the currently active route, if connected.
	pub active_route_kind: Option<RouteKind>,
	/// Most recent working route ID remembered for fast reconnects.
	pub last_working_route_id: Option<String>,
	/// Number of failovers to a lower-ranked route.
	pub failovers: u64,
	/// Number of upgrades to a higher-ranked route.
	pub upgrades: u64,
}

/// Dialer callback opening a raw [`Connection`] for one [`RouteEndpoint`].
pub(crate) type RouteDialFn = Arc<
	dyn Fn(&RouteEndpoint) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> + Send + Sync,
>;

struct RouteState {
	endpoints: Vec<RouteEndpoint>,
	policy: RoutePolicy,
	last_working_id: Option<String>,
	active_route_id: Option<String>,
	/// Optional shared origin slot mirrored to HTTP `Remote` clients whenever
	/// a route connects or commits a make-before-break upgrade.
	active_origin: Option<Arc<RwLock<Option<String>>>>,
	pending_upgrade: Option<RouteEndpoint>,
	/// Minimum hold deadline after connecting to a route before automatic
	/// background upgrade probing begins; cleared immediately on network change.
	route_hold_until: Option<MonotonicInstant>,
	silent_until: HashMap<String, MonotonicInstant>,
	silent_failures: HashMap<String, u32>,
	upgrade_cooldown_until: HashMap<String, MonotonicInstant>,
	failovers: u64,
	upgrades: u64,
}

impl RouteState {
	fn has_tls_route(&self) -> bool {
		self.endpoints.iter().any(RouteEndpoint::is_tls)
	}

	fn is_security_eligible(&self, endpoint: &RouteEndpoint) -> bool {
		if !self.policy.refuse_tls_downgrade || !self.has_tls_route() || endpoint.is_tls() {
			return true;
		}
		self.policy.allow_plaintext_loopback && endpoint.is_loopback_origin()
	}

	fn endpoint_by_id(&self, id: &str) -> Option<&RouteEndpoint> {
		self.endpoints.iter().find(|endpoint| endpoint.id == id)
	}

	fn is_silent(&self, id: &str, now: MonotonicInstant) -> bool {
		self.silent_until
			.get(id)
			.is_some_and(|until| now.remaining_ms_until(*until) > 0)
	}

	fn is_in_upgrade_cooldown(&self, id: &str, now: MonotonicInstant) -> bool {
		self.upgrade_cooldown_until
			.get(id)
			.is_some_and(|until| now.remaining_ms_until(*until) > 0)
	}

	fn hold_remaining_ms(&self, now: MonotonicInstant) -> u64 {
		self.route_hold_until
			.map_or(0, |until| now.remaining_ms_until(until))
	}

	fn record_silent_failure(&mut self, id: &str, now: MonotonicInstant) {
		let failures = self
			.silent_failures
			.entry(id.to_owned())
			.and_modify(|count| *count = count.saturating_add(1))
			.or_insert(0);
		let shift = (*failures).min(16);
		let base_ms =
			u64::try_from(self.policy.silent_backoff_base.as_millis()).unwrap_or(u64::MAX);
		let max_ms = u64::try_from(self.policy.silent_backoff_max.as_millis()).unwrap_or(u64::MAX);
		let delay_ms = base_ms.saturating_mul(1_u64 << shift).min(max_ms);
		self.silent_until
			.insert(id.to_owned(), now.checked_add_ms(delay_ms));
	}

	fn record_upgrade_cooldown(&mut self, id: &str, now: MonotonicInstant) {
		let cooldown_ms =
			u64::try_from(self.policy.upgrade_cooldown.as_millis()).unwrap_or(u64::MAX);
		self.upgrade_cooldown_until
			.insert(id.to_owned(), now.checked_add_ms(cooldown_ms));
	}

	fn record_connected(&mut self, chosen: &RouteEndpoint, is_upgrade_cutover: bool) {
		let previous_kind = self
			.active_route_id
			.as_deref()
			.and_then(|id| self.endpoint_by_id(id))
			.map(|endpoint| endpoint.kind);
		let previous_id = self.active_route_id.clone();

		let now = MonotonicInstant::now();
		let cooldown_ms =
			u64::try_from(self.policy.upgrade_cooldown.as_millis()).unwrap_or(u64::MAX);
		self.route_hold_until = Some(now.checked_add_ms(cooldown_ms));
		self.silent_failures.remove(&chosen.id);
		self.silent_until.remove(&chosen.id);
		self.active_route_id = Some(chosen.id.clone());
		self.last_working_id = Some(chosen.id.clone());
		if let Some(slot) = &self.active_origin {
			let normalized = chosen.origin.trim_end_matches('/').to_owned();
			*slot.write().unwrap_or_else(PoisonError::into_inner) = Some(normalized);
		}

		if is_upgrade_cutover {
			self.upgrades = self.upgrades.saturating_add(1);
			return;
		}

		if let (Some(prev_id), Some(prev_kind)) = (previous_id, previous_kind)
			&& prev_id != chosen.id
		{
			if chosen.kind > prev_kind {
				self.failovers = self.failovers.saturating_add(1);
			} else if chosen.kind < prev_kind {
				self.upgrades = self.upgrades.saturating_add(1);
			}
		}
	}

	fn connect_candidates(&self, now: MonotonicInstant) -> Vec<RouteEndpoint> {
		let eligible: Vec<RouteEndpoint> = self
			.endpoints
			.iter()
			.filter(|endpoint| self.is_security_eligible(endpoint))
			.cloned()
			.collect();

		let mut active: Vec<RouteEndpoint> = eligible
			.iter()
			.filter(|endpoint| !self.is_silent(&endpoint.id, now))
			.cloned()
			.collect();

		if active.is_empty() {
			active = eligible;
		}

		// Prefer the last-working route first when it is still eligible and
		// not backed off, so reconnects stay sticky and avoid unnecessary probe hops.
		if let Some(last_id) = &self.last_working_id
			&& let Some(pos) = active.iter().position(|endpoint| &endpoint.id == last_id)
			&& pos > 0
		{
			let preferred = active.remove(pos);
			active.insert(0, preferred);
		}

		active
	}

	fn upgrade_candidates(&self, now: MonotonicInstant) -> Vec<RouteEndpoint> {
		if self.hold_remaining_ms(now) > 0 {
			return Vec::new();
		}
		let Some(active_kind) = self
			.active_route_id
			.as_deref()
			.and_then(|id| self.endpoint_by_id(id))
			.map(|endpoint| endpoint.kind)
		else {
			return Vec::new();
		};

		self.endpoints
			.iter()
			.filter(|endpoint| {
				endpoint.kind < active_kind
					&& self.is_security_eligible(endpoint)
					&& !self.is_silent(&endpoint.id, now)
					&& !self.is_in_upgrade_cooldown(&endpoint.id, now)
			})
			.cloned()
			.collect()
	}

	fn next_upgrade_delay(&self, now: MonotonicInstant) -> Option<Duration> {
		let active_kind = self
			.active_route_id
			.as_deref()
			.and_then(|id| self.endpoint_by_id(id))
			.map(|endpoint| endpoint.kind)?;
		let hold_ms = self.hold_remaining_ms(now);

		let mut earliest_ms: Option<u64> = None;
		for endpoint in &self.endpoints {
			if endpoint.kind >= active_kind || !self.is_security_eligible(endpoint) {
				continue;
			}
			let silent_ms = self
				.silent_until
				.get(&endpoint.id)
				.map_or(0, |until| now.remaining_ms_until(*until));
			let cooldown_ms = self
				.upgrade_cooldown_until
				.get(&endpoint.id)
				.map_or(0, |until| now.remaining_ms_until(*until));
			let wait_ms = silent_ms.max(cooldown_ms).max(hold_ms);
			earliest_ms = Some(earliest_ms.map_or(wait_ms, |best| best.min(wait_ms)));
		}

		earliest_ms.map(Duration::from_millis)
	}
}

/// Ranked multi-route [`Transport`] supporting parallel preflight identity
/// checks, TLS downgrade refusal, sticky last-working route selection,
/// exponential silence backoff, anti-flap cooldown, and make-before-break
/// route upgrades.
#[derive(Clone)]
pub(crate) struct MultiRouteTransport {
	state: Arc<Mutex<RouteState>>,
	preflight: Arc<dyn RoutePreflight>,
	dialer: RouteDialFn,
}

impl MultiRouteTransport {
	pub(crate) fn new(
		mut endpoints: Vec<RouteEndpoint>,
		policy: RoutePolicy,
		preflight: Arc<dyn RoutePreflight>,
		dialer: RouteDialFn,
	) -> Self {
		// Stable rank ordering: Loopback -> Lan -> Tailnet -> Public -> Relay.
		endpoints.sort_by_key(|endpoint| endpoint.kind);
		Self {
			state: Arc::new(Mutex::new(RouteState {
				endpoints,
				policy,
				last_working_id: None,
				active_route_id: None,
				active_origin: None,
				pending_upgrade: None,
				route_hold_until: None,
				silent_until: HashMap::new(),
				silent_failures: HashMap::new(),
				upgrade_cooldown_until: HashMap::new(),
				failovers: 0,
				upgrades: 0,
			})),
			preflight,
			dialer,
		}
	}

	/// Shares a dynamic active-origin slot that updates whenever a route
	/// connects or commits a make-before-break upgrade so HTTP RPC calls
	/// follow the live failover origin without changing [`super::ClientConfig`].
	#[cfg_attr(
		not(any(
			test,
			all(
				target_arch = "wasm32",
				target_os = "unknown",
				any(feature = "web", feature = "guest")
			)
		)),
		allow(
			dead_code,
			reason = "only wasm multi-route clients and tests bind an HTTP active-origin slot"
		)
	)]
	#[must_use]
	pub(crate) fn with_active_origin(self, active_origin: Arc<RwLock<Option<String>>>) -> Self {
		lock(&self.state).active_origin = Some(active_origin);
		self
	}

	/// Seeds the initial preferred route ID from persisted device state so cold
	/// starts try the last-working route immediately.
	#[cfg_attr(
		not(any(test, feature = "postgres", feature = "sqlite")),
		allow(
			dead_code,
			reason = "used by the in-memory multi-route test harness and unit tests"
		)
	)]
	#[must_use]
	pub(crate) fn with_initial_preferred(self, route_id: Option<String>) -> Self {
		lock(&self.state).last_working_id = route_id;
		self
	}

	/// Current route selection metrics and active route metadata.
	#[cfg_attr(
		not(any(test, feature = "postgres", feature = "sqlite")),
		allow(
			dead_code,
			reason = "used by the in-memory multi-route test harness and unit tests"
		)
	)]
	#[must_use]
	pub(crate) fn metrics(&self) -> RouteMetrics {
		let guard = lock(&self.state);
		let active_route_kind = guard
			.active_route_id
			.as_deref()
			.and_then(|id| guard.endpoint_by_id(id))
			.map(|endpoint| endpoint.kind);
		RouteMetrics {
			active_route_id: guard.active_route_id.clone(),
			active_route_kind,
			last_working_route_id: guard.last_working_id.clone(),
			failovers: guard.failovers,
			upgrades: guard.upgrades,
		}
	}
}

struct PreflightOutcome {
	ready: Vec<RouteEndpoint>,
	failed_ids: Vec<String>,
}

/// Runs preflight checks for `candidates` in parallel up to `timeout`.
/// Returns immediately as soon as the highest-priority passing candidate has
/// no still-pending higher-priority candidate ahead of it.
async fn run_parallel_preflights(
	candidates: Vec<RouteEndpoint>,
	preflight: Arc<dyn RoutePreflight>,
	timeout: Duration,
) -> PreflightOutcome {
	if candidates.is_empty() {
		return PreflightOutcome {
			ready: Vec::new(),
			failed_ids: Vec::new(),
		};
	}

	let mut pending: Vec<Option<BoxFuture<'static, Result<PreflightResult, String>>>> = candidates
		.iter()
		.map(|endpoint| Some(preflight.check(endpoint)))
		.collect();
	let mut results: Vec<Option<Result<(), String>>> = vec![None; candidates.len()];
	let mut timer = leptoskit_query::has_timer().then(|| leptoskit_query::try_sleep(timeout));

	futures::future::poll_fn(|cx| {
		for idx in 0..pending.len() {
			let Some(fut) = pending[idx].as_mut() else {
				continue;
			};
			if let Poll::Ready(res) = fut.as_mut().poll(cx) {
				pending[idx] = None;
				let verified = match res {
					Ok(info) => verify_env_identity(&candidates[idx], &info),
					Err(err) => Err(err),
				};
				results[idx] = Some(verified);
			}
		}

		if let Some(best_ready) = results.iter().position(|r| matches!(r, Some(Ok(()))))
			&& results[..best_ready]
				.iter()
				.all(|r| matches!(r, Some(Err(_))))
		{
			return Poll::Ready(());
		}

		if results.iter().all(Option::is_some) {
			return Poll::Ready(());
		}

		if let Some(sleep) = timer.as_mut()
			&& let Poll::Ready(_) = sleep.as_mut().poll(cx)
		{
			return Poll::Ready(());
		}

		Poll::Pending
	})
	.await;

	let mut ready = Vec::new();
	let mut failed_ids = Vec::new();
	for (endpoint, outcome) in candidates.into_iter().zip(results) {
		match outcome {
			Some(Ok(())) => ready.push(endpoint),
			Some(Err(_)) | None => failed_ids.push(endpoint.id),
		}
	}

	PreflightOutcome { ready, failed_ids }
}

fn verify_env_identity(endpoint: &RouteEndpoint, info: &PreflightResult) -> Result<(), String> {
	if let Some(expected) = &endpoint.expected_env_id
		&& info.env_id.as_deref() != Some(expected.as_str())
	{
		return Err(format!(
			"route {} reported env_id {:?}, expected {expected:?}",
			endpoint.id, info.env_id
		));
	}
	Ok(())
}

impl Transport for MultiRouteTransport {
	fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
		let state = Arc::clone(&self.state);
		let preflight = Arc::clone(&self.preflight);
		let dialer = Arc::clone(&self.dialer);

		Box::pin(async move {
			let (candidates, timeout) = {
				let guard = lock(&state);
				let now = MonotonicInstant::now();
				(
					guard.connect_candidates(now),
					guard.policy.preflight_timeout,
				)
			};

			if candidates.is_empty() {
				return Err("no security-eligible routes configured".to_owned());
			}

			let outcome = run_parallel_preflights(candidates, preflight, timeout).await;
			{
				let mut guard = lock(&state);
				let now = MonotonicInstant::now();
				for failed_id in &outcome.failed_ids {
					guard.record_silent_failure(failed_id, now);
				}
			}

			let mut last_err = "all routes failed preflight".to_owned();
			for endpoint in outcome.ready {
				match dialer(&endpoint).await {
					Ok(conn) => {
						lock(&state).record_connected(&endpoint, false);
						return Ok(conn);
					}
					Err(err) => {
						let now = MonotonicInstant::now();
						lock(&state).record_silent_failure(&endpoint.id, now);
						last_err = err;
					}
				}
			}

			Err(last_err)
		})
	}

	fn upgrade_probe_delay(&self) -> Option<Duration> {
		let guard = lock(&self.state);
		guard.next_upgrade_delay(MonotonicInstant::now())
	}

	fn probe_better_route(
		&self,
	) -> Option<BoxFuture<'static, Result<Box<dyn Connection>, String>>> {
		let (candidates, timeout) = {
			let guard = lock(&self.state);
			let now = MonotonicInstant::now();
			(
				guard.upgrade_candidates(now),
				guard.policy.preflight_timeout,
			)
		};

		if candidates.is_empty() {
			return None;
		}

		let state = Arc::clone(&self.state);
		let preflight = Arc::clone(&self.preflight);
		let dialer = Arc::clone(&self.dialer);

		Some(Box::pin(async move {
			let outcome = run_parallel_preflights(candidates, preflight, timeout).await;
			{
				let mut guard = lock(&state);
				let now = MonotonicInstant::now();
				for failed_id in &outcome.failed_ids {
					guard.record_silent_failure(failed_id, now);
					guard.record_upgrade_cooldown(failed_id, now);
				}
			}

			let mut last_err = "no higher-ranked route passed preflight".to_owned();
			for endpoint in outcome.ready {
				match dialer(&endpoint).await {
					Ok(conn) => {
						lock(&state).pending_upgrade = Some(endpoint);
						return Ok(conn);
					}
					Err(err) => {
						let mut guard = lock(&state);
						let now = MonotonicInstant::now();
						guard.record_silent_failure(&endpoint.id, now);
						guard.record_upgrade_cooldown(&endpoint.id, now);
						last_err = err;
					}
				}
			}

			Err(last_err)
		}))
	}

	fn commit_upgrade(&self) {
		let mut guard = lock(&self.state);
		if let Some(upgraded) = guard.pending_upgrade.take() {
			guard.record_connected(&upgraded, true);
		}
	}

	fn on_active_connection_lost(&self, uptime_ms: u64) {
		let mut guard = lock(&self.state);
		let Some(active_id) = guard.active_route_id.clone() else {
			return;
		};
		let now = MonotonicInstant::now();
		guard.record_silent_failure(&active_id, now);
		if uptime_ms < FLAP_UPTIME_THRESHOLD_MS {
			guard.record_upgrade_cooldown(&active_id, now);
		}
	}

	fn on_network_change(&self) {
		let mut guard = lock(&self.state);
		// Clear transient silence backoffs and post-connect hold so a newly
		// reachable LAN/Tailnet route is probed immediately while keeping
		// anti-flap cooldowns on recently-dropped routes intact.
		guard.route_hold_until = None;
		guard.silent_until.clear();
		guard.silent_failures.clear();
	}
}

/// Zero-packet local egress IP lookup using a connected UDP socket (`1.1.1.1:80`
/// with IPv6 fallback `[2606:4700:4700::1111]:80`). Only inspects the kernel
/// routing table and transmits zero packets.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn detect_local_egress_ip() -> Option<IpAddr> {
	if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0")
		&& socket.connect("1.1.1.1:80").is_ok()
		&& let Ok(addr) = socket.local_addr()
	{
		return Some(addr.ip());
	}

	if let Ok(socket) = std::net::UdpSocket::bind("[::]:0")
		&& socket.connect("[2606:4700:4700::1111]:80").is_ok()
		&& let Ok(addr) = socket.local_addr()
	{
		return Some(addr.ip());
	}

	None
}

/// Tracks the device's local egress IP to detect interface switches (such as
/// Wi-Fi to cellular or VPN transitions) without triggering on the initial
/// baseline reading.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EgressIpTracker {
	last_ip: Option<IpAddr>,
}

impl EgressIpTracker {
	/// Creates a new tracker with no baseline IP recorded yet.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// The most recently observed egress IP, if any.
	#[must_use]
	pub fn last_ip(&self) -> Option<IpAddr> {
		self.last_ip
	}

	/// Feeds the latest reading from [`detect_local_egress_ip`] (or a test
	/// fixture). Returns `true` only when transitioning from `Some(old)` to a
	/// different `Some(new)`; the initial `None -> Some(ip)` baseline and
	/// temporary `None` readings return `false`.
	pub fn observe(&mut self, current: Option<IpAddr>) -> bool {
		let Some(ip) = current else {
			return false;
		};
		match self.last_ip {
			None => {
				self.last_ip = Some(ip);
				false
			}
			Some(previous) if previous == ip => false,
			Some(_) => {
				self.last_ip = Some(ip);
				true
			}
		}
	}
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
	use std::net::Ipv4Addr;

	use super::*;

	#[test]
	fn route_kind_ranks_loopback_through_relay() {
		let mut kinds = [
			RouteKind::Relay,
			RouteKind::Public,
			RouteKind::Loopback,
			RouteKind::Tailnet,
			RouteKind::Lan,
		];
		kinds.sort();
		assert_eq!(
			kinds,
			[
				RouteKind::Loopback,
				RouteKind::Lan,
				RouteKind::Tailnet,
				RouteKind::Public,
				RouteKind::Relay,
			]
		);
	}

	#[test]
	fn tls_downgrade_guard_blocks_cleartext_network_routes_when_tls_exists() {
		let endpoints = vec![
			RouteEndpoint::new("local", "http://127.0.0.1:4242", RouteKind::Loopback),
			RouteEndpoint::new("lan-http", "http://192.168.1.10:4242", RouteKind::Lan),
			RouteEndpoint::new("public-https", "https://api.example.com", RouteKind::Public),
			RouteEndpoint::new("relay-http", "http://relay.example.com", RouteKind::Relay),
		];
		let state = RouteState {
			endpoints,
			policy: RoutePolicy::default(),
			last_working_id: None,
			active_route_id: None,
			active_origin: None,
			pending_upgrade: None,
			route_hold_until: None,
			silent_until: HashMap::new(),
			silent_failures: HashMap::new(),
			upgrade_cooldown_until: HashMap::new(),
			failovers: 0,
			upgrades: 0,
		};

		let eligible: Vec<&str> = state
			.endpoints
			.iter()
			.filter(|ep| state.is_security_eligible(ep))
			.map(|ep| ep.id.as_str())
			.collect();
		assert_eq!(eligible, vec!["local", "public-https"]);
	}

	#[test]
	fn egress_ip_tracker_ignores_baseline_and_detects_real_switches() {
		let mut tracker = EgressIpTracker::new();
		let wifi = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42));
		let cellular = IpAddr::V4(Ipv4Addr::new(10, 42, 0, 9));

		assert!(!tracker.observe(None));
		assert!(
			!tracker.observe(Some(wifi)),
			"initial baseline must not fire"
		);
		assert_eq!(tracker.last_ip(), Some(wifi));
		assert!(!tracker.observe(Some(wifi)), "unchanged IP must not fire");
		assert!(
			!tracker.observe(None),
			"transient None must not reset baseline"
		);
		assert!(tracker.observe(Some(cellular)), "IP switch must fire");
		assert_eq!(tracker.last_ip(), Some(cellular));
		assert!(!tracker.observe(Some(cellular)));
	}
}
