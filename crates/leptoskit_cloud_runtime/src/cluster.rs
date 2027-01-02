//! Server-side application of tenant releases. Credentials belong to the
//! worker, never to a release. API error bodies are deliberately never
//! displayed.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::TryStreamExt as _;
use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::api::apps::v1::ReplicaSet;
use k8s_openapi::api::core::v1::Namespace;
use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::api::core::v1::Secret;
use kube::Client;
use kube::Config;
use kube::ResourceExt;
use kube::api::Api;
use kube::api::DeleteParams;
use kube::api::ListParams;
use kube::api::LogParams;
use kube::api::Patch;
use kube::api::PatchParams;
use kube::core::ApiResource;
use kube::core::DynamicObject;
use kube::core::GroupVersionKind;
use tokio::time::Instant;

use self::conflicts::write_error;
use self::refusals::refusal;
use self::scrape::DEFAULT_SCRAPE_CACHE_TTL;
use self::scrape::ScrapeCache;
use crate::Applied;
use crate::ClusterProfile;
use crate::EnvironmentRef;
use crate::LogLine;
use crate::LogQuery;
use crate::Observed;
use crate::ObservedProcess;
use crate::ProcessState;
use crate::ReleaseSpec;
use crate::Runtime;
use crate::RuntimeError;
use crate::RuntimeFuture;
use crate::SecretValues;
use crate::kubernetes::DB_CREDENTIALS_SECRET;
use crate::kubernetes::IMAGE_PULL_SECRET;
use crate::kubernetes::POSTGRES_CA_KEY;
use crate::kubernetes::POSTGRES_CA_SECRET;
use crate::kubernetes::process_secret_name;
use crate::kubernetes::trusts_postgres_ca;
use crate::manifests;

const MANAGED: &str = "app.kubernetes.io/managed-by";
const OWNER: &str = "leptoskit-cloud";
const SELECTOR: &str = "app.kubernetes.io/managed-by=leptoskit-cloud";
/// Field ownership is stable across worker restarts and releases.
pub const FIELD_MANAGER: &str = "leptoskit-cloud-runtime";
/// Dedicated manager for the replica-only sleep patch, kept apart from
/// [`FIELD_MANAGER`] so resuming sees only a guarded replica conflict.
const SLEEP_FIELD_MANAGER: &str = "leptoskit-cloud-runtime-sleep";
/// Hard cap on the sum of returned log message and pod-name bytes.
pub const LOG_BYTES: usize = 256 * 1024;
/// Maximum concurrent per-pod log requests during one environment log read.
const POD_LOG_CONCURRENCY: usize = 8;
/// How often a release looks at its rollout until it is ready.
const ROLLOUT_POLL: Duration = Duration::from_millis(250);
/// How long a release that ran out of time may still take to let its
/// sleeping processes sleep again.
const SETTLE: Duration = Duration::from_secs(10);
/// Per-request timeout for best-effort egress telemetry scrapes so telemetry
/// never stalls `observe`.
const EGRESS_SCRAPE_TIMEOUT: Duration = Duration::from_secs(3);

/// One authenticated cluster connection and its operator-owned profile.
/// Secret leases are supplied separately from the immutable release spec.
#[derive(Clone)]
pub struct Cluster {
	client: Client,
	profile: ClusterProfile,
	secrets: SecretValues,
	deadline: Duration,
	egress_metrics_url: Option<String>,
	egress_http: Option<reqwest::Client>,
	scrape_cache: Arc<ScrapeCache>,
}

impl Cluster {
	/// Use an already constructed client, also useful for a loopback fake API.
	/// # Errors
	/// Refuses an invalid profile or a zero operation deadline.
	pub fn new(
		client: Client,
		profile: ClusterProfile,
		secrets: SecretValues,
		deadline: Duration,
	) -> Result<Self, RuntimeError> {
		profile
			.validate()
			.map_err(|error| RuntimeError::Other(error.to_string()))?;

		if deadline.is_zero() {
			return Err(RuntimeError::Other(
				"operation deadline must be positive".to_owned(),
			));
		}

		Ok(Self {
			client,
			profile,
			secrets,
			deadline,
			egress_metrics_url: None,
			egress_http: None,
			scrape_cache: Arc::new(ScrapeCache::new(DEFAULT_SCRAPE_CACHE_TTL)),
		})
	}

	/// Configures an optional Prometheus or Traefik text-exposition metrics
	/// endpoint scraped first for per-namespace network egress bytes, falling
	/// back to kubelet `/proxy/stats/summary` when unavailable or unmatched.
	#[must_use]
	pub fn with_egress_metrics_url(mut self, url: impl Into<String>) -> Self {
		let url = url.into();
		let trimmed = url.trim();

		if trimmed.is_empty() {
			self.egress_metrics_url = None;
			self.egress_http = None;
		} else {
			let timeout = EGRESS_SCRAPE_TIMEOUT.min(self.deadline);
			self.egress_metrics_url = Some(trimmed.to_owned());
			self.egress_http = reqwest::Client::builder()
				.timeout(timeout)
				.redirect(reqwest::redirect::Policy::none())
				.build()
				.ok();
		}

		self.scrape_cache = Arc::new(ScrapeCache::new(self.scrape_cache.ttl()));
		self
	}

	/// Configures the TTL for the shared Prometheus/kubelet egress and
	/// observed pod-list scrape cache. Passing [`Duration::ZERO`] disables
	/// scrape caching.
	#[must_use]
	pub fn with_egress_scrape_cache_ttl(mut self, ttl: Duration) -> Self {
		self.scrape_cache = Arc::new(ScrapeCache::new(ttl));
		self
	}

	/// Begins a new scrape tick, invalidating cached cluster-wide Prometheus
	/// metrics, per-node kubelet summaries, and observed pod lists so the next
	/// observation fetches fresh snapshots.
	pub fn begin_scrape_tick(&self) {
		self.scrape_cache.begin_tick();
	}

	/// Use the worker's mounted `ServiceAccount`; never falls back to a
	/// developer config. # Errors
	/// Returns a redacted configuration or connection error.
	pub fn in_cluster(
		profile: ClusterProfile,
		secrets: SecretValues,
		deadline: Duration,
	) -> Result<Self, RuntimeError> {
		let mut config = Config::incluster()
			.map_err(|_| RuntimeError::Other("in-cluster configuration unavailable".to_owned()))?;
		configure_deadline(&mut config, deadline);
		Self::new(
			Client::try_from(config).map_err(api_error)?,
			profile,
			secrets,
			deadline,
		)
	}

	/// Read only the explicitly named kubeconfig for development.
	/// # Errors
	/// Returns a redacted configuration error; credentials and paths are not
	/// displayed.
	pub async fn from_kubeconfig(
		path: &Path,
		profile: ClusterProfile,
		secrets: SecretValues,
		deadline: Duration,
	) -> Result<Self, RuntimeError> {
		let kubeconfig = kube::config::Kubeconfig::read_from(path)
			.map_err(|_| RuntimeError::Other("cannot read kubeconfig".to_owned()))?;
		let mut config =
			Config::from_custom_kubeconfig(kubeconfig, &kube::config::KubeConfigOptions::default())
				.await
				.map_err(|_| RuntimeError::Other("invalid kubeconfig".to_owned()))?;
		configure_deadline(&mut config, deadline);
		Self::new(
			Client::try_from(config).map_err(api_error)?,
			profile,
			secrets,
			deadline,
		)
	}

	fn api(&self, resource: Resource, namespace: &str) -> Api<DynamicObject> {
		Api::namespaced_with(self.client.clone(), namespace, &resource.api_resource())
	}

	fn redact(&self, text: &str) -> String {
		self.secrets.redact(text)
	}

	async fn apply_release(&self, spec: &ReleaseSpec) -> Result<Applied, RuntimeError> {
		spec.validate()?;
		let objects = manifests(spec, &self.profile, &self.secrets)
			.map_err(|error| RuntimeError::Other(error.to_string()))?;
		let namespace = spec.environment.namespace();
		let autoscaled_floors = replicas::autoscaled_floors(spec);
		let mut desired = BTreeSet::new();
		let mut sleepers = Vec::new();
		let mut kept = Vec::new();

		for object in &objects {
			let value = serde_json::to_value(object)
				.map_err(|_| RuntimeError::Other("cannot serialize manifest".to_owned()))?;
			let name = object
				.name()
				.ok_or_else(|| RuntimeError::Other("manifest has no name".to_owned()))?;

			if object.kind() == "Namespace" {
				Api::<Namespace>::all(self.client.clone())
					.patch(
						name,
						&PatchParams::apply(FIELD_MANAGER),
						&Patch::Apply(&value),
					)
					.await
					.map_err(|error| write_error(object.kind(), name, error))?;
			} else {
				let resource = RESOURCES
					.iter()
					.copied()
					.find(|resource| resource.kind == object.kind())
					.ok_or_else(|| RuntimeError::Other("unsupported manifest kind".to_owned()))?;

				if resource.kind == "Deployment" {
					// An authority of the app's own is the release's to set.
					let gives_authority = spec
						.processes
						.iter()
						.any(|process| process.name == name && trusts_postgres_ca(process));
					let note = self
						.apply_deployment(
							&namespace,
							name,
							&value,
							gives_authority,
							autoscaled_floors.get(name).copied(),
						)
						.await?;
					kept.extend(note);
				} else if resource.kind != SCALED_OBJECT.kind {
					let mut params = PatchParams::apply(FIELD_MANAGER);

					// A renewal since the last release owns the certificates it
					// wrote, and other ones would conflict with those.
					if resource.kind == "Secret" && name == POSTGRES_CA_SECRET {
						params = params.force();
					}

					self.api(resource, &namespace)
						.patch(name, &params, &Patch::Apply(&value))
						.await
						.map_err(|error| write_error(resource.kind, name, error))?;
				}

				desired.insert((resource.kind.to_owned(), name.to_owned()));

				if resource.kind == SCALED_OBJECT.kind {
					sleepers.push((name.to_owned(), value));
				}
			}
		}

		self.scrape_cache.invalidate_namespace(&namespace);

		// An autoscaler the release dropped from a process it keeps would
		// fight it over the replica count, so those go first. Everything else
		// waits until the release is ready: if it never is, the version
		// before it is still serving, and still needs its processes, routes,
		// and secrets.
		self.prune(spec, &namespace, &desired, Prune::Autoscalers)
			.await?;

		let until = Instant::now() + self.deadline;
		let started = self.start(spec, &namespace, &sleepers, until).await;
		// Whatever became of the release, nothing it started is kept awake.
		let slept = self.let_sleep(&namespace, &sleepers, until).await;
		started?;
		slept?;

		// The release serves by now, so a dropped request here doesn't fail it
		// either.
		while let Err(error) = self
			.prune(spec, &namespace, &desired, Prune::Everything)
			.await
		{
			if !matches!(error, RuntimeError::Unavailable) || Instant::now() >= until {
				return Err(error);
			}

			tokio::time::sleep(ROLLOUT_POLL).await;
		}

		Ok(Applied {
			environment: spec.environment.clone(),
			deployment: spec.deployment,
			processes: spec
				.processes
				.iter()
				.map(|process| process.name.clone())
				.collect(),
			kept,
		})
	}

	/// Waits until every process of the release has run and answered. One
	/// that sleeps when idle is started for it: it would otherwise be asleep
	/// through its own release, and a version that can't start would go live
	/// and fail its first visitor.
	async fn start(
		&self,
		spec: &ReleaseSpec,
		namespace: &str,
		sleepers: &[(String, serde_json::Value)],
		until: Instant,
	) -> Result<(), RuntimeError> {
		self.apply_sleepers(namespace, sleepers, true).await?;

		let mut last_pending = (
			spec.processes
				.first()
				.map_or_else(String::new, |process| process.name.clone()),
			NOT_AVAILABLE.to_owned(),
		);

		loop {
			let observed =
				match tokio::time::timeout_at(until, self.observe_inner(&spec.environment, false))
					.await
				{
					Ok(Ok(observed)) => observed,
					// The rollout goes on while the API server restarts or drops a
					// request, so one failed look doesn't end the release.
					Ok(Err(RuntimeError::Unavailable)) if Instant::now() < until => {
						tokio::time::sleep(
							ROLLOUT_POLL.min(until.saturating_duration_since(Instant::now())),
						)
						.await;

						continue;
					}

					Ok(Err(error)) => return Err(error),
					Err(_) => {
						return Err(RuntimeError::NotReady {
							process: last_pending.0,
							reason: last_pending.1,
						});
					}
				};
			let Some(pending) = first_pending(spec, &observed) else {
				return Ok(());
			};

			// No wait changes the user an image has.
			if pending.1.contains("runAsNonRoot") {
				return Err(RuntimeError::NotReady {
					process: pending.0,
					reason: format!("{IMAGE_USER_HINT} ({})", pending.1),
				});
			}

			if Instant::now() >= until {
				return Err(RuntimeError::NotReady {
					process: pending.0,
					reason: pending.1,
				});
			}

			last_pending = pending;
			tokio::time::sleep(ROLLOUT_POLL.min(until.saturating_duration_since(Instant::now())))
				.await;
		}
	}

	/// Applies the scaled objects of the processes that sleep when idle: as
	/// the release has them, or, to keep each `awake`, with at least one
	/// replica. KEDA owns the count either way, so one that is serving keeps
	/// the replicas its visitors need.
	async fn apply_sleepers(
		&self,
		namespace: &str,
		sleepers: &[(String, serde_json::Value)],
		awake: bool,
	) -> Result<(), RuntimeError> {
		let scaled_objects = self.api(SCALED_OBJECT, namespace);

		for (name, released) in sleepers {
			let mut value = released.clone();

			if awake {
				value["spec"]["minReplicaCount"] = 1.into();
			}

			scaled_objects
				.patch(
					name,
					&PatchParams::apply(FIELD_MANAGER),
					&Patch::Apply(&value),
				)
				.await
				.map_err(|error| write_error(SCALED_OBJECT.kind, name, error))?;
		}

		Ok(())
	}

	/// Lets the processes that sleep when idle do so again. A dropped request
	/// is made again: one that stayed awake would cost its owner money.
	async fn let_sleep(
		&self,
		namespace: &str,
		sleepers: &[(String, serde_json::Value)],
		until: Instant,
	) -> Result<(), RuntimeError> {
		let until = until.max(Instant::now() + SETTLE);

		while let Err(error) = self.apply_sleepers(namespace, sleepers, false).await {
			if !matches!(error, RuntimeError::Unavailable) || Instant::now() >= until {
				return Err(error);
			}

			tokio::time::sleep(ROLLOUT_POLL).await;
		}

		Ok(())
	}

	/// Deletes the environment's objects that the release no longer names,
	/// of those `which` covers. Volumes and databases always stay.
	///
	/// Secrets are never listed (`worker_rbac` intentionally grants write-only
	/// `create`/`patch`/`delete` on `secrets` so the worker cannot read Secret
	/// payloads across the cluster). Instead, stale `<process>-secrets` are
	/// derived from the namespace's managed `Deployment`s and deleted before
	/// removing stale `Deployment`s (so retries after transient errors cannot
	/// orphan secrets), and unused fixed secret names (`db-credentials`,
	/// `postgres-ca`, `image-pull`) are deleted deterministically while
	/// ignoring `404 NotFound`.
	async fn prune(
		&self,
		spec: &ReleaseSpec,
		namespace: &str,
		desired: &BTreeSet<(String, String)>,
		which: Prune,
	) -> Result<(), RuntimeError> {
		let mut candidate_secrets = BTreeSet::new();

		if which == Prune::Everything {
			for name in [DB_CREDENTIALS_SECRET, POSTGRES_CA_SECRET, IMAGE_PULL_SECRET] {
				candidate_secrets.insert(name.to_owned());
			}

			for process in &spec.processes {
				candidate_secrets.insert(process_secret_name(&process.name));
			}
		}

		for resource in RESOURCES {
			if which == Prune::Autoscalers && !is_autoscaler(resource.kind) {
				continue;
			}

			if resource.group == "traefik.io" && self.profile.web_assets_public_url.is_none() {
				continue;
			}

			if matches!(
				resource.kind,
				"PersistentVolumeClaim" | "Cluster" | "Secret"
			) {
				continue;
			}

			if self.profile.keda_http.is_none()
				&& matches!(resource.group, "http.keda.sh" | "keda.sh")
			{
				continue;
			}

			if spec.database.is_none() && resource.group == "postgresql.cnpg.io" {
				continue;
			}

			let existing = self
				.api(*resource, namespace)
				.list(&ListParams::default().labels(SELECTOR))
				.await
				.map_err(api_error)?;

			if which == Prune::Everything && resource.kind == "Deployment" {
				collect_managed_deployment_secrets(&existing.items, &mut candidate_secrets);
				self.prune_secrets(namespace, &candidate_secrets, desired)
					.await?;
				candidate_secrets.clear();
			}

			for object in prune_set(resource.kind, &existing.items, desired)
				.into_iter()
				.filter(|name| {
					which == Prune::Everything
						|| desired.contains(&("Deployment".to_owned(), name.clone()))
				}) {
				deleted(
					self.api(*resource, namespace)
						.delete(&object, &DeleteParams::default())
						.await,
				)?;
			}
		}

		if which == Prune::Everything && !candidate_secrets.is_empty() {
			self.prune_secrets(namespace, &candidate_secrets, desired)
				.await?;
		}

		Ok(())
	}

	async fn prune_secrets(
		&self,
		namespace: &str,
		candidates: &BTreeSet<String>,
		desired: &BTreeSet<(String, String)>,
	) -> Result<(), RuntimeError> {
		let secrets = Api::<Secret>::namespaced(self.client.clone(), namespace);

		for name in candidates {
			if desired.contains(&("Secret".to_owned(), name.clone())) {
				continue;
			}

			deleted(secrets.delete(name, &DeleteParams::default()).await)?;
		}

		Ok(())
	}

	async fn observe(&self, environment: &EnvironmentRef) -> Result<Observed, RuntimeError> {
		self.observe_inner(environment, true).await
	}

	async fn observe_inner(
		&self,
		environment: &EnvironmentRef,
		collect_egress: bool,
	) -> Result<Observed, RuntimeError> {
		let namespace = environment.namespace();
		let tick_generation = self.scrape_cache.generation();
		let params = ListParams::default().labels(SELECTOR);
		let deployments_api = Api::<Deployment>::namespaced(self.client.clone(), &namespace);
		let sets_api = Api::<ReplicaSet>::namespaced(self.client.clone(), &namespace);
		let pods_api = Api::<Pod>::namespaced(self.client.clone(), &namespace);
		let (deployments, sets, pods) = tokio::try_join!(
			async { deployments_api.list(&params).await.map_err(api_error) },
			async { sets_api.list(&params).await.map_err(api_error) },
			async { pods_api.list(&params).await.map_err(api_error) },
		)?;
		let processes = deployments
			.items
			.iter()
			.map(|deployment| {
				let mut observed = observe_process(deployment, &sets.items, &pods.items);
				if let ProcessState::Failed { reason } = &mut observed.state {
					*reason = self.redact(reason);
				}

				observed
			})
			.collect();
		let egress_bytes = if collect_egress {
			self.collect_egress_bytes(&namespace, &pods.items).await
		} else {
			None
		};

		if collect_egress {
			self.scrape_cache
				.store_observed_pods(&namespace, tick_generation, pods.items);
		}

		Ok(Observed {
			environment: environment.clone(),
			processes,
			database_bytes: None,
			egress_bytes,
		})
	}

	/// Collects cumulative network egress bytes for `namespace` from an
	/// optional Prometheus/Traefik metrics endpoint first, falling back to
	/// kubelet `/api/v1/nodes/{node}/proxy/stats/summary` across the distinct
	/// nodes hosting `pods`. Always degrades gracefully to `None`.
	async fn collect_egress_bytes(&self, namespace: &str, pods: &[Pod]) -> Option<u64> {
		let timeout = EGRESS_SCRAPE_TIMEOUT.min(self.deadline);

		if let (Some(url), Some(http)) = (&self.egress_metrics_url, &self.egress_http)
			&& let Some(bytes) = self
				.scrape_cache
				.prometheus_egress(http, url, namespace, timeout)
				.await
		{
			return Some(bytes);
		}
		tokio::time::timeout(
			timeout,
			self.scrape_cache
				.kubelet_egress(&self.client, namespace, pods, timeout),
		)
		.await
		.ok()
		.flatten()
	}

	async fn read_logs(
		&self,
		environment: &EnvironmentRef,
		query: &LogQuery,
	) -> Result<Vec<LogLine>, RuntimeError> {
		let limit = query.limit.unwrap_or(100).min(10_000);

		if limit == 0 {
			return Ok(Vec::new());
		}

		let namespace = environment.namespace();
		let pods_api = Api::<Pod>::namespaced(self.client.clone(), &namespace);
		let pod_items = if let Some(cached) = self.scrape_cache.take_observed_pods(&namespace) {
			cached
		} else {
			pods_api
				.list(&ListParams::default().labels(SELECTOR))
				.await
				.map_err(api_error)?
				.items
		};

		self.read_logs_for_pods(&pods_api, &pod_items, query, limit)
			.await
	}

	async fn read_logs_for_pods(
		&self,
		pods_api: &Api<Pod>,
		pod_items: &[Pod],
		query: &LogQuery,
		limit: u32,
	) -> Result<Vec<LogLine>, RuntimeError> {
		let targets: Vec<(String, String)> = pod_items
			.iter()
			.filter_map(|pod| {
				let process = pod
					.labels()
					.get("app.kubernetes.io/name")
					.cloned()
					.unwrap_or_default();

				if query.process.as_ref().is_some_and(|name| name != &process) {
					return None;
				}

				Some((pod.name_any(), process))
			})
			.collect();

		if targets.is_empty() {
			return Ok(Vec::new());
		}

		let log_params = LogParams {
			timestamps: true,
			tail_lines: Some(i64::from(limit)),
			limit_bytes: Some(LOG_BYTES as i64),
			since_seconds: query
				.since_seconds
				.map(|seconds| i64::try_from(seconds).unwrap_or(i64::MAX)),
			..Default::default()
		};
		let params_ref = &log_params;

		let mut per_pod: Vec<(usize, Vec<LogLine>)> =
			futures::stream::iter(targets.into_iter().enumerate())
				.map(|(index, (name, process))| async move {
					let text = pods_api.logs(&name, params_ref).await.map_err(api_error)?;
					let parsed = self.parse_pod_logs(&name, &process, &text)?;
					Ok::<_, RuntimeError>((index, parsed))
				})
				.buffer_unordered(POD_LOG_CONCURRENCY)
				.try_collect()
				.await?;
		per_pod.sort_by_key(|(index, _)| *index);

		let lines: Vec<LogLine> = per_pod
			.into_iter()
			.flat_map(|(_, pod_lines)| pod_lines)
			.collect();
		Ok(bound_logs(lines, limit as usize, LOG_BYTES))
	}

	fn parse_pod_logs(
		&self,
		pod_name: &str,
		process: &str,
		text: &str,
	) -> Result<Vec<LogLine>, RuntimeError> {
		let mut lines = Vec::new();

		for line in text.lines() {
			let Some((time, message)) = line.split_once(' ') else {
				continue;
			};
			let time = chrono::DateTime::parse_from_rfc3339(time)
				.map_err(|_| RuntimeError::Other("pod log has invalid timestamp".to_owned()))?;
			lines.push(LogLine {
				pod: Some(pod_name.to_owned()),
				process: process.to_owned(),
				at_millis: time.timestamp_millis(),
				message: self.redact(message),
			});
		}

		Ok(lines)
	}

	async fn destroy_environment(&self, environment: &EnvironmentRef) -> Result<(), RuntimeError> {
		let namespaces = Api::<Namespace>::all(self.client.clone());
		let name = environment.namespace();

		if namespaces
			.get_opt(&name)
			.await
			.map_err(api_error)?
			.is_none()
		{
			return Ok(());
		}
		deleted(namespaces.delete(&name, &DeleteParams::default()).await)?;
		self.scrape_cache.invalidate_namespace(&name);
		let until = Instant::now() + self.deadline;

		loop {
			if namespaces
				.get_opt(&name)
				.await
				.map_err(api_error)?
				.is_none()
			{
				return Ok(());
			}

			if Instant::now() >= until {
				return Err(RuntimeError::Other(
					"namespace deletion deadline exceeded".to_owned(),
				));
			}

			tokio::time::sleep(
				Duration::from_millis(250).min(until.saturating_duration_since(Instant::now())),
			)
			.await;
		}
	}

	async fn suspend_environment(
		&self,
		environment: &EnvironmentRef,
		hibernate: bool,
	) -> Result<(), RuntimeError> {
		if hibernate {
			return self.destroy_environment(environment).await;
		}

		let namespace = environment.namespace();
		let namespaces = Api::<Namespace>::all(self.client.clone());

		if namespaces
			.get_opt(&namespace)
			.await
			.map_err(api_error)?
			.is_none()
		{
			return Ok(());
		}

		// Remove managed autoscalers first so HPA and KEDA HTTP add-on cannot
		// scale workloads back up while suspended. PVCs, Secrets, Services,
		// Ingresses, and CloudNativePG Clusters are preserved.
		let autoscaler_kinds: &[&str] = if self.profile.keda_http.is_some() {
			&[
				"ScaledObject",
				"InterceptorRoute",
				"HorizontalPodAutoscaler",
			]
		} else {
			&["HorizontalPodAutoscaler"]
		};

		for resource in RESOURCES
			.iter()
			.copied()
			.filter(|resource| autoscaler_kinds.contains(&resource.kind))
		{
			let existing = match self
				.api(resource, &namespace)
				.list(&ListParams::default().labels(SELECTOR))
				.await
			{
				Ok(list) => list,

				Err(kube::Error::Api(response)) if response.code == 404 => continue,

				Err(error) => return Err(api_error(error)),
			};

			for object in prune_set(resource.kind, &existing.items, &BTreeSet::new()) {
				deleted(
					self.api(resource, &namespace)
						.delete(&object, &DeleteParams::default())
						.await,
				)?;
			}
		}

		self.suspend_deployments(&namespace).await?;
		self.scrape_cache.invalidate_namespace(&namespace);
		Ok(())
	}
}

impl Runtime for Cluster {
	fn apply(&self, spec: &ReleaseSpec) -> RuntimeFuture<'_, Result<Applied, RuntimeError>> {
		let spec = spec.clone();
		Box::pin(async move { self.apply_release(&spec).await })
	}

	fn status(
		&self,
		environment: &EnvironmentRef,
	) -> RuntimeFuture<'_, Result<Observed, RuntimeError>> {
		let environment = environment.clone();
		Box::pin(async move { self.observe(&environment).await })
	}

	fn logs(
		&self,
		environment: &EnvironmentRef,
		query: &LogQuery,
	) -> RuntimeFuture<'_, Result<Vec<LogLine>, RuntimeError>> {
		let environment = environment.clone();
		let query = query.clone();
		Box::pin(async move { self.read_logs(&environment, &query).await })
	}

	fn destroy(&self, environment: &EnvironmentRef) -> RuntimeFuture<'_, Result<(), RuntimeError>> {
		let environment = environment.clone();
		Box::pin(async move {
			tokio::time::timeout(self.deadline, self.destroy_environment(&environment))
				.await
				.map_err(|_| {
					RuntimeError::Other("namespace deletion deadline exceeded".to_owned())
				})?
		})
	}

	fn renew_postgres_ca(
		&self,
		environment: &EnvironmentRef,
		certificates: &str,
	) -> RuntimeFuture<'_, Result<(), RuntimeError>> {
		let namespace = environment.namespace();
		let renewed = serde_json::json!({"stringData": {POSTGRES_CA_KEY: certificates}});
		Box::pin(async move {
			// A merge changes a Secret that is there and never makes one.
			deleted(
				Api::<Secret>::namespaced(self.client.clone(), &namespace)
					.patch(
						POSTGRES_CA_SECRET,
						&PatchParams::default(),
						&Patch::Merge(&renewed),
					)
					.await,
			)
		})
	}

	fn suspend(
		&self,
		environment: &EnvironmentRef,
		hibernate: bool,
	) -> RuntimeFuture<'_, Result<(), RuntimeError>> {
		let environment = environment.clone();
		Box::pin(async move {
			tokio::time::timeout(
				self.deadline,
				self.suspend_environment(&environment, hibernate),
			)
			.await
			.map_err(|_| RuntimeError::Other("environment suspend deadline exceeded".to_owned()))?
		})
	}

	fn begin_scrape_tick(&self) {
		self.scrape_cache.begin_tick();
	}
}

/// What to do about an image that runs as root, or that names its user: only
/// a number shows that it doesn't.
const IMAGE_USER_HINT: &str = "the image has to run as a user other than root, given as a number: \
                               end its Dockerfile with a line such as `USER 10001`";

/// Why a process isn't ready, when nothing in the cluster says.
const NOT_AVAILABLE: &str = "new ReplicaSet has not become available";

/// The first process of the release that hasn't answered yet, and why. One
/// that sleeps when idle has to be seen awake; one the release keeps at no
/// replicas has nothing to answer with.
fn first_pending(spec: &ReleaseSpec, observed: &Observed) -> Option<(String, String)> {
	spec.processes.iter().find_map(|process| {
		let actual = observed
			.processes
			.iter()
			.find(|actual| actual.name == process.name);
		let reason = match actual.map(|actual| &actual.state) {
			Some(ProcessState::Ready) => return None,
			Some(ProcessState::Sleeping) if !process.scale.sleep => return None,
			Some(ProcessState::Sleeping) => "the cluster has not started it",
			Some(ProcessState::Failed { reason }) => reason,
			Some(ProcessState::Pending) | None => NOT_AVAILABLE,
		};

		Some((process.name.clone(), reason.to_owned()))
	})
}

fn configure_deadline(config: &mut Config, deadline: Duration) {
	config.default_retry = false;
	config.connect_timeout = Some(deadline);
	config.read_timeout = Some(deadline);
	config.write_timeout = Some(deadline);
}

fn deleted<T>(result: Result<T, kube::Error>) -> Result<(), RuntimeError> {
	match result {
		Ok(_) => Ok(()),

		Err(kube::Error::Api(response)) if response.code == 404 => Ok(()),
		Err(error) => Err(api_error(error)),
	}
}

fn api_error(error: kube::Error) -> RuntimeError {
	match error {
		kube::Error::Api(response) => match response.code {
			401 | 403 => refusal(&response),
			409 => RuntimeError::Conflict {
				object: "an object of the environment".to_owned(),
				reason: "it was changed at the same moment; try again".to_owned(),
			},
			500..=599 => RuntimeError::Unavailable,
			code => RuntimeError::Other(format!("Kubernetes API returned HTTP {code}")),
		},

		kube::Error::HyperError(_)
		| kube::Error::Service(_)
		| kube::Error::ReadEvents(_)
		| kube::Error::RustlsTls(_) => RuntimeError::Unavailable,
		_ => RuntimeError::Other(
			"Kubernetes client could not process the request or response".to_owned(),
		),
	}
}

#[derive(Clone, Copy)]
struct Resource {
	group: &'static str,
	version: &'static str,
	kind: &'static str,
	plural: &'static str,
}
impl Resource {
	fn api_resource(self) -> ApiResource {
		ApiResource::from_gvk_with_plural(
			&GroupVersionKind::gvk(self.group, self.version, self.kind),
			self.plural,
		)
	}
}

/// What KEDA scales a process that sleeps when idle by.
const SCALED_OBJECT: Resource = Resource {
	group: "keda.sh",
	version: "v1alpha1",
	kind: "ScaledObject",
	plural: "scaledobjects",
};

const RESOURCES: &[Resource] = &[
	Resource {
		group: "traefik.io",
		version: "v1alpha1",
		kind: "Middleware",
		plural: "middlewares",
	},
	Resource {
		group: "traefik.io",
		version: "v1alpha1",
		kind: "IngressRoute",
		plural: "ingressroutes",
	},
	Resource {
		group: "traefik.io",
		version: "v1alpha1",
		kind: "IngressRouteTCP",
		plural: "ingressroutetcps",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "ResourceQuota",
		plural: "resourcequotas",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "LimitRange",
		plural: "limitranges",
	},
	Resource {
		group: "networking.k8s.io",
		version: "v1",
		kind: "NetworkPolicy",
		plural: "networkpolicies",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "ServiceAccount",
		plural: "serviceaccounts",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "Secret",
		plural: "secrets",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "PersistentVolumeClaim",
		plural: "persistentvolumeclaims",
	},
	Resource {
		group: "apps",
		version: "v1",
		kind: "Deployment",
		plural: "deployments",
	},
	Resource {
		group: "",
		version: "v1",
		kind: "Service",
		plural: "services",
	},
	Resource {
		group: "autoscaling",
		version: "v2",
		kind: "HorizontalPodAutoscaler",
		plural: "horizontalpodautoscalers",
	},
	Resource {
		group: "http.keda.sh",
		version: "v1beta1",
		kind: "InterceptorRoute",
		plural: "interceptorroutes",
	},
	SCALED_OBJECT,
	Resource {
		group: "policy",
		version: "v1",
		kind: "PodDisruptionBudget",
		plural: "poddisruptionbudgets",
	},
	Resource {
		group: "networking.k8s.io",
		version: "v1",
		kind: "Ingress",
		plural: "ingresses",
	},
	Resource {
		group: "postgresql.cnpg.io",
		version: "v1",
		kind: "Cluster",
		plural: "clusters",
	},
	Resource {
		group: "postgresql.cnpg.io",
		version: "v1",
		kind: "Pooler",
		plural: "poolers",
	},
];

/// What a release deletes of what it no longer names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prune {
	/// The autoscalers of processes it keeps, before its rollout.
	Autoscalers,
	/// Everything, once it is ready.
	Everything,
}

/// Whether objects of `kind` set a Deployment's replica count.
fn is_autoscaler(kind: &str) -> bool {
	matches!(
		kind,
		"HorizontalPodAutoscaler" | "InterceptorRoute" | "ScaledObject"
	)
}

fn is_managed_unowned(resource_kind: &str, object: &DynamicObject) -> bool {
	object
		.labels()
		.get(MANAGED)
		.is_some_and(|value| value == OWNER)
		&& object.owner_references().is_empty()
		&& object
			.types
			.as_ref()
			.is_none_or(|types| types.kind == resource_kind)
}

fn collect_managed_deployment_secrets(
	existing: &[DynamicObject],
	candidates: &mut BTreeSet<String>,
) {
	candidates.extend(
		existing
			.iter()
			.filter(|object| is_managed_unowned("Deployment", object))
			.map(|deployment| process_secret_name(&deployment.name_any())),
	);
}

fn prune_set(
	resource_kind: &str,
	existing: &[DynamicObject],
	desired: &BTreeSet<(String, String)>,
) -> Vec<String> {
	existing
		.iter()
		.filter(|object| is_managed_unowned(resource_kind, object))
		.filter_map(|object| {
			let name = object.name_any();
			(!matches!(resource_kind, "PersistentVolumeClaim" | "Cluster")
				&& !desired.contains(&(resource_kind.to_owned(), name.clone())))
			.then_some(name)
		})
		.collect()
}

fn observe_process(deployment: &Deployment, sets: &[ReplicaSet], pods: &[Pod]) -> ObservedProcess {
	let desired = deployment
		.spec
		.as_ref()
		.and_then(|spec| spec.replicas)
		.unwrap_or(1)
		.max(0) as u32;
	let revision = deployment
		.annotations()
		.get("deployment.kubernetes.io/revision");
	let set = sets.iter().find(|set| {
		set.owner_references()
			.iter()
			.any(|owner| Some(&owner.uid) == deployment.metadata.uid.as_ref())
			&& set.annotations().get("deployment.kubernetes.io/revision") == revision
			&& set
				.spec
				.as_ref()
				.and_then(|spec| spec.template.as_ref())
				.is_some_and(|template| {
					let mut template = template.clone();
					if let Some(labels) = template
						.metadata
						.as_mut()
						.and_then(|metadata| metadata.labels.as_mut())
					{
						labels.remove("pod-template-hash");
					}
					deployment
						.spec
						.as_ref()
						.is_some_and(|spec| spec.template == template)
				})
	});
	let current: Vec<&Pod> = pods
		.iter()
		.filter(|pod| {
			set.is_some_and(|set| {
				pod.owner_references()
					.iter()
					.any(|owner| Some(&owner.uid) == set.metadata.uid.as_ref())
			})
		})
		.collect();
	let available = set
		.and_then(|set| set.status.as_ref())
		.and_then(|status| status.available_replicas)
		.unwrap_or(0)
		.max(0) as u32;
	let mut observed_restarts = 0;
	let mut last_oom_kill = None;
	let mut image = String::new();

	let mut failure = None;

	for pod in current {
		if let Some(status) = &pod.status {
			for condition in status.conditions.as_deref().unwrap_or_default() {
				if condition.status == "False"
					&& matches!(
						condition.type_.as_str(),
						"PodScheduled" | "Ready" | "ContainersReady"
					) {
					failure = Some(format!(
						"{}: {}",
						condition.reason.as_deref().unwrap_or(&condition.type_),
						condition
							.message
							.as_deref()
							.unwrap_or("readiness probe has not passed")
					));
				}
			}

			for container in status.container_statuses.as_deref().unwrap_or_default() {
				observed_restarts += u64::try_from(container.restart_count).unwrap_or(0);

				if image.is_empty() {
					image.clone_from(&container.image_id);
				}

				for state in [container.last_state.as_ref(), container.state.as_ref()]
					.into_iter()
					.flatten()
				{
					if let Some(terminated) = &state.terminated
						&& terminated.reason.as_deref() == Some("OOMKilled")
						&& let Some(time) = &terminated.finished_at
					{
						last_oom_kill = last_oom_kill.max(Some(time.0.as_millisecond()));
					}
				}

				if let Some(waiting) = container
					.state
					.as_ref()
					.and_then(|state| state.waiting.as_ref())
				{
					let reason = waiting.reason.as_deref().unwrap_or("Waiting");
					let exit = container
						.last_state
						.as_ref()
						.and_then(|state| state.terminated.as_ref())
						.map(|termination| format!("; last exit code {}", termination.exit_code))
						.unwrap_or_default();
					failure = Some(format!(
						"{reason}: {}{exit}",
						waiting
							.message
							.as_deref()
							.unwrap_or("container has not started")
					));
				}
			}
		}
	}

	let observed_generation = deployment
		.status
		.as_ref()
		.and_then(|status| status.observed_generation)
		.unwrap_or(0);
	let current_generation = deployment.metadata.generation.unwrap_or(1);
	let state = if desired == 0 {
		ProcessState::Sleeping
	} else if available >= desired && observed_generation >= current_generation {
		ProcessState::Ready
	} else if let Some(reason) = failure {
		ProcessState::Failed { reason }
	} else {
		ProcessState::Pending
	};

	ObservedProcess {
		name: deployment.name_any(),
		ready_replicas: available,
		desired_replicas: desired,
		image,
		observed_restarts,
		last_oom_kill,
		state,
	}
}

fn bound_logs(mut lines: Vec<LogLine>, limit: usize, bytes: usize) -> Vec<LogLine> {
	lines.sort_by(|left, right| {
		right
			.at_millis
			.cmp(&left.at_millis)
			.then_with(|| left.pod.cmp(&right.pod))
	});
	let mut remaining = bytes.saturating_sub(2);
	lines
		.into_iter()
		.take(limit)
		.take_while(|line| {
			// These concrete strings/integers cannot fail serialization. Count
			// escaped JSON bytes and a comma as well as payload bytes.
			let cost =
				serde_json::to_vec(line).map_or(usize::MAX, |json| json.len().saturating_add(1));
			if cost > remaining {
				false
			} else {
				remaining -= cost;
				true
			}
		})
		.collect()
}

mod conflicts;
mod refusals;
mod replicas;
mod scrape;

#[cfg(test)]
mod conflict_tests;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod mock_api;
#[cfg(test)]
mod replica_tests;
#[cfg(test)]
mod tests;
