//! What a call the API server refused says.
//!
//! Kubernetes names the verb and the resource a role doesn't allow. Only
//! those two are repeated: the answer's other text may hold what is in the
//! object.

use kube::core::Status;

use super::conflicts::ASK_SUPPORT;
use crate::RuntimeError;

const HTTP_UNAUTHORIZED: u16 = 401;
/// The verbs a role gives out.
const VERBS: [&str; 8] = [
	"get",
	"list",
	"watch",
	"create",
	"update",
	"patch",
	"delete",
	"deletecollection",
];

/// The error for a 401 or 403 that a call was answered with.
pub(super) fn refusal(status: &Status) -> RuntimeError {
	let reason = if status.code == HTTP_UNAUTHORIZED {
		"the cluster did not accept the worker's credentials".to_owned()
	} else if let Some((verb, resource)) = missing_permission(&status.message) {
		format!("the worker's role does not allow it to {verb} {resource}")
	} else if status.message.contains("exceeded quota") {
		"it would go over the environment's quota".to_owned()
	} else {
		"the cluster does not allow it".to_owned()
	};

	RuntimeError::Forbidden {
		reason: format!("{reason}. {ASK_SUPPORT}"),
	}
}

/// The verb and the resource, from `… cannot get resource "deployments" in API
/// group "apps" in the namespace "…"`.
fn missing_permission(message: &str) -> Option<(&str, String)> {
	let (before, after) = message.split_once(" resource \"")?;
	let verb = before.rsplit_once(" cannot ")?.1;
	let (resource, after) = after.split_once("\" in API group \"")?;
	let group = after.split('"').next()?;

	if !VERBS.contains(&verb) || !is_name(resource) || !(group.is_empty() || is_name(group)) {
		return None;
	}

	let resource = if group.is_empty() {
		format!("`{resource}`")
	} else {
		format!("`{resource}` in `{group}`")
	};

	Some((verb, resource))
}

/// Whether `text` can name a resource, a subresource or an API group.
fn is_name(text: &str) -> bool {
	!text.is_empty()
		&& text.bytes().all(|byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"./-".contains(&byte)
		})
}
