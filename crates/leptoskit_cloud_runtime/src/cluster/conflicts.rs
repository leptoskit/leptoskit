//! What a refused write says, and what a release does about it.
//!
//! Kubernetes answers an apply with 409 when another field manager set a
//! field to another value, and names the field and the manager. Only those
//! two are ever repeated: the answer's other text may hold what is in the
//! object.

use kube::core::Status;
use kube::core::response::StatusCause;
use serde_json::Value;

use super::api_error;
use crate::RuntimeError;
use crate::kubernetes::POSTGRES_CA_KEY;
use crate::kubernetes::POSTGRES_CA_VARIABLE;

pub(super) const HTTP_CONFLICT: u16 = 409;
const FIELD_CONFLICT: &str = "FieldManagerConflict";
/// How many fields an error names. A Deployment made by something else would
/// have dozens.
const NAMED_FIELDS: usize = 5;

/// The error for a refused write to `kind`/`name`.
pub(super) fn write_error(kind: &str, name: &str, error: kube::Error) -> RuntimeError {
	match error {
		kube::Error::Api(status) if status.code == HTTP_CONFLICT => {
			conflict_error(kind, name, &status)
		}
		error => api_error(error),
	}
}

/// The error for a 409 that `kind`/`name` was answered with.
pub(super) fn conflict_error(kind: &str, name: &str, status: &Status) -> RuntimeError {
	let causes = field_conflicts(status);

	if causes.is_empty() {
		return changed_meanwhile(kind, name);
	}

	let mut fields: Vec<String> = causes
		.iter()
		.take(NAMED_FIELDS)
		.map(|cause| format!("`{}` belongs to {}", field(cause), manager(cause)))
		.collect();

	if causes.len() > NAMED_FIELDS {
		fields.push(format!("and {} more", causes.len() - NAMED_FIELDS));
	}

	RuntimeError::Conflict {
		object: format!("{kind}/{name}"),
		reason: format!(
			"something else set fields this release sets too: {}. Undo that change on the \
			 cluster, then deploy again",
			fields.join(", ")
		),
	}
}

/// The error for `kind`/`name` when it isn't as it was a moment ago.
pub(super) fn changed_meanwhile(kind: &str, name: &str) -> RuntimeError {
	RuntimeError::Conflict {
		object: format!("{kind}/{name}"),
		reason: "it was changed while the release was applied; deploy again".to_owned(),
	}
}

fn field_conflicts(status: &Status) -> Vec<&StatusCause> {
	status
		.details
		.iter()
		.flat_map(|details| &details.causes)
		.filter(|cause| cause.reason == FIELD_CONFLICT)
		.collect()
}

/// The field's path. An entry of a set is named by its value, which is left
/// out.
fn field(cause: &StatusCause) -> String {
	match cause.field.split_once("[=") {
		Some((set, _)) => format!("{set}[…]"),
		None => cause.field.clone(),
	}
}

/// Who owns the field, from `conflict with "kubectl-edit" using apps/v1` or
/// `conflict with "kube-controller-manager" with subresource "scale" using …`.
fn manager(cause: &StatusCause) -> String {
	let mut quoted = cause.message.split('"').skip(1).step_by(2);

	match (cause.message.contains(" with subresource "), quoted.next()) {
		(_, None) => "something else".to_owned(),
		(false, Some(manager)) => format!("`{manager}`"),
		(true, Some(manager)) => {
			format!("`{manager}` ({})", quoted.next().unwrap_or("subresource"))
		}
	}
}

/// A Deployment without the Postgres authority the runtime adds to it, for a
/// process that was given one on the cluster itself.
pub(super) struct WithoutAuthority {
	pub(super) manifest: Value,
	/// Who gave it that one.
	pub(super) manager: String,
}

/// `manifest` without the parts of its Postgres authority that `status` says
/// someone else has set. `None` when anything else is in conflict too.
///
/// An app from before the runtime gave out the authority could only connect
/// if someone added it to the Deployment. That one keeps working, and whoever
/// added it may mean it, so it stays, as one that the release's own
/// environment names does.
pub(super) fn without_authority(manifest: &Value, status: &Status) -> Option<WithoutAuthority> {
	let causes = field_conflicts(status);
	let owner = manager(causes.first()?);
	let mut manifest = manifest.clone();
	let pod = manifest.pointer_mut("/spec/template/spec")?;
	let container = pod.pointer_mut("/containers/0")?;
	let path = format!(".spec.template.spec.containers[name={}]", container["name"]);

	let variables = container.get_mut("env")?.as_array_mut()?;
	let variable = variables
		.iter()
		.position(|variable| variable["name"] == POSTGRES_CA_VARIABLE)
		.map(|index| variables.remove(index))?;
	let without_variables = variables.is_empty();
	let directory = variable["value"]
		.as_str()?
		.strip_suffix(POSTGRES_CA_KEY)?
		.trim_end_matches('/');

	let variable_path = format!("{path}.env[name=\"{POSTGRES_CA_VARIABLE}\"]");
	let mount_path = format!("{path}.volumeMounts[mountPath=\"{directory}\"]");
	let mount_taken = causes
		.iter()
		.any(|cause| cause.field.starts_with(&mount_path));

	if !causes.iter().all(|cause| {
		cause.field.starts_with(&variable_path) || cause.field.starts_with(&mount_path)
	}) {
		return None;
	}

	if without_variables {
		container.as_object_mut()?.remove("env");
	}

	// The variable someone set may name a file in the usual directory, so the
	// certificates stay there unless that is taken as well.
	if mount_taken {
		let mounts = container.get_mut("volumeMounts")?.as_array_mut()?;
		let volume = mounts
			.iter()
			.position(|mount| mount["mountPath"] == directory)
			.map(|index| mounts.remove(index))?;
		pod.get_mut("volumes")?
			.as_array_mut()?
			.retain(|kept| kept["name"] != volume["name"]);
	}

	Some(WithoutAuthority {
		manifest,
		manager: owner,
	})
}
