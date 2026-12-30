//! What a refused write says, and what a release does about it.
//!
//! Kubernetes answers an apply with 409 when another field manager set a
//! field to another value, and names the field and the manager. Only those
//! two are ever repeated: the answer's other text may hold what is in the
//! object.

use kube::core::Status;
use kube::core::response::StatusCause;
use serde_json::Value;
use serde_json::json;

use super::api_error;
use crate::RuntimeError;
use crate::kubernetes::POSTGRES_CA_KEY;
use crate::kubernetes::POSTGRES_CA_VARIABLE;

pub(super) const HTTP_CONFLICT: u16 = 409;
const FIELD_CONFLICT: &str = "FieldManagerConflict";
/// How many fields an error names. A Deployment made by something else would
/// have dozens.
const NAMED_FIELDS: usize = 5;
/// Someone who deploys to the cloud can't change the cluster, and never has to.
pub(super) const ASK_SUPPORT: &str = "Contact LeptosKit Cloud support with this message";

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

	// What to do comes first: a deployment's sheet cuts a long reason short.
	RuntimeError::Conflict {
		object: format!("{kind}/{name}"),
		reason: format!(
			"something else has set fields that this release sets too. {ASK_SUPPORT}: {}",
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

/// A Deployment that leaves alone the parts of the Postgres authority that
/// someone else has set.
pub(super) struct WithoutAuthority {
	pub(super) manifest: Value,
	/// Who set them.
	pub(super) manager: String,
}

/// An entry of a list in a pod's spec, which Kubernetes tells apart from the
/// list's others by its `key`.
struct Entry {
	list: &'static str,
	key: &'static str,
	id: Value,
	/// How a conflict names it.
	path: String,
}

impl Entry {
	fn new(list: &'static str, key: &'static str, id: Value, parent: &str) -> Self {
		let name = list.rsplit('/').next().unwrap_or(list);
		let path = format!("{parent}.{name}[{key}={id}]");

		Self {
			list,
			key,
			id,
			path,
		}
	}

	fn holds(&self, cause: &StatusCause) -> bool {
		cause.field.starts_with(&self.path)
	}

	/// Asks for no more than that `pod` has the entry. Without the entry,
	/// Kubernetes would remove what an earlier release had set in it.
	fn leave_as_it_is(&self, pod: &mut Value) -> Option<()> {
		let entries = pod.pointer_mut(self.list)?.as_array_mut()?;
		let entry = entries
			.iter_mut()
			.find(|entry| entry[self.key] == self.id)?;
		*entry = json!({ self.key: self.id });
		Some(())
	}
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
	let [variable, mount, volume] = authority(pod)?;

	if !causes.iter().all(|cause| {
		[&variable, &mount, &volume]
			.iter()
			.any(|entry| entry.holds(cause))
	}) {
		return None;
	}

	let taken = |entry: &Entry| causes.iter().any(|cause| entry.holds(cause));

	if taken(&variable) {
		variable.leave_as_it_is(pod)?;
	}

	if taken(&mount) {
		mount.leave_as_it_is(pod)?;
	}

	if taken(&volume) {
		volume.leave_as_it_is(pod)?;
	} else if taken(&mount) {
		// Nothing mounts it now.
		pod.pointer_mut(volume.list)?
			.as_array_mut()?
			.retain(|kept| kept["name"] != volume.id);
	}

	Some(WithoutAuthority {
		manifest,
		manager: owner,
	})
}

/// The variable, the mount and the volume that give `pod` its authority.
fn authority(pod: &Value) -> Option<[Entry; 3]> {
	const POD: &str = ".spec.template.spec";

	let container = pod.pointer("/containers/0")?;
	let find = |list: &str, key: &str, id: &str| {
		let entries = container[list].as_array()?;
		entries.iter().find(|entry| entry[key] == id)
	};
	let directory = find("env", "name", POSTGRES_CA_VARIABLE)?["value"]
		.as_str()?
		.strip_suffix(POSTGRES_CA_KEY)?
		.trim_end_matches('/');
	let volume = find("volumeMounts", "mountPath", directory)?["name"].clone();
	let parent = format!("{POD}.containers[name={}]", container["name"]);

	Some([
		Entry::new(
			"/containers/0/env",
			"name",
			json!(POSTGRES_CA_VARIABLE),
			&parent,
		),
		Entry::new(
			"/containers/0/volumeMounts",
			"mountPath",
			json!(directory),
			&parent,
		),
		Entry::new("/volumes", "name", volume, POD),
	])
}
