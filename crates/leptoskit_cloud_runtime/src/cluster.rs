//! Server-side application of tenant releases. Credentials belong to the
//! worker, never to a release. API error bodies are deliberately never
//! displayed.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::api::apps::v1::ReplicaSet;
use k8s_openapi::api::core::v1::Namespace;
use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ManagedFieldsEntry;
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
use serde_json::Value;
use tokio::time::Instant;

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
/// Per-request timeout for best-effort egress telemetry scrapes so telemetry
/// never stalls `observe`.
const EGRESS_SCRAPE_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum Prometheus exposition response body read for egress scraping.
const MAX_PROMETHEUS_BYTES: usize = 8 * 1024 * 1024;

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

		self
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
		let autoscaled_floors = autoscaled_floors(spec);
		let mut desired = BTreeSet::new();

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
					.map_err(api_error)?;
			} else {
				let resource = RESOURCES
					.iter()
					.copied()
					.find(|resource| resource.kind == object.kind())
					.ok_or_else(|| RuntimeError::Other("unsupported manifest kind".to_owned()))?;
				if resource.kind == "Deployment" {
					self.apply_deployment(
						&namespace,
						name,
						&value,
						autoscaled_floors.get(name).copied(),
					)
					.await?;
				} else {
					self.api(resource, &namespace)
						.patch(
							name,
							&PatchParams::apply(FIELD_MANAGER),
							&Patch::Apply(&value),
						)
						.await
						.map_err(api_error)?;
				}
				desired.insert((resource.kind.to_owned(), name.to_owned()));
			}
		}

		for resource in RESOURCES {
			if resource.group == "traefik.io" && self.profile.web_assets_public_url.is_none() {
				continue;
			}

			if matches!(resource.kind, "PersistentVolumeClaim" | "Cluster") {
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
				.api(*resource, &namespace)
				.list(&ListParams::default().labels(SELECTOR))
				.await
				.map_err(api_error)?;

			for object in prune_set(resource.kind, &existing.items, &desired) {
				deleted(
					self.api(*resource, &namespace)
						.delete(&object, &DeleteParams::default())
						.await,
				)?;
			}
		}

		let until = Instant::now() + self.deadline;
		let mut last_pending = (
			spec.processes
				.first()
				.map_or_else(String::new, |process| process.name.clone()),
			"new ReplicaSet has not become available".to_owned(),
		);

		loop {
			let observed =
				match tokio::time::timeout_at(until, self.observe_inner(&spec.environment, false))
					.await
				{
					Ok(result) => result?,
					Err(_) => {
						return Err(RuntimeError::NotReady {
							process: last_pending.0,
							reason: last_pending.1,
						});
					}
				};
			let pending = spec.processes.iter().find(|process| {
				!observed.processes.iter().any(|actual| {
					actual.name == process.name
						&& matches!(actual.state, ProcessState::Ready | ProcessState::Sleeping)
				})
			});
			let Some(process) = pending else {
				break;
			};
			last_pending = (
				process.name.clone(),
				observed
					.processes
					.iter()
					.find(|actual| actual.name == process.name)
					.and_then(|actual| match &actual.state {
						ProcessState::Failed { reason } => Some(reason.clone()),
						_ => None,
					})
					.unwrap_or_else(|| "new ReplicaSet has not become available".to_owned()),
			);

			if Instant::now() >= until {
				let reason = observed
					.processes
					.iter()
					.find(|actual| actual.name == process.name)
					.and_then(|actual| match &actual.state {
						ProcessState::Failed { reason } => Some(reason.clone()),
						_ => None,
					})
					.unwrap_or_else(|| "new ReplicaSet has not become available".to_owned());
				return Err(RuntimeError::NotReady {
					process: process.name.clone(),
					reason,
				});
			}

			tokio::time::sleep(
				Duration::from_millis(250).min(until.saturating_duration_since(Instant::now())),
			)
			.await;
		}

		Ok(Applied {
			environment: spec.environment.clone(),
			deployment: spec.deployment,
			processes: spec
				.processes
				.iter()
				.map(|process| process.name.clone())
				.collect(),
		})
	}

	async fn apply_deployment(
		&self,
		namespace: &str,
		name: &str,
		value: &Value,
		autoscaled_floor: Option<u32>,
	) -> Result<(), RuntimeError> {
		let deployments = Api::<Deployment>::namespaced(self.client.clone(), namespace);
		let applied = match deployments
			.patch(
				name,
				&PatchParams::apply(FIELD_MANAGER),
				&Patch::Apply(value),
			)
			.await
		{
			Ok(deployment) => deployment,

			Err(kube::Error::Api(status))
				if status.code == 409
					&& is_replica_only_conflict(&status)
					&& value
						.pointer("/spec/replicas")
						.and_then(Value::as_i64)
						.is_some_and(|replicas| replicas > 0) =>
			{
				self.recover_suspended_deployment(&deployments, name, value, &status)
					.await?;
				return Ok(());
			}

			Err(error) => return Err(api_error(error)),
		};

		// HPA disables scaling while its target is at zero, so a suspended
		// autoscaled workload must start again at the release's minimum.
		if let Some(floor) = autoscaled_floor
			&& applied.spec.as_ref().and_then(|spec| spec.replicas) == Some(0)
		{
			self.restore_autoscaled_replicas(&deployments, name, &applied, floor)
				.await?;
		}

		Ok(())
	}

	async fn recover_suspended_deployment(
		&self,
		deployments: &Api<Deployment>,
		name: &str,
		manifest: &Value,
		conflict: &kube::core::Status,
	) -> Result<(), RuntimeError> {
		let live = deployments.get(name).await.map_err(api_error)?;
		if !safe_to_restore_replicas(&live) {
			return Err(conflict_error(conflict));
		}
		let Some(resource_version) = deployment_resource_version(&live) else {
			return Err(conflict_error(conflict));
		};
		let mut guarded = manifest.clone();
		let metadata = guarded
			.get_mut("metadata")
			.and_then(Value::as_object_mut)
			.ok_or_else(|| conflict_error(conflict))?;
		metadata.insert(
			"resourceVersion".to_owned(),
			Value::String(resource_version.to_owned()),
		);

		// Re-check against the locked resourceVersion without forcing: anything
		// that changed since the read, or any conflict beyond replicas, stops
		// here before the guarded force can transfer replica ownership.
		match deployments
			.patch(
				name,
				&PatchParams::apply(FIELD_MANAGER),
				&Patch::Apply(&guarded),
			)
			.await
		{
			Ok(_) => return Ok(()),

			Err(kube::Error::Api(status))
				if status.code == 409 && is_replica_only_conflict(&status) => {}

			Err(error) => return Err(api_error(error)),
		}

		deployments
			.patch(
				name,
				&PatchParams::apply(FIELD_MANAGER).force(),
				&Patch::Apply(&guarded),
			)
			.await
			.map_err(api_error)?;
		Ok(())
	}

	async fn restore_autoscaled_replicas(
		&self,
		deployments: &Api<Deployment>,
		name: &str,
		applied: &Deployment,
		floor: u32,
	) -> Result<(), RuntimeError> {
		if !safe_to_restore_replicas(applied) {
			return Err(RuntimeError::Conflict);
		}
		let Some(resource_version) = deployment_resource_version(applied) else {
			return Err(RuntimeError::Conflict);
		};
		let patch = serde_json::json!({
			"metadata": { "resourceVersion": resource_version },
			"spec": { "replicas": floor },
		});
		deployments
			.patch(name, &update_params(), &Patch::Merge(&patch))
			.await
			.map_err(api_error)?;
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
		let params = ListParams::default().labels(SELECTOR);
		let deployments = Api::<Deployment>::namespaced(self.client.clone(), &namespace)
			.list(&params)
			.await
			.map_err(api_error)?;
		let sets = Api::<ReplicaSet>::namespaced(self.client.clone(), &namespace)
			.list(&params)
			.await
			.map_err(api_error)?;
		let pods = Api::<Pod>::namespaced(self.client.clone(), &namespace)
			.list(&params)
			.await
			.map_err(api_error)?;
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
			&& let Some(bytes) = scrape_prometheus_egress(http, url, namespace, timeout).await
		{
			return Some(bytes);
		}
		tokio::time::timeout(
			timeout,
			scrape_kubelet_egress(&self.client, namespace, pods),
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
		let pods = Api::<Pod>::namespaced(self.client.clone(), &environment.namespace());
		let mut lines = Vec::new();
		let limit = query.limit.unwrap_or(100).min(10_000);

		if limit == 0 {
			return Ok(lines);
		}

		for pod in pods
			.list(&ListParams::default().labels(SELECTOR))
			.await
			.map_err(api_error)?
			.items
		{
			let process = pod
				.labels()
				.get("app.kubernetes.io/name")
				.cloned()
				.unwrap_or_default();

			if query.process.as_ref().is_some_and(|name| name != &process) {
				continue;
			}

			let name = pod.name_any();
			let text = pods
				.logs(
					&name,
					&LogParams {
						timestamps: true,
						tail_lines: Some(i64::from(limit)),
						limit_bytes: Some(LOG_BYTES as i64),
						since_seconds: query
							.since_seconds
							.map(|seconds| i64::try_from(seconds).unwrap_or(i64::MAX)),
						..Default::default()
					},
				)
				.await
				.map_err(api_error)?;

			for line in text.lines() {
				let Some((time, message)) = line.split_once(' ') else {
					continue;
				};
				let time = chrono::DateTime::parse_from_rfc3339(time)
					.map_err(|_| RuntimeError::Other("pod log has invalid timestamp".to_owned()))?;
				lines.push(LogLine {
					pod: Some(name.clone()),
					process: process.clone(),
					at_millis: time.timestamp_millis(),
					message: self.redact(message),
				});
			}
		}
		Ok(bound_logs(lines, limit as usize, LOG_BYTES))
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

		let deployments = Api::<Deployment>::namespaced(self.client.clone(), &namespace);
		let list = deployments
			.list(&ListParams::default().labels(SELECTOR))
			.await
			.map_err(api_error)?;
		let params = PatchParams {
			field_manager: Some(SLEEP_FIELD_MANAGER.to_owned()),
			..Default::default()
		};

		for deployment in list.items {
			let name = deployment.name_any();
			let Some(resource_version) = deployment_resource_version(&deployment) else {
				return Err(RuntimeError::Conflict);
			};
			// A minimal replicas-only merge patch under its own manager keeps
			// other managers' fields and annotations intact; replaying the live
			// Deployment through apply would take ownership of them.
			let patch = serde_json::json!({
				"metadata": { "resourceVersion": resource_version },
				"spec": { "replicas": 0 },
			});
			deployments
				.patch(&name, &params, &Patch::Merge(&patch))
				.await
				.map_err(api_error)?;
		}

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
}

fn autoscaled_floors(spec: &ReleaseSpec) -> std::collections::BTreeMap<&str, u32> {
	spec.processes
		.iter()
		.filter(|process| {
			!process.scale.sleep && process.scale.max > process.scale.min && process.scale.min > 0
		})
		.map(|process| (process.name.as_str(), process.scale.min))
		.collect()
}

fn deployment_resource_version(deployment: &Deployment) -> Option<&str> {
	deployment
		.metadata
		.resource_version
		.as_deref()
		.filter(|version| !version.is_empty())
}

fn owned_by_runtime(deployment: &Deployment) -> bool {
	let owned = deployment
		.metadata
		.labels
		.as_ref()
		.and_then(|labels| labels.get(MANAGED))
		.is_some_and(|owner| owner == OWNER);
	let has_controller = deployment
		.metadata
		.owner_references
		.as_ref()
		.is_some_and(|references| !references.is_empty());

	owned && !has_controller
}

/// A Deployment suspended at zero may only have its replicas restored when the
/// runtime owns its template, nothing else controls or autoscales it, and its
/// replicas belong only to our sleep update or a known legacy client update.
fn safe_to_restore_replicas(deployment: &Deployment) -> bool {
	owned_by_runtime(deployment)
		&& deployment.spec.as_ref().and_then(|spec| spec.replicas) == Some(0)
		&& runtime_applies_template(deployment)
		&& !has_scale_owner(deployment)
		&& replica_owners_are_recoverable(deployment)
		&& deployment_resource_version(deployment).is_some()
}

fn runtime_applies_template(deployment: &Deployment) -> bool {
	deployment
		.metadata
		.managed_fields
		.as_deref()
		.unwrap_or_default()
		.iter()
		.any(|entry| {
			entry.manager.as_deref() == Some(FIELD_MANAGER)
				&& entry.operation.as_deref() == Some("Apply")
				&& entry.subresource.as_deref().is_none_or(str::is_empty)
				&& owns_path(entry, "f:spec", "f:template")
		})
}

fn has_scale_owner(deployment: &Deployment) -> bool {
	deployment
		.metadata
		.managed_fields
		.as_deref()
		.unwrap_or_default()
		.iter()
		.any(|entry| entry.subresource.as_deref() == Some("scale"))
}

fn replica_owners_are_recoverable(deployment: &Deployment) -> bool {
	let mut owners = deployment
		.metadata
		.managed_fields
		.as_deref()
		.unwrap_or_default()
		.iter()
		.filter(|entry| owns_path(entry, "f:spec", "f:replicas"));
	let Some(first) = owners.next() else {
		return false;
	};
	recoverable_replica_owner(first) && owners.all(recoverable_replica_owner)
}

fn recoverable_replica_owner(entry: &ManagedFieldsEntry) -> bool {
	let manager = entry.manager.as_deref();
	entry.operation.as_deref() == Some("Update")
		&& entry.subresource.as_deref().is_none_or(str::is_empty)
		&& (manager == Some(SLEEP_FIELD_MANAGER) || matches!(manager, Some("kube" | "unknown")))
}

fn owns_path(entry: &ManagedFieldsEntry, group: &str, field: &str) -> bool {
	entry
		.fields_v1
		.as_ref()
		.and_then(|fields| fields.0.get(group))
		.and_then(|fields| fields.get(field))
		.is_some()
}

fn conflict_error(conflict: &kube::core::Status) -> RuntimeError {
	api_error(kube::Error::Api(Box::new(conflict.clone())))
}

fn update_params() -> PatchParams {
	PatchParams {
		field_manager: Some(FIELD_MANAGER.to_owned()),
		..Default::default()
	}
}

fn is_replica_only_conflict(status: &kube::core::Status) -> bool {
	let Some(details) = &status.details else {
		return false;
	};

	!details.causes.is_empty()
		&& details.causes.iter().all(|cause| {
			cause.reason == "FieldManagerConflict"
				&& cause.field == ".spec.replicas"
				&& !cause.message.contains("subresource")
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
			401 | 403 => RuntimeError::Forbidden,
			409 => RuntimeError::Conflict,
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
	Resource {
		group: "keda.sh",
		version: "v1alpha1",
		kind: "ScaledObject",
		plural: "scaledobjects",
	},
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

fn prune_set(
	resource_kind: &str,
	existing: &[DynamicObject],
	desired: &BTreeSet<(String, String)>,
) -> Vec<String> {
	existing
		.iter()
		.filter(|object| {
			object
				.labels()
				.get(MANAGED)
				.is_some_and(|value| value == OWNER)
				&& object.owner_references().is_empty()
		})
		.filter_map(|object| {
			// Kubernetes list items normally omit apiVersion and kind, so the
			// homogeneous resource being listed supplies the kind. An explicit
			// kind that disagrees is not treated as this resource.
			let kind = match object.types.as_ref() {
				Some(types) if types.kind != resource_kind => return None,
				_ => resource_kind,
			};
			let name = object.name_any();
			(!matches!(kind, "PersistentVolumeClaim" | "Cluster")
				&& !desired.contains(&(kind.to_owned(), name.clone())))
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

fn sum_kubelet_summary_egress(summary: &KubeletStatsSummary, namespace: &str) -> Option<u64> {
	let mut total = 0_u64;
	let mut saw_any = false;

	for pod in &summary.pods {
		let matches_ns = pod
			.pod_ref
			.as_ref()
			.and_then(|pod_ref| pod_ref.namespace.as_deref())
			== Some(namespace);

		if !matches_ns {
			continue;
		}

		if let Some(network) = &pod.network
			&& let Some(tx) = pod_network_tx_bytes(network)
		{
			total = total.saturating_add(tx);
			saw_any = true;
		}
	}

	saw_any.then_some(total)
}

async fn scrape_kubelet_egress(client: &Client, namespace: &str, pods: &[Pod]) -> Option<u64> {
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
		let request = http::Request::builder()
			.method(http::Method::GET)
			.uri(format!("/api/v1/nodes/{node}/proxy/stats/summary"))
			.body(Vec::new())
			.ok()?;
		let summary = client.request::<KubeletStatsSummary>(request).await.ok()?;
		total = total.saturating_add(sum_kubelet_summary_egress(&summary, namespace)?);
	}

	Some(total)
}

async fn scrape_prometheus_egress(
	http: &reqwest::Client,
	url: &str,
	namespace: &str,
	timeout: Duration,
) -> Option<u64> {
	let Ok(Ok(mut response)) = tokio::time::timeout(timeout, http.get(url).send()).await else {
		return None;
	};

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
	parse_prometheus_egress(text, namespace)
}

/// Parses Prometheus text exposition format for per-namespace network egress
/// counters, checking `leptoskit_egress_bytes_total`,
/// `container_network_transmit_bytes_total`, and `traefik_service_bytes_total`
/// in priority order without double-counting across metric families.
fn parse_prometheus_egress(text: &str, namespace: &str) -> Option<u64> {
	let mut leptoskit_total = 0_u64;
	let mut saw_leptoskit = false;
	let mut container_total = 0_u64;
	let mut saw_container = false;
	let mut traefik_total = 0_u64;
	let mut saw_traefik = false;
	let traefik_prefix = format!("{namespace}-");

	for raw_line in text.lines() {
		let line = raw_line.trim();

		if line.is_empty() || line.starts_with('#') {
			continue;
		}

		let Some(sample) = parse_prometheus_sample(line) else {
			continue;
		};

		match sample.metric {
			"leptoskit_egress_bytes_total" => {
				if label_value(&sample.labels, "namespace") == Some(namespace) {
					leptoskit_total = leptoskit_total.saturating_add(sample.value);
					saw_leptoskit = true;
				}
			}
			"container_network_transmit_bytes_total" => {
				if label_value(&sample.labels, "namespace") == Some(namespace)
					&& label_value(&sample.labels, "interface") != Some("lo")
				{
					container_total = container_total.saturating_add(sample.value);
					saw_container = true;
				}
			}
			"traefik_service_responses_bytes_total" | "traefik_service_bytes_total" => {
				let matches_ns = label_value(&sample.labels, "namespace").map_or_else(
					|| {
						label_value(&sample.labels, "service")
							.is_some_and(|service| service.starts_with(&traefik_prefix))
					},
					|actual| actual == namespace,
				);
				let direction_ok = label_value(&sample.labels, "direction")
					.is_none_or(|dir| matches!(dir, "out" | "response" | "tx"));
				if matches_ns && direction_ok {
					traefik_total = traefik_total.saturating_add(sample.value);
					saw_traefik = true;
				}
			}
			_ => {}
		}
	}

	if saw_leptoskit {
		Some(leptoskit_total)
	} else if saw_container {
		Some(container_total)
	} else if saw_traefik {
		Some(traefik_total)
	} else {
		None
	}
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

#[cfg(test)]
mod tests;
