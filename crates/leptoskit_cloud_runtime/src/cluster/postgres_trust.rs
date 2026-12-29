//! Guarded recovery of old field ownership on the platform's managed Postgres
//! trust bundle.
//!
//! Only the platform-rendered `PGSSLROOTCERT` variable, its matching CA mount,
//! and its volume are recovered in place. The live Deployment must already
//! carry a coherent platform trust bundle, own the template through the
//! runtime's apply manager, keep the conflicting ownership on a known legacy
//! client update, and lock the write to the live `resourceVersion`.

use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ManagedFieldsEntry;
use serde_json::Value;

use super::Cluster;
use super::FIELD_MANAGER;
use super::api_error;
use super::replicas::HTTP_CONFLICT;
use super::replicas::conflict_error;
use super::replicas::deployment_resource_version;
use super::replicas::has_no_subresource;
use super::replicas::is_legacy_client_manager;
use super::replicas::owned_by_runtime;
use super::replicas::patch_apply;
use super::replicas::runtime_applies_template;
use crate::RuntimeError;
use crate::kubernetes::POSTGRES_CA_DB_SECRET;
use crate::kubernetes::POSTGRES_CA_DIRECTORY;
use crate::kubernetes::POSTGRES_CA_KEY;
use crate::kubernetes::POSTGRES_CA_OTHER_DIRECTORY;
use crate::kubernetes::POSTGRES_CA_SECRET;
use crate::kubernetes::POSTGRES_CA_VARIABLE;
use crate::kubernetes::POSTGRES_CA_VOLUME;

/// The default mode Kubernetes gives a Secret volume and its projection.
const SECRET_DEFAULT_MODE: i32 = 420;

/// The platform-added managed Postgres trust bundle in a rendered Deployment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RenderedTrustBundle {
	pub(super) container: String,
	pub(super) directory: String,
	pub(super) mount_name: String,
}

/// One exact conflict field and its managedFields ownership path, generated
/// from the rendered trust bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AllowedTrustField {
	field: String,
	tokens: Vec<String>,
}

impl RenderedTrustBundle {
	/// Read the platform trust bundle from `manifest`. `None` unless the
	/// manifest carries exactly the coherent bundle the platform renders for
	/// `expected_secret`.
	pub(super) fn from_manifest(manifest: &Value, expected_secret: &str) -> Option<Self> {
		let name = manifest.pointer("/metadata/name").and_then(Value::as_str)?;

		if name.is_empty() {
			return None;
		}

		let pod = manifest.pointer("/spec/template/spec")?;
		let containers = pod.get("containers")?.as_array()?;
		let [container] = containers.as_slice() else {
			return None;
		};
		let container_name = container
			.get("name")
			.and_then(Value::as_str)
			.filter(|name| !name.is_empty())?;
		let envs = container.get("env")?.as_array()?;
		let mut variables = envs
			.iter()
			.filter(|env| env.get("name").and_then(Value::as_str) == Some(POSTGRES_CA_VARIABLE));
		let variable = variables.next()?;

		if variables.next().is_some()
			|| variable
				.get("valueFrom")
				.is_some_and(|value| !value.is_null())
		{
			return None;
		}

		let value = variable.get("value")?.as_str()?;
		let directory = value.strip_suffix(&format!("/{POSTGRES_CA_KEY}"))?;

		if !is_platform_ca_directory(directory) {
			return None;
		}

		let mounts = container.get("volumeMounts")?.as_array()?;
		let mut matching_mounts = mounts
			.iter()
			.filter(|mount| mount.get("mountPath").and_then(Value::as_str) == Some(directory));
		let mount = matching_mounts.next()?;

		if matching_mounts.next().is_some()
			|| mount.get("readOnly").and_then(Value::as_bool) != Some(true)
			|| has_nonempty_string(mount, "subPath")
			|| has_nonempty_string(mount, "subPathExpr")
		{
			return None;
		}

		let mount_name = mount.get("name")?.as_str()?;

		if !is_platform_ca_volume(mount_name) {
			return None;
		}

		let volumes = pod.get("volumes")?.as_array()?;
		let mut matching_volumes = volumes
			.iter()
			.filter(|volume| volume.get("name").and_then(Value::as_str) == Some(mount_name));
		let volume = matching_volumes.next()?;

		if matching_volumes.next().is_some() {
			return None;
		}

		let secret = volume.get("secret")?;

		if secret.get("secretName").and_then(Value::as_str) != Some(expected_secret)
			|| secret
				.get("defaultMode")
				.is_some_and(|value| !value.is_null())
			|| secret.get("optional").is_some_and(|value| !value.is_null())
		{
			return None;
		}

		let items = secret.get("items")?.as_array()?;
		let [item] = items.as_slice() else {
			return None;
		};

		if item.get("key").and_then(Value::as_str) != Some(POSTGRES_CA_KEY)
			|| item.get("path").and_then(Value::as_str) != Some(POSTGRES_CA_KEY)
			|| item.get("mode").is_some_and(|value| !value.is_null())
		{
			return None;
		}

		Some(Self {
			container: container_name.to_owned(),
			directory: directory.to_owned(),
			mount_name: mount_name.to_owned(),
		})
	}

	/// The exact SSA conflict fields and managedFields tokens this rendered
	/// bundle may own: `PGSSLROOTCERT`, the CA mount, and the CA volume.
	fn allowed_fields(&self) -> Vec<AllowedTrustField> {
		let container = format!(
			".spec.template.spec.containers[name=\"{}\"]",
			self.container
		);
		let env = format!("{container}.env[name=\"{POSTGRES_CA_VARIABLE}\"]");
		let mount = format!("{container}.volumeMounts[mountPath=\"{}\"]", self.directory);
		let volume = format!(".spec.template.spec.volumes[name=\"{}\"]", self.mount_name);
		let item = format!("{volume}.secret.items[key=\"{POSTGRES_CA_KEY}\"]");
		let container_tokens = |suffix: &[String]| {
			let mut tokens = vec![
				"f:spec".to_owned(),
				"f:template".to_owned(),
				"f:spec".to_owned(),
				"f:containers".to_owned(),
				key_token("name", &self.container),
			];
			tokens.extend(suffix.iter().cloned());
			tokens
		};
		let volume_tokens = |suffix: &[String]| {
			let mut tokens = vec![
				"f:spec".to_owned(),
				"f:template".to_owned(),
				"f:spec".to_owned(),
				"f:volumes".to_owned(),
				key_token("name", &self.mount_name),
			];
			tokens.extend(suffix.iter().cloned());
			tokens
		};

		vec![
			AllowedTrustField {
				field: format!("{env}.value"),
				tokens: container_tokens(&[
					"f:env".to_owned(),
					key_token("name", POSTGRES_CA_VARIABLE),
					"f:value".to_owned(),
				]),
			},
			AllowedTrustField {
				field: format!("{mount}.name"),
				tokens: container_tokens(&[
					"f:volumeMounts".to_owned(),
					key_token("mountPath", &self.directory),
					"f:name".to_owned(),
				]),
			},
			AllowedTrustField {
				field: format!("{mount}.readOnly"),
				tokens: container_tokens(&[
					"f:volumeMounts".to_owned(),
					key_token("mountPath", &self.directory),
					"f:readOnly".to_owned(),
				]),
			},
			AllowedTrustField {
				field: format!("{volume}.secret"),
				tokens: volume_tokens(&["f:secret".to_owned()]),
			},
			AllowedTrustField {
				field: format!("{volume}.secret.secretName"),
				tokens: volume_tokens(&["f:secret".to_owned(), "f:secretName".to_owned()]),
			},
			AllowedTrustField {
				field: format!("{volume}.secret.items"),
				tokens: volume_tokens(&["f:secret".to_owned(), "f:items".to_owned()]),
			},
			AllowedTrustField {
				field: item.clone(),
				tokens: volume_tokens(&[
					"f:secret".to_owned(),
					"f:items".to_owned(),
					key_token("key", POSTGRES_CA_KEY),
				]),
			},
			AllowedTrustField {
				field: format!("{item}.key"),
				tokens: volume_tokens(&[
					"f:secret".to_owned(),
					"f:items".to_owned(),
					key_token("key", POSTGRES_CA_KEY),
					"f:key".to_owned(),
				]),
			},
			AllowedTrustField {
				field: format!("{item}.path"),
				tokens: volume_tokens(&[
					"f:secret".to_owned(),
					"f:items".to_owned(),
					key_token("key", POSTGRES_CA_KEY),
					"f:path".to_owned(),
				]),
			},
		]
	}
}

fn key_token(key: &str, value: &str) -> String {
	let mut map = serde_json::Map::new();
	map.insert(key.to_owned(), Value::String(value.to_owned()));
	format!("k:{}", Value::Object(map))
}

fn has_nonempty_string(value: &Value, key: &str) -> bool {
	value
		.get(key)
		.and_then(Value::as_str)
		.is_some_and(|text| !text.is_empty())
}

fn is_platform_location(value: &str, base: &str) -> bool {
	if value == base {
		return true;
	}

	value
		.strip_prefix(base)
		.and_then(|suffix| suffix.strip_prefix('-'))
		.is_some_and(|suffix| {
			!suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()) && suffix != "0"
		})
}

fn is_platform_ca_directory(directory: &str) -> bool {
	is_platform_location(directory, POSTGRES_CA_DIRECTORY)
		|| is_platform_location(directory, POSTGRES_CA_OTHER_DIRECTORY)
}

fn is_platform_ca_volume(name: &str) -> bool {
	is_platform_location(name, POSTGRES_CA_VOLUME)
}

fn is_platform_ca_secret(name: &str) -> bool {
	name == POSTGRES_CA_SECRET || name == POSTGRES_CA_DB_SECRET
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrustConflict {
	field: String,
	manager: String,
	tokens: Vec<String>,
}

/// Whether a Deployment conflict is exclusively about the rendered platform
/// trust bundle and names only known legacy client owners.
pub(super) fn is_trust_bundle_conflict(
	status: &kube::core::Status,
	rendered: &RenderedTrustBundle,
) -> bool {
	trust_conflicts(status, rendered).is_some()
}

fn trust_conflicts(
	status: &kube::core::Status,
	rendered: &RenderedTrustBundle,
) -> Option<Vec<TrustConflict>> {
	if status.code != HTTP_CONFLICT {
		return None;
	}

	let allowed = rendered.allowed_fields();
	let details = status.details.as_ref()?;
	let mut conflicts = Vec::with_capacity(details.causes.len());

	for cause in &details.causes {
		if cause.reason != "FieldManagerConflict" {
			return None;
		}

		let manager = manager_from_message(&cause.message)?;

		if !is_legacy_client_manager(Some(manager.as_str())) {
			return None;
		}

		let allowed = allowed
			.iter()
			.find(|allowed| allowed.field == cause.field)?;

		conflicts.push(TrustConflict {
			field: cause.field.clone(),
			manager,
			tokens: allowed.tokens.clone(),
		});
	}

	(!conflicts.is_empty()).then_some(conflicts)
}

/// Reads the manager from Kubernetes' conflict wording:
/// `conflict with "<manager>" using <apiVersion>[ at <timestamp>]`.
fn manager_from_message(message: &str) -> Option<String> {
	let rest = message.strip_prefix("conflict with \"")?;
	let (manager, suffix) = rest.split_once('"')?;

	if manager.is_empty() || manager.chars().any(char::is_control) {
		return None;
	}

	let suffix = suffix.strip_prefix(" using ")?;
	let (version, timestamp) = match suffix.split_once(" at ") {
		Some((version, timestamp)) => (version, Some(timestamp)),
		None => (suffix, None),
	};

	if version.is_empty() || version.chars().any(char::is_whitespace) || version.contains('"') {
		return None;
	}

	if let Some(timestamp) = timestamp
		&& (timestamp.is_empty()
			|| timestamp.chars().any(char::is_whitespace)
			|| timestamp.contains('"')
			|| timestamp.chars().any(char::is_control))
	{
		return None;
	}

	Some(manager.to_owned())
}

fn repeated_conflicts_match(verified: &[TrustConflict], repeated: &[TrustConflict]) -> bool {
	repeated.iter().all(|repeated| {
		verified.iter().any(|verified| {
			verified.field == repeated.field && verified.manager == repeated.manager
		})
	})
}

fn recoverable_legacy_owner(entry: &ManagedFieldsEntry) -> bool {
	entry.operation.as_deref() == Some("Update")
		&& has_no_subresource(entry)
		&& is_legacy_client_manager(entry.manager.as_deref())
}

fn owns_tokens(entry: &ManagedFieldsEntry, tokens: &[String]) -> bool {
	let Some(fields) = entry.fields_v1.as_ref() else {
		return false;
	};
	let mut node = &fields.0;

	for (index, token) in tokens.iter().enumerate() {
		if index > 0 && node.as_object().is_some_and(serde_json::Map::is_empty) {
			return true;
		}

		let Some(next) = node.as_object().and_then(|object| object.get(token)) else {
			return false;
		};

		node = next;
	}

	node.is_object()
}

fn safe_to_take_trust_fields(live: &Deployment, conflicts: &[TrustConflict]) -> bool {
	let entries = live.metadata.managed_fields.as_deref().unwrap_or_default();

	for conflict in conflicts {
		if !is_legacy_client_manager(Some(conflict.manager.as_str())) {
			return false;
		}

		let mut cause_owner = false;

		for entry in entries
			.iter()
			.filter(|entry| owns_tokens(entry, &conflict.tokens))
		{
			if entry.manager.as_deref() == Some(FIELD_MANAGER) {
				continue;
			}

			if !recoverable_legacy_owner(entry) {
				return false;
			}

			if entry.manager.as_deref() == Some(conflict.manager.as_str()) {
				cause_owner = true;
			}
		}

		if !cause_owner {
			return false;
		}
	}

	true
}

fn live_has_platform_trust_bundle(live: &Deployment, rendered: &RenderedTrustBundle) -> bool {
	let Some(pod) = live
		.spec
		.as_ref()
		.and_then(|spec| spec.template.spec.as_ref())
	else {
		return false;
	};
	let mut containers = pod
		.containers
		.iter()
		.filter(|container| container.name == rendered.container);
	let Some(container) = containers.next() else {
		return false;
	};

	if containers.next().is_some() {
		return false;
	}

	let envs = container.env.as_deref().unwrap_or_default();
	let mut variables = envs.iter().filter(|env| env.name == POSTGRES_CA_VARIABLE);
	let Some(variable) = variables.next() else {
		return false;
	};

	if variables.next().is_some() || variable.value_from.is_some() {
		return false;
	}

	let Some(value) = variable.value.as_deref() else {
		return false;
	};
	let Some(directory) = value.strip_suffix(&format!("/{POSTGRES_CA_KEY}")) else {
		return false;
	};

	if !is_platform_ca_directory(directory) {
		return false;
	}

	let mounts = container.volume_mounts.as_deref().unwrap_or_default();
	let mut matching_mounts = mounts.iter().filter(|mount| mount.mount_path == directory);
	let Some(mount) = matching_mounts.next() else {
		return false;
	};

	if matching_mounts.next().is_some()
		|| mount.read_only != Some(true)
		|| mount
			.sub_path
			.as_deref()
			.is_some_and(|path| !path.is_empty())
		|| mount
			.sub_path_expr
			.as_deref()
			.is_some_and(|expr| !expr.is_empty())
		|| !is_platform_ca_volume(&mount.name)
	{
		return false;
	}

	let volumes = pod.volumes.as_deref().unwrap_or_default();
	let mut matching_volumes = volumes.iter().filter(|volume| volume.name == mount.name);
	let Some(volume) = matching_volumes.next() else {
		return false;
	};

	if matching_volumes.next().is_some() {
		return false;
	}

	let Some(secret) = volume.secret.as_ref() else {
		return false;
	};
	let Some(secret_name) = secret.secret_name.as_deref() else {
		return false;
	};

	if !is_platform_ca_secret(secret_name)
		|| !matches!(secret.default_mode, None | Some(SECRET_DEFAULT_MODE))
		|| secret.optional.is_some()
	{
		return false;
	}

	let Some(items) = secret.items.as_deref() else {
		return false;
	};

	let [item] = items else {
		return false;
	};

	item.key == POSTGRES_CA_KEY
		&& item.path == POSTGRES_CA_KEY
		&& matches!(item.mode, None | Some(SECRET_DEFAULT_MODE))
}

fn guarded_trust_manifest(
	name: &str,
	live: &Deployment,
	manifest: &Value,
	rendered: &RenderedTrustBundle,
	conflicts: &[TrustConflict],
	conflict: &kube::core::Status,
) -> Result<Value, RuntimeError> {
	let manifest_name = manifest.pointer("/metadata/name").and_then(Value::as_str);

	if manifest_name != Some(name)
		|| live.metadata.name.as_deref() != Some(name)
		|| !owned_by_runtime(live)
		|| !runtime_applies_template(live)
		|| !safe_to_take_trust_fields(live, conflicts)
		|| !live_has_platform_trust_bundle(live, rendered)
	{
		return Err(conflict_error(conflict));
	}

	let resource_version =
		deployment_resource_version(live).ok_or_else(|| conflict_error(conflict))?;
	let mut guarded = manifest.clone();
	let metadata = guarded
		.get_mut("metadata")
		.and_then(Value::as_object_mut)
		.ok_or_else(|| conflict_error(conflict))?;
	metadata.insert(
		"resourceVersion".to_owned(),
		Value::String(resource_version.to_owned()),
	);

	Ok(guarded)
}

fn repeated_trust_conflicts(
	error: &kube::Error,
	rendered: &RenderedTrustBundle,
) -> Option<Vec<TrustConflict>> {
	match error {
		kube::Error::Api(status) => trust_conflicts(status, rendered),
		_ => None,
	}
}

impl Cluster {
	/// Recovers legacy client ownership of the platform's managed Postgres
	/// trust bundle without taking user overrides or unrelated fields.
	pub(super) async fn recover_postgres_trust(
		&self,
		deployments: &kube::api::Api<Deployment>,
		name: &str,
		manifest: &Value,
		rendered: &RenderedTrustBundle,
		conflict: &kube::core::Status,
	) -> Result<Deployment, RuntimeError> {
		let conflicts =
			trust_conflicts(conflict, rendered).ok_or_else(|| conflict_error(conflict))?;
		let live = deployments.get(name).await.map_err(api_error)?;
		let guarded =
			guarded_trust_manifest(name, &live, manifest, rendered, &conflicts, conflict)?;

		match patch_apply(deployments, name, &guarded, false).await {
			Ok(deployment) => Ok(deployment),
			Err(error) => {
				let Some(repeated) = repeated_trust_conflicts(&error, rendered) else {
					return Err(api_error(error));
				};

				if !repeated_conflicts_match(&conflicts, &repeated) {
					return Err(api_error(error));
				}

				patch_apply(deployments, name, &guarded, true)
					.await
					.map_err(api_error)
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn rendered() -> RenderedTrustBundle {
		RenderedTrustBundle {
			container: "app".to_owned(),
			directory: "/etc/leptoskit/postgres-ca".to_owned(),
			mount_name: "leptoskit-postgres-ca".to_owned(),
		}
	}

	fn status(causes: &[Value]) -> kube::core::Status {
		serde_json::from_value(json!({
			"status": "Failure",
			"message": "conflict",
			"reason": "Conflict",
			"code": 409,
			"details": {"causes": causes}
		}))
		.expect("status")
	}

	#[test]
	fn trust_conflict_fields_are_exact_and_legacy_owned() {
		let rendered = rendered();
		let cause = |field: &str, message: &str| {
			json!({
				"reason": "FieldManagerConflict",
				"message": message,
				"field": field
			})
		};
		let manager = "conflict with \"kube\" using apps/v1";
		let valid = status(&[cause(
			".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
			manager,
		)]);
		assert!(is_trust_bundle_conflict(&valid, &rendered));

		let valid_with_timestamp = status(&[cause(
			".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
			"conflict with \"kube\" using apps/v1 at 2026-01-01T00:00:00Z",
		)]);
		assert!(is_trust_bundle_conflict(&valid_with_timestamp, &rendered));

		let valid_mount = status(&[cause(
			".spec.template.spec.containers[name=\"app\"].volumeMounts[mountPath=\"/etc/leptoskit/postgres-ca\"].readOnly",
			manager,
		)]);
		assert!(is_trust_bundle_conflict(&valid_mount, &rendered));

		let valid_volume = status(&[cause(
			".spec.template.spec.volumes[name=\"leptoskit-postgres-ca\"].secret.secretName",
			manager,
		)]);
		assert!(is_trust_bundle_conflict(&valid_volume, &rendered));

		let malformed = [
			status(&[]),
			status(&[cause("", manager)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].bogus",
				manager,
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"other\"].env[name=\"PGSSLROOTCERT\"].value",
				manager,
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with kube using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"kube using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"\" using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"junk conflict with \"kube\" using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"kube\" using apps/v1 junk",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"kube\" with subresource \"scale\" using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"kube-controller-manager\" with subresource \"scale\" using apps/v1",
			)]),
			status(&[cause(
				".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value",
				"conflict with \"kubectl-edit\" using apps/v1",
			)]),
			status(&[json!({
				"reason": "Unknown",
				"message": manager,
				"field": ".spec.template.spec.containers[name=\"app\"].env[name=\"PGSSLROOTCERT\"].value"
			})]),
		];

		for status in &malformed {
			assert!(!is_trust_bundle_conflict(status, &rendered));
		}
	}
}
