//! Asks the cluster whether the cluster worker may do what its role says.
//!
//! A role that was applied isn't yet a role that counts: its binding can name
//! another account, or something else on the cluster can have changed it. The
//! cluster itself is asked, about the account the worker runs as.

use std::collections::BTreeSet;
use std::fmt;

use serde_json::Value;
use serde_json::json;

use super::Document;
use super::POLL;
use super::Session;
use crate::PlatformError;

/// The phase that applies the worker's role.
pub(super) const ROLE_PHASE: &str = "10-worker-rbac";

/// Something a role allows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Permission {
	group: String,
	resource: String,
	subresource: String,
	verb: String,
}

impl Permission {
	/// The question whether `account` of `namespace` has it everywhere.
	fn review(&self, namespace: &str, account: &str) -> Value {
		json!({
			"apiVersion": "authorization.k8s.io/v1",
			"kind": "SubjectAccessReview",
			"spec": {
				"user": format!("system:serviceaccount:{namespace}:{account}"),
				"groups": [
					"system:serviceaccounts",
					format!("system:serviceaccounts:{namespace}"),
					"system:authenticated"
				],
				"resourceAttributes": {
					"group": self.group,
					"resource": self.resource,
					"subresource": self.subresource,
					"verb": self.verb
				}
			}
		})
	}

	/// What an answered question was about, if the answer is yes.
	fn granted(review: &Value) -> Option<Self> {
		// The cluster leaves out what is empty.
		let asked = |name: &str| {
			review["spec"]["resourceAttributes"][name]
				.as_str()
				.unwrap_or_default()
				.to_owned()
		};

		(review["status"]["allowed"] == true).then(|| Self {
			group: asked("group"),
			resource: asked("resource"),
			subresource: asked("subresource"),
			verb: asked("verb"),
		})
	}
}

impl fmt::Display for Permission {
	fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(out, "{} `{}", self.verb, self.resource)?;

		if !self.subresource.is_empty() {
			write!(out, "/{}", self.subresource)?;
		}

		out.write_str("`")?;

		if !self.group.is_empty() {
			write!(out, " in `{}`", self.group)?;
		}

		Ok(())
	}
}

/// Every permission in the worker's role, the one document of its phase that
/// has rules.
fn role_permissions(documents: &[Document]) -> BTreeSet<Permission> {
	let words = |rule: &Value, list: &str| -> Vec<String> {
		rule[list]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(Value::as_str)
			.map(str::to_owned)
			.collect()
	};
	let mut permissions = BTreeSet::new();

	for rule in documents
		.iter()
		.filter(|document| document.phase == ROLE_PHASE)
		.filter_map(|document| document.value["rules"].as_array())
		.flatten()
	{
		let verbs = words(rule, "verbs");

		for group in words(rule, "apiGroups") {
			for path in words(rule, "resources") {
				let (resource, subresource) = path.split_once('/').unwrap_or((&path, ""));

				permissions.extend(verbs.iter().map(|verb| Permission {
					group: group.clone(),
					resource: resource.to_owned(),
					subresource: subresource.to_owned(),
					verb: verb.clone(),
				}));
			}
		}
	}

	permissions
}

/// The namespace and the account the worker runs in and as.
fn worker_account(documents: &[Document]) -> Option<(&str, &str)> {
	documents
		.iter()
		.filter(|document| document.name() == "cluster-worker")
		.find_map(|document| {
			let account = &document.value["spec"]["template"]["spec"]["serviceAccountName"];
			Some((document.namespace(), account.as_str()?))
		})
}

impl Session<'_> {
	/// What the worker's role in this release allows, and the cluster doesn't
	/// let the worker do. Asking changes nothing: the cluster doesn't keep the
	/// questions.
	pub(super) fn worker_lacks(
		&mut self,
		documents: &[Document],
	) -> Result<BTreeSet<Permission>, PlatformError> {
		let Some((namespace, account)) = worker_account(documents) else {
			return Ok(BTreeSet::new());
		};
		let mut permissions = role_permissions(documents);
		let reviews: Vec<Value> = permissions
			.iter()
			.map(|permission| permission.review(namespace, account))
			.collect();
		let file = self.write(
			"reviews.json",
			&json!({"apiVersion": "v1", "kind": "List", "items": reviews}),
		)?;
		let answers = self.kubectl(&["create", "-f", &file.to_string_lossy(), "-o", "json"])?;

		// One answer after the other. What isn't answered isn't granted.
		for answer in serde_json::Deserializer::from_str(&answers).into_iter::<Value>() {
			if let Some(granted) = Permission::granted(&answer?) {
				permissions.remove(&granted);
			}
		}

		Ok(permissions)
	}

	/// Stops an update whose worker couldn't do its work, before anything else
	/// is changed.
	pub(super) fn worker_is_allowed(
		&mut self,
		documents: &[Document],
	) -> Result<(), PlatformError> {
		let mut lacks = self.worker_lacks(documents)?;

		// The cluster takes a moment to go by a role that was just applied.
		for _ in 0..6 {
			if lacks.is_empty() {
				break;
			}

			(self.pause)(POLL);
			lacks = self.worker_lacks(documents)?;
		}

		crate::config::require(
			lacks.is_empty(),
			&format!(
				"the cluster doesn't let the worker {}, which its role allows; the worker was left \
				 as it was",
				listed(&lacks)
			),
		)
	}
}

/// The permissions as one line.
pub(super) fn listed(permissions: &BTreeSet<Permission>) -> String {
	permissions
		.iter()
		.map(Permission::to_string)
		.collect::<Vec<_>>()
		.join(", ")
}
