//! Guarded replica recovery and sleep scaling for managed Deployments.
//!
//! Resuming a workload suspended at zero replicas only transfers replica
//! ownership when the runtime still owns the template, nothing else controls
//! or autoscales the workload, and the live `resourceVersion` guards every
//! write.

use std::collections::BTreeMap;

use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ManagedFieldsEntry;
use kube::ResourceExt;
use kube::api::Api;
use kube::api::ListParams;
use kube::api::Patch;
use kube::api::PatchParams;
use serde_json::Value;

use super::Cluster;
use super::FIELD_MANAGER;
use super::MANAGED;
use super::OWNER;
use super::SELECTOR;
use super::SLEEP_FIELD_MANAGER;
use super::api_error;
use super::conflicts::ASK_SUPPORT;
use super::conflicts::HTTP_CONFLICT;
use super::conflicts::changed_meanwhile;
use super::conflicts::conflict_error;
use super::conflicts::without_authority;
use super::conflicts::write_error;
use crate::ReleaseSpec;
use crate::RuntimeError;
use crate::Scale;
use crate::kubernetes::POSTGRES_CA_VARIABLE;

const DEPLOYMENT: &str = "Deployment";

/// Minimum replica floors for autoscaled processes that do not sleep and can
/// scale above their minimum.
pub(super) fn autoscaled_floors(spec: &ReleaseSpec) -> BTreeMap<&str, u32> {
	spec.processes
		.iter()
		.filter(|process| is_autoscaled(&process.scale))
		.map(|process| (process.name.as_str(), process.scale.min))
		.collect()
}

fn is_autoscaled(scale: &Scale) -> bool {
	!scale.sleep && scale.max > scale.min && scale.min > 0
}

impl Cluster {
	/// Applies one Deployment manifest, recovering a suspended replica owner
	/// on a replica-only conflict and restarting an autoscaled workload that
	/// is still at zero. With `gives_authority`, a Postgres authority someone
	/// set on the Deployment is left there, and the answer says so.
	pub(super) async fn apply_deployment(
		&self,
		namespace: &str,
		name: &str,
		manifest: &Value,
		gives_authority: bool,
		autoscaled_floor: Option<u32>,
	) -> Result<Option<String>, RuntimeError> {
		let mut kept = None;
		let deployments = Api::<Deployment>::namespaced(self.client.clone(), namespace);

		let applied = match patch_apply(&deployments, name, manifest, false).await {
			Ok(deployment) => deployment,

			Err(kube::Error::Api(status)) if should_recover(&status, manifest) => {
				self.recover_suspended_deployment(&deployments, name, manifest, &status)
					.await?;
				return Ok(None);
			}

			Err(kube::Error::Api(status))
				if gives_authority && without_authority(manifest, &status).is_some() =>
			{
				let (deployment, note) = self
					.apply_around_authority(&deployments, name, manifest)
					.await?;
				kept = note;
				deployment
			}

			Err(error) => return Err(write_error(DEPLOYMENT, name, error)),
		};

		// HPA disables scaling while its target is at zero, so a suspended
		// autoscaled workload must start again at the release's minimum.
		if let Some(floor) = autoscaled_floor
			&& deployment_replicas(&applied) == Some(0)
		{
			self.restore_autoscaled_replicas(&deployments, name, &applied, floor)
				.await?;
		}

		Ok(kept)
	}

	/// Applies `manifest` around the parts of its Postgres authority that
	/// someone set on the Deployment, and says so for the deployment's log.
	async fn apply_around_authority(
		&self,
		deployments: &Api<Deployment>,
		name: &str,
		manifest: &Value,
	) -> Result<(Deployment, Option<String>), RuntimeError> {
		let live = deployments.get(name).await.map_err(api_error)?;
		let locked =
			at_version_of(&live, manifest).ok_or_else(|| changed_meanwhile(DEPLOYMENT, name))?;

		// Asked again at the locked resourceVersion, so that what is left out
		// is what someone else has set now. A change after this is refused.
		let status = match patch_apply(deployments, name, &locked, false).await {
			Ok(deployment) => return Ok((deployment, None)),

			Err(kube::Error::Api(status)) if status.code == HTTP_CONFLICT => status,

			Err(error) => return Err(api_error(error)),
		};
		let without = without_authority(&locked, &status)
			.ok_or_else(|| conflict_error(DEPLOYMENT, name, &status))?;
		let deployment = patch_apply(deployments, name, &without.manifest, false)
			.await
			.map_err(|error| write_error(DEPLOYMENT, name, error))?;
		let note = format!(
			"{name} keeps the {POSTGRES_CA_VARIABLE} certificates that {} set on the cluster; \
			 LeptosKit will not update them when the Postgres server's authority changes",
			without.manager
		);

		Ok((deployment, Some(note)))
	}

	async fn recover_suspended_deployment(
		&self,
		deployments: &Api<Deployment>,
		name: &str,
		manifest: &Value,
		conflict: &kube::core::Status,
	) -> Result<(), RuntimeError> {
		let live = deployments.get(name).await.map_err(api_error)?;
		let guarded = guarded_manifest(name, &live, manifest, conflict)?;

		// Re-check against the locked resourceVersion without forcing: anything
		// that changed since the read, or any conflict beyond replicas, stops
		// here before the guarded force can transfer replica ownership.
		match patch_apply(deployments, name, &guarded, false).await {
			Ok(_) => return Ok(()),

			Err(error) if is_replica_conflict(&error) => {}

			Err(error) => return Err(write_error(DEPLOYMENT, name, error)),
		}

		patch_apply(deployments, name, &guarded, true)
			.await
			.map_err(|error| write_error(DEPLOYMENT, name, error))?;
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
			return Err(RuntimeError::Conflict {
				object: format!("{DEPLOYMENT}/{name}"),
				reason: format!(
					"it is at zero replicas, and something other than the runtime decides how \
					 many it has. {ASK_SUPPORT}"
				),
			});
		}

		let resource_version = deployment_resource_version(applied)
			.ok_or_else(|| changed_meanwhile(DEPLOYMENT, name))?;
		let patch = restore_patch(resource_version, floor);
		deployments
			.patch(name, &update_params(), &Patch::Merge(&patch))
			.await
			.map_err(|error| write_error(DEPLOYMENT, name, error))?;
		Ok(())
	}

	/// Scales every managed Deployment to zero with a resourceVersion guard
	/// under the dedicated sleep field manager.
	pub(super) async fn suspend_deployments(&self, namespace: &str) -> Result<(), RuntimeError> {
		let deployments = Api::<Deployment>::namespaced(self.client.clone(), namespace);
		let list = deployments
			.list(&ListParams::default().labels(SELECTOR))
			.await
			.map_err(api_error)?;
		let params = PatchParams {
			field_manager: Some(SLEEP_FIELD_MANAGER.to_owned()),
			..Default::default()
		};

		for deployment in &list.items {
			suspend_deployment(&deployments, deployment, &params).await?;
		}

		Ok(())
	}
}

fn should_recover(status: &kube::core::Status, manifest: &Value) -> bool {
	status.code == HTTP_CONFLICT
		&& is_replica_only_conflict(status)
		&& manifest_replicas(manifest).is_some_and(|replicas| replicas > 0)
}

fn manifest_replicas(manifest: &Value) -> Option<i64> {
	manifest.pointer("/spec/replicas").and_then(Value::as_i64)
}

async fn patch_apply(
	deployments: &Api<Deployment>,
	name: &str,
	manifest: &Value,
	force: bool,
) -> Result<Deployment, kube::Error> {
	let params = if force {
		PatchParams::apply(FIELD_MANAGER).force()
	} else {
		PatchParams::apply(FIELD_MANAGER)
	};

	deployments
		.patch(name, &params, &Patch::Apply(manifest))
		.await
}

fn guarded_manifest(
	name: &str,
	live: &Deployment,
	manifest: &Value,
	conflict: &kube::core::Status,
) -> Result<Value, RuntimeError> {
	if !safe_to_restore_replicas(live) {
		return Err(conflict_error(DEPLOYMENT, name, conflict));
	}

	at_version_of(live, manifest).ok_or_else(|| conflict_error(DEPLOYMENT, name, conflict))
}

/// `manifest`, to be applied only while the Deployment is as it is in `live`.
fn at_version_of(live: &Deployment, manifest: &Value) -> Option<Value> {
	let resource_version = deployment_resource_version(live)?;
	let mut locked = manifest.clone();
	locked.get_mut("metadata")?.as_object_mut()?.insert(
		"resourceVersion".to_owned(),
		Value::String(resource_version.to_owned()),
	);

	Some(locked)
}

fn restore_patch(resource_version: &str, floor: u32) -> Value {
	serde_json::json!({
		"metadata": { "resourceVersion": resource_version },
		"spec": { "replicas": floor },
	})
}

async fn suspend_deployment(
	deployments: &Api<Deployment>,
	deployment: &Deployment,
	params: &PatchParams,
) -> Result<(), RuntimeError> {
	let name = deployment.name_any();
	let resource_version = deployment_resource_version(deployment)
		.ok_or_else(|| changed_meanwhile(DEPLOYMENT, &name))?;
	// A minimal replicas-only merge patch under its own manager keeps other
	// managers' fields and annotations intact; replaying the live Deployment
	// through apply would take ownership of them.
	let patch = serde_json::json!({
		"metadata": { "resourceVersion": resource_version },
		"spec": { "replicas": 0 },
	});
	deployments
		.patch(&name, params, &Patch::Merge(&patch))
		.await
		.map_err(|error| write_error(DEPLOYMENT, &name, error))?;
	Ok(())
}

fn deployment_resource_version(deployment: &Deployment) -> Option<&str> {
	deployment
		.metadata
		.resource_version
		.as_deref()
		.filter(|version| !version.is_empty())
}

fn deployment_replicas(deployment: &Deployment) -> Option<i32> {
	deployment.spec.as_ref().and_then(|spec| spec.replicas)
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
pub(super) fn safe_to_restore_replicas(deployment: &Deployment) -> bool {
	owned_by_runtime(deployment)
		&& deployment_replicas(deployment) == Some(0)
		&& runtime_applies_template(deployment)
		&& !has_scale_owner(deployment)
		&& replica_owners_are_recoverable(deployment)
		&& deployment_resource_version(deployment).is_some()
}

fn managed_fields(deployment: &Deployment) -> &[ManagedFieldsEntry] {
	deployment
		.metadata
		.managed_fields
		.as_deref()
		.unwrap_or_default()
}

fn runtime_applies_template(deployment: &Deployment) -> bool {
	managed_fields(deployment).iter().any(|entry| {
		entry.manager.as_deref() == Some(FIELD_MANAGER)
			&& entry.operation.as_deref() == Some("Apply")
			&& has_no_subresource(entry)
			&& owns_path(entry, "f:spec", "f:template")
	})
}

fn has_no_subresource(entry: &ManagedFieldsEntry) -> bool {
	entry.subresource.as_deref().is_none_or(str::is_empty)
}

fn has_scale_owner(deployment: &Deployment) -> bool {
	managed_fields(deployment)
		.iter()
		.any(|entry| entry.subresource.as_deref() == Some("scale"))
}

fn replica_owners_are_recoverable(deployment: &Deployment) -> bool {
	let mut owners = managed_fields(deployment)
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
		&& has_no_subresource(entry)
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

fn is_replica_conflict(error: &kube::Error) -> bool {
	match error {
		kube::Error::Api(status) => {
			status.code == HTTP_CONFLICT && is_replica_only_conflict(status)
		}
		_ => false,
	}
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
