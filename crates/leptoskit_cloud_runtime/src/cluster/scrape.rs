//! Tick-scoped, singleflight scrape cache for cluster-wide Prometheus metrics,
//! per-node kubelet `/proxy/stats/summary` snapshots, and recently observed
//! namespace pod lists.
//!
//! During an observation tick across N environments, each Prometheus endpoint
//! and each node's kubelet summary is fetched and parsed into a
//! namespace-indexed snapshot at most once per tick (or TTL window), avoiding
//! repeated O(N) downloads and re-parses of cluster-wide telemetry.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Bound;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use k8s_openapi::api::core::v1::Pod;
use kube::Client;

/// Default TTL for cached egress telemetry and observed pod lists when a caller
/// does not explicitly delimit scrape ticks via
/// [`super::Cluster::begin_scrape_tick`].
pub(super) const DEFAULT_SCRAPE_CACHE_TTL: Duration = Duration::from_secs(15);

/// Maximum Prometheus exposition response body read for egress scraping.
const MAX_PROMETHEUS_BYTES: usize = 8 * 1024 * 1024;

struct CachedEntry<T> {
	generation: u64,
	fetched_at: Instant,
	value: T,
}

impl<T> CachedEntry<T> {
	fn is_fresh(&self, generation: u64, ttl: Duration) -> bool {
		!ttl.is_zero() && self.generation == generation && self.fetched_at.elapsed() < ttl
	}
}

/// Singleflight async cache slot coalescing concurrent scrapes within a tick.
struct ScrapeSlot<T> {
	inner: tokio::sync::Mutex<Option<CachedEntry<Option<Arc<T>>>>>,
}

impl<T> ScrapeSlot<T> {
	fn new() -> Self {
		Self {
			inner: tokio::sync::Mutex::new(None),
		}
	}

	async fn get_or_fetch<F, Fut>(
		&self,
		generation: &AtomicU64,
		ttl: Duration,
		fetch: F,
	) -> Option<Arc<T>>
	where
		F: FnOnce() -> Fut,
		Fut: Future<Output = Option<T>>,
	{
		if ttl.is_zero() {
			return fetch().await.map(Arc::new);
		}

		let mut guard = self.inner.lock().await;
		let current_generation = generation.load(Ordering::Acquire);

		if let Some(entry) = guard.as_ref()
			&& entry.is_fresh(current_generation, ttl)
		{
			return entry.value.clone();
		}

		let fetched = fetch().await.map(Arc::new);
		*guard = Some(CachedEntry {
			generation: current_generation,
			fetched_at: Instant::now(),
			value: fetched.clone(),
		});
		fetched
	}
}

/// Shared singleflight cache for one cluster's observation scrapes.
pub(super) struct ScrapeCache {
	generation: AtomicU64,
	ttl: Duration,
	prometheus: ScrapeSlot<PrometheusEgressSnapshot>,
	kubelet_nodes: Mutex<HashMap<String, Arc<ScrapeSlot<KubeletNodeSnapshot>>>>,
	observed_pods: Mutex<HashMap<String, CachedEntry<Vec<Pod>>>>,
}

impl ScrapeCache {
	pub(super) fn new(ttl: Duration) -> Self {
		Self {
			generation: AtomicU64::new(0),
			ttl,
			prometheus: ScrapeSlot::new(),
			kubelet_nodes: Mutex::new(HashMap::new()),
			observed_pods: Mutex::new(HashMap::new()),
		}
	}

	pub(super) fn ttl(&self) -> Duration {
		self.ttl
	}

	pub(super) fn generation(&self) -> u64 {
		self.generation.load(Ordering::Acquire)
	}

	/// Advances the tick generation and drops cached per-node kubelet slots
	/// and observed pod lists so the next scrape tick fetches fresh snapshots.
	pub(super) fn begin_tick(&self) {
		self.generation.fetch_add(1, Ordering::AcqRel);

		if let Ok(mut nodes) = self.kubelet_nodes.lock() {
			nodes.clear();
		}

		if let Ok(mut pods) = self.observed_pods.lock() {
			pods.clear();
		}
	}

	/// Stores the pod list observed for `namespace` so an immediately following
	/// `logs()` call in the same tick can reuse it without issuing a second
	/// Kubernetes pod `LIST`.
	pub(super) fn store_observed_pods(&self, namespace: &str, generation: u64, pods: Vec<Pod>) {
		if self.ttl.is_zero() {
			return;
		}

		if let Ok(mut guard) = self.observed_pods.lock() {
			guard.insert(
				namespace.to_owned(),
				CachedEntry {
					generation,
					fetched_at: Instant::now(),
					value: pods,
				},
			);
		}
	}

	/// Consumes the recently observed pod list for `namespace` if it is still
	/// fresh within the current scrape tick and TTL.
	pub(super) fn take_observed_pods(&self, namespace: &str) -> Option<Vec<Pod>> {
		if self.ttl.is_zero() {
			return None;
		}

		let generation = self.generation.load(Ordering::Acquire);
		let entry = self
			.observed_pods
			.lock()
			.ok()
			.and_then(|mut guard| guard.remove(namespace))?;

		entry.is_fresh(generation, self.ttl).then_some(entry.value)
	}

	/// Drops any cached observed pod list for `namespace` after a mutating
	/// cluster operation.
	pub(super) fn invalidate_namespace(&self, namespace: &str) {
		if let Ok(mut guard) = self.observed_pods.lock() {
			guard.remove(namespace);
		}
	}

	pub(super) async fn prometheus_egress(
		&self,
		http: &reqwest::Client,
		url: &str,
		namespace: &str,
		timeout: Duration,
	) -> Option<u64> {
		let snapshot = self
			.prometheus
			.get_or_fetch(&self.generation, self.ttl, || {
				fetch_prometheus_snapshot(http, url, timeout)
			})
			.await?;
		snapshot.egress_for_namespace(namespace)
	}

	pub(super) async fn kubelet_egress(
		&self,
		client: &Client,
		namespace: &str,
		pods: &[Pod],
		timeout: Duration,
	) -> Option<u64> {
		let nodes: BTreeSet<&str> = pods
			.iter()
			.map(|pod| {
				pod.spec
					.as_ref()?
					.node_name
					.as_deref()
					.filter(|name| valid_node_name(name))
			})
			.collect::<Option<_>>()?;

		if nodes.is_empty() {
			return None;
		}

		let mut total = 0_u64;

		for node in nodes {
			let snapshot = self.kubelet_node_snapshot(client, node, timeout).await?;
			total = total.saturating_add(snapshot.egress_for_namespace(namespace)?);
		}

		Some(total)
	}

	async fn kubelet_node_snapshot(
		&self,
		client: &Client,
		node: &str,
		timeout: Duration,
	) -> Option<Arc<KubeletNodeSnapshot>> {
		if self.ttl.is_zero() {
			return fetch_kubelet_node_snapshot(client, node, timeout)
				.await
				.map(Arc::new);
		}

		let slot = self.kubelet_slot(node);
		slot.get_or_fetch(&self.generation, self.ttl, || {
			fetch_kubelet_node_snapshot(client, node, timeout)
		})
		.await
	}

	fn kubelet_slot(&self, node: &str) -> Arc<ScrapeSlot<KubeletNodeSnapshot>> {
		if let Ok(mut nodes) = self.kubelet_nodes.lock() {
			if let Some(slot) = nodes.get(node) {
				return Arc::clone(slot);
			}

			let slot = Arc::new(ScrapeSlot::new());
			nodes.insert(node.to_owned(), Arc::clone(&slot));
			return slot;
		}

		Arc::new(ScrapeSlot::new())
	}
}

#[derive(serde::Deserialize)]
struct KubeletStatsSummary {
	#[serde(default)]
	pods: Vec<KubeletPodStats>,
}

#[derive(serde::Deserialize)]
struct KubeletPodStats {
	#[serde(rename = "podRef")]
	pod_ref: Option<KubeletPodRef>,
	network: Option<KubeletNetworkStats>,
}

#[derive(serde::Deserialize)]
struct KubeletPodRef {
	namespace: Option<String>,
}

#[derive(serde::Deserialize)]
struct KubeletNetworkStats {
	#[serde(rename = "txBytes")]
	tx_bytes: Option<u64>,
	#[serde(default)]
	interfaces: Vec<KubeletInterfaceStats>,
}

#[derive(serde::Deserialize)]
struct KubeletInterfaceStats {
	#[serde(rename = "txBytes")]
	tx_bytes: Option<u64>,
}

/// Pre-aggregated per-namespace network egress bytes parsed once from one
/// node's kubelet `/proxy/stats/summary` JSON payload.
struct KubeletNodeSnapshot {
	by_namespace: HashMap<String, u64>,
}

impl KubeletNodeSnapshot {
	fn from_summary(summary: &KubeletStatsSummary) -> Self {
		let mut by_namespace = HashMap::new();

		for pod in &summary.pods {
			let Some(namespace) = pod
				.pod_ref
				.as_ref()
				.and_then(|pod_ref| pod_ref.namespace.as_deref())
			else {
				continue;
			};

			if let Some(network) = &pod.network
				&& let Some(tx) = pod_network_tx_bytes(network)
			{
				add_saturating_hash(&mut by_namespace, namespace, tx);
			}
		}

		Self { by_namespace }
	}

	fn egress_for_namespace(&self, namespace: &str) -> Option<u64> {
		self.by_namespace.get(namespace).copied()
	}
}

fn valid_node_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 253
		&& !name.contains("..")
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

fn pod_network_tx_bytes(network: &KubeletNetworkStats) -> Option<u64> {
	if let Some(tx) = network.tx_bytes {
		return Some(tx);
	}

	let mut total = 0_u64;
	let mut saw_any = false;

	for iface in &network.interfaces {
		if let Some(tx) = iface.tx_bytes {
			total = total.saturating_add(tx);
			saw_any = true;
		}
	}

	saw_any.then_some(total)
}

async fn fetch_kubelet_node_snapshot(
	client: &Client,
	node: &str,
	timeout: Duration,
) -> Option<KubeletNodeSnapshot> {
	let request = http::Request::builder()
		.method(http::Method::GET)
		.uri(format!("/api/v1/nodes/{node}/proxy/stats/summary"))
		.body(Vec::new())
		.ok()?;
	let summary = tokio::time::timeout(timeout, client.request::<KubeletStatsSummary>(request))
		.await
		.ok()?
		.ok()?;
	Some(KubeletNodeSnapshot::from_summary(&summary))
}

/// Pre-parsed per-namespace egress counters from one Prometheus text
/// exposition scrape, preserving metric-family priority
/// (`leptoskit_egress_bytes_total`, then `container_network_transmit_bytes_total`,
/// then `traefik_service_*_bytes_total`) without re-scanning the exposition body
/// per environment.
#[derive(Default)]
struct PrometheusEgressSnapshot {
	leptoskit_by_namespace: HashMap<String, u64>,
	container_by_namespace: HashMap<String, u64>,
	traefik_by_namespace: HashMap<String, u64>,
	traefik_by_service: BTreeMap<String, u64>,
}

impl PrometheusEgressSnapshot {
	fn parse(text: &str) -> Self {
		let mut snapshot = Self::default();

		for raw_line in text.lines() {
			let line = raw_line.trim();

			if line.is_empty() || line.starts_with('#') || !is_egress_metric_line(line) {
				continue;
			}

			let Some(sample) = parse_prometheus_sample(line) else {
				continue;
			};

			snapshot.record_sample(&sample);
		}

		snapshot
	}

	fn record_sample(&mut self, sample: &PrometheusSample<'_>) {
		match sample.metric {
			"leptoskit_egress_bytes_total" => {
				if let Some(namespace) = label_value(&sample.labels, "namespace") {
					add_saturating_hash(&mut self.leptoskit_by_namespace, namespace, sample.value);
				}
			}
			"container_network_transmit_bytes_total" => {
				if label_value(&sample.labels, "interface") != Some("lo")
					&& let Some(namespace) = label_value(&sample.labels, "namespace")
				{
					add_saturating_hash(&mut self.container_by_namespace, namespace, sample.value);
				}
			}
			"traefik_service_responses_bytes_total" | "traefik_service_bytes_total" => {
				let direction_ok = label_value(&sample.labels, "direction")
					.is_none_or(|dir| matches!(dir, "out" | "response" | "tx"));
				if !direction_ok {
					return;
				}
				if let Some(namespace) = label_value(&sample.labels, "namespace") {
					add_saturating_hash(&mut self.traefik_by_namespace, namespace, sample.value);
				} else if let Some(service) = label_value(&sample.labels, "service") {
					add_saturating_btree(&mut self.traefik_by_service, service, sample.value);
				}
			}
			_ => {}
		}
	}

	fn egress_for_namespace(&self, namespace: &str) -> Option<u64> {
		if let Some(&total) = self.leptoskit_by_namespace.get(namespace) {
			return Some(total);
		}

		if let Some(&total) = self.container_by_namespace.get(namespace) {
			return Some(total);
		}

		let mut traefik_total = 0_u64;
		let mut saw_traefik = false;

		if let Some(&total) = self.traefik_by_namespace.get(namespace) {
			traefik_total = traefik_total.saturating_add(total);
			saw_traefik = true;
		}

		if !self.traefik_by_service.is_empty() {
			let prefix = format!("{namespace}-");

			for (service, &value) in self
				.traefik_by_service
				.range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded))
			{
				if !service.starts_with(&prefix) {
					break;
				}

				traefik_total = traefik_total.saturating_add(value);
				saw_traefik = true;
			}
		}

		saw_traefik.then_some(traefik_total)
	}
}

fn add_saturating_hash(map: &mut HashMap<String, u64>, key: &str, value: u64) {
	if let Some(total) = map.get_mut(key) {
		*total = total.saturating_add(value);
	} else {
		map.insert(key.to_owned(), value);
	}
}

fn add_saturating_btree(map: &mut BTreeMap<String, u64>, key: &str, value: u64) {
	if let Some(total) = map.get_mut(key) {
		*total = total.saturating_add(value);
	} else {
		map.insert(key.to_owned(), value);
	}
}

fn is_egress_metric_line(line: &str) -> bool {
	let metric_end = line
		.find(|ch: char| ch == '{' || ch.is_ascii_whitespace())
		.unwrap_or(line.len());
	matches!(
		line[..metric_end].trim(),
		"leptoskit_egress_bytes_total"
			| "container_network_transmit_bytes_total"
			| "traefik_service_responses_bytes_total"
			| "traefik_service_bytes_total"
	)
}

async fn fetch_prometheus_snapshot(
	http: &reqwest::Client,
	url: &str,
	timeout: Duration,
) -> Option<PrometheusEgressSnapshot> {
	tokio::time::timeout(timeout, async {
		let mut response = http.get(url).send().await.ok()?;

		if !response.status().is_success() {
			return None;
		}

		if response
			.content_length()
			.is_some_and(|len| len > MAX_PROMETHEUS_BYTES as u64)
		{
			return None;
		}

		let mut bytes = Vec::new();

		while let Some(chunk) = response.chunk().await.ok()? {
			if bytes.len().saturating_add(chunk.len()) > MAX_PROMETHEUS_BYTES {
				return None;
			}

			bytes.extend_from_slice(&chunk);
		}

		let text = std::str::from_utf8(&bytes).ok()?;
		Some(PrometheusEgressSnapshot::parse(text))
	})
	.await
	.ok()
	.flatten()
}

struct PrometheusSample<'a> {
	metric: &'a str,
	labels: Vec<(String, String)>,
	value: u64,
}

fn label_value<'a>(labels: &'a [(String, String)], key: &str) -> Option<&'a str> {
	labels
		.iter()
		.find(|(name, _)| name == key)
		.map(|(_, value)| value.as_str())
}

fn parse_prometheus_sample(line: &str) -> Option<PrometheusSample<'_>> {
	let (metric, rest) = if let Some(brace) = line.find('{') {
		let metric = line[..brace].trim();
		let after_open = &line[brace + 1..];
		let (labels, after_close) = parse_prometheus_labels(after_open)?;
		let value_token = after_close.split_whitespace().next()?;
		let value = parse_prometheus_u64(value_token)?;
		return Some(PrometheusSample {
			metric,
			labels,
			value,
		});
	} else {
		let mut parts = line.split_whitespace();
		let metric = parts.next()?;
		let value_token = parts.next()?;
		(metric, value_token)
	};

	let value = parse_prometheus_u64(rest)?;
	Some(PrometheusSample {
		metric,
		labels: Vec::new(),
		value,
	})
}

fn parse_prometheus_labels(input: &str) -> Option<(Vec<(String, String)>, &str)> {
	let mut labels = Vec::new();
	let bytes = input.as_bytes();
	let mut i = 0;

	loop {
		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}

		if i >= bytes.len() {
			return None;
		}

		if bytes[i] == b'}' {
			return Some((labels, &input[i + 1..]));
		}

		let key_start = i;

		while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b'}' {
			i += 1;
		}

		if i >= bytes.len() || bytes[i] != b'=' {
			return None;
		}

		let key = input[key_start..i].trim().to_owned();
		i += 1; // skip '='

		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}

		if i >= bytes.len() || bytes[i] != b'"' {
			return None;
		}

		i += 1; // skip opening '"'
		let mut value = String::new();

		while i < bytes.len() && bytes[i] != b'"' {
			if bytes[i] == b'\\' {
				i += 1;

				if i >= bytes.len() {
					return None;
				}

				match bytes[i] {
					b'n' => value.push('\n'),
					b'\\' => value.push('\\'),
					b'"' => value.push('"'),
					other => value.push(char::from(other)),
				}
			} else {
				let ch = input[i..].chars().next()?;
				value.push(ch);
				i += ch.len_utf8();
				continue;
			}

			i += 1;
		}

		if i >= bytes.len() || bytes[i] != b'"' {
			return None;
		}

		i += 1; // skip closing '"'
		labels.push((key, value));

		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}

		if i < bytes.len() && bytes[i] == b',' {
			i += 1;
		}
	}
}

fn parse_prometheus_u64(token: &str) -> Option<u64> {
	if let Ok(int) = token.parse::<u64>() {
		return Some(int);
	}

	let float = token.parse::<f64>().ok()?;

	if !float.is_finite() || float < 0.0 {
		return None;
	}

	if float >= u64::MAX as f64 {
		return Some(u64::MAX);
	}

	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "guarded above by finite, non-negative, and < u64::MAX checks"
	)]
	Some(float.round() as u64)
}
