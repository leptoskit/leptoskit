//! Refuses what the worker's own role doesn't allow, as the API server does,
//! so that a new call without its permission fails every test that makes it.

use axum::http::HeaderMap;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::response::IntoResponse;
use axum::response::Response;
use k8s_openapi::api::rbac::v1::PolicyRule;
use serde_json::json;

use super::applies;
use crate::kubernetes::worker_rbac;

/// What a request acts on, as a role names it.
struct Target<'a> {
	group: &'a str,
	/// With its subresource, as in `pods/log`.
	resource: String,
	named: bool,
}

/// The API server's answer to a request the worker's role doesn't allow.
pub(super) fn refusal(method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<Response> {
	let target = target(uri.path());
	let rules = worker_rbac("kube-system", "leptoskit-cloud-worker")
		.0
		.rules
		.unwrap_or_default();
	let verb = verbs(method, &target, headers)
		.iter()
		.find(|verb| !rules.iter().any(|rule| allows(rule, verb, &target)))?;

	Some(forbidden(verb, &target))
}

/// What `path` acts on: `/api/v1/…` or `/apis/<group>/<version>/…`, then
/// `[namespaces/<namespace>/]<resource>[/<name>[/<subresource>…]]`.
fn target(path: &str) -> Target<'_> {
	let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();

	let (group, rest) = match parts.as_slice() {
		["api", _, rest @ ..] => ("", rest),
		["apis", group, _, rest @ ..] => (*group, rest),
		_ => panic!("not a path of the Kubernetes API: {path}"),
	};

	let rest = match rest {
		["namespaces", _, rest @ ..] if !rest.is_empty() => rest,
		_ => rest,
	};

	let resource = match rest {
		[resource, _, subresource, ..] => format!("{resource}/{subresource}"),
		[resource, ..] => (*resource).to_owned(),
		[] => panic!("no resource in {path}"),
	};

	Target {
		group,
		resource,
		named: rest.len() > 1,
	}
}

/// The verbs a role has to allow for the request.
fn verbs(method: &Method, target: &Target<'_>, headers: &HeaderMap) -> &'static [&'static str] {
	match *method {
		Method::GET if target.named => &["get"],
		Method::GET => &["list"],
		// Applying an object that isn't there makes it.
		Method::PATCH if applies(headers) => &["patch", "create"],
		Method::PATCH => &["patch"],
		Method::DELETE if target.named => &["delete"],
		Method::DELETE => &["deletecollection"],
		Method::POST => &["create"],
		Method::PUT => &["update"],
		_ => panic!("the worker never sends {method}"),
	}
}

fn allows(rule: &PolicyRule, verb: &str, target: &Target<'_>) -> bool {
	let holds =
		|list: &Option<Vec<String>>, name: &str| list.iter().flatten().any(|entry| entry == name);

	holds(&rule.api_groups, target.group)
		&& holds(&rule.resources, &target.resource)
		&& rule.verbs.iter().any(|entry| entry == verb)
}

fn forbidden(verb: &str, target: &Target<'_>) -> Response {
	let Target {
		group, resource, ..
	} = target;
	let body = json!({
		"kind": "Status",
		"apiVersion": "v1",
		"status": "Failure",
		"reason": "Forbidden",
		"code": StatusCode::FORBIDDEN.as_u16(),
		"message": format!(
			"{resource}.{group} \"app\" is forbidden: User \
			 \"system:serviceaccount:kube-system:leptoskit-cloud-worker\" cannot {verb} resource \
			 \"{resource}\" in API group \"{group}\" in the namespace \"lk-0\""
		)
	});

	(StatusCode::FORBIDDEN, axum::Json(body)).into_response()
}
