//! A grant can request and redeem an approval. Only the corresponding
//! first-party browser session can review the action and approve it.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use axum::Form;
use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::http::header;
use axum::response::Html;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use http::request::Parts;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;

use super::Identity;
use super::Server;
use super::identity::AgentAccess;
use super::identity::UserGrant;
use crate::Error;
use crate::Operation;

pub(super) const HEADER: &str = "leptoskit-approval";
pub(super) const REQUIRED: &str = "approval_required";
const TTL: Duration = Duration::from_secs(300);
// Bound both the number of outstanding requests and the amount of data
// a person must review in one action.
const MAX_PENDING: usize = 1024;
const MAX_ARGUMENTS: usize = 16 * 1024;

#[derive(Clone, Default)]
pub(super) struct Approvals(Arc<Mutex<HashMap<String, Pending>>>);

struct Pending {
	action: Action,
	expires: Instant,
	state: State,
}

enum State {
	Requested,
	Reviewing { session: String, nonce: String },
	Approved,
}

#[derive(PartialEq, Eq)]
struct Action {
	grant: UserGrant,
	caller: String,
	service: Option<&'static str>,
	name: &'static str,
	prompt: String,
	arguments: String,
	// Bind even input that a custom serializer omits or normalizes.
	input: [u8; 32],
}

pub(super) struct Attempt {
	approvals: Approvals,
	id: Option<String>,
}

pub(super) fn denied() -> Error {
	Error::forbidden("operation requires verified confirmation")
}

fn random_id() -> crate::Result<String> {
	let mut bytes = [0; 16];
	getrandom::fill(&mut bytes).map_err(|_| Error::server("could not generate approval code"))?;
	Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

impl Attempt {
	pub fn attach(
		identity: &mut Identity,
		approvals: &Approvals,
		parts: &Parts,
	) -> crate::Result<()> {
		let mut supplied = parts.headers.get_all(HEADER).iter();
		let id = supplied
			.next()
			.map(|value| value.to_str().map(str::to_owned))
			.transpose()
			.map_err(|_| denied())?;

		if supplied.next().is_some() {
			return Err(denied());
		}

		identity.context = identity.context.clone().with(Self {
			approvals: approvals.clone(),
			id,
		});
		Ok(())
	}

	pub fn verify<O: Operation>(
		&self,
		identity: &Identity,
		prompt: &'static str,
		input: &Value,
		op: &O,
	) -> crate::Result<()> {
		let Some(AgentAccess::Scoped {
			grant: Some(grant), ..
		}) = identity.context.get::<AgentAccess>()
		else {
			return Err(denied());
		};
		let caller = identity
			.caller
			.as_ref()
			.filter(|id| !id.is_empty())
			.ok_or_else(denied)?;
		let mut typed = serde_json::to_value(op)
			.map_err(|_| Error::invalid("cannot display operation arguments"))?;
		typed.sort_all_objects();
		let arguments = typed.to_string();

		if arguments.len() > MAX_ARGUMENTS {
			return Err(Error::invalid("approval arguments exceed 16 KiB"));
		}

		let prompt = crate::spec::render_confirm_template(prompt, &typed);

		if prompt.len() > MAX_ARGUMENTS {
			return Err(Error::invalid("approval prompt exceeds 16 KiB"));
		}

		let action = Action {
			grant: grant.clone(),
			caller: caller.clone(),
			service: O::SERVICE,
			name: O::NAME,
			prompt,
			arguments,
			input: Sha256::digest(input.to_string()).into(),
		};
		self.approvals.verify(self.id.as_deref(), action)
	}
}

impl Approvals {
	fn verify(&self, id: Option<&str>, action: Action) -> crate::Result<()> {
		let mut entries = self.0.lock().map_err(|_| denied())?;
		let now = Instant::now();
		entries.retain(|_, entry| entry.expires > now);

		if let Some(id) = id {
			// Check and consume under one lock, before dispatch or receipt lookup.
			if entries.get(id).is_some_and(|entry| {
				matches!(entry.state, State::Approved) && entry.action == action
			}) {
				entries.remove(id);

				return Ok(());
			}

			return Err(denied());
		}

		if entries.len() >= MAX_PENDING {
			return Err(Error::too_many("too many pending approvals"));
		}

		let id = random_id()?;
		entries.insert(
			id.clone(),
			Pending {
				action,
				expires: now + TTL,
				state: State::Requested,
			},
		);
		Err(Error::Refused {
			code: REQUIRED.into(),
			message: id,
			status: 428,
		})
	}

	pub fn routes<S: Clone + Send + Sync + 'static>(
		&self,
		server: &Server,
		prefix: &str,
	) -> Router<S> {
		let review = self.clone();
		let approve = self.clone();
		let get_server = server.clone();
		let post_server = server.clone();
		Router::new().route(
			&format!("{prefix}/-/approvals/{{id}}"),
			get(move |Path(id): Path<String>, parts: Parts| async move {
				review.visit(&get_server, &parts, &id, None).await
			})
			.post(
				move |Path(id): Path<String>, parts: Parts, Form(form): Form<Confirmation>| async move {
					approve.visit(&post_server, &parts, &id, Some(form)).await
				},
			),
		)
	}

	async fn visit(
		&self,
		server: &Server,
		parts: &Parts,
		id: &str,
		form: Option<Confirmation>,
	) -> Response {
		let result = match server.identify_caller(parts).await {
			Ok(identity) if !parts.headers.contains_key(header::AUTHORIZATION) => {
				self.review(&identity, id, form)
			}

			_ => Err(denied()),
		};

		match result {
			Ok(html) => (
				[
					(header::CACHE_CONTROL, "no-store"),
					(header::REFERRER_POLICY, "same-origin"),
					(
						header::CONTENT_SECURITY_POLICY,
						"default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
					),
				],
				Html(html),
			)
				.into_response(),
			Err(error) => super::respond::failure(&error),
		}
	}

	fn review(
		&self,
		identity: &Identity,
		id: &str,
		form: Option<Confirmation>,
	) -> crate::Result<String> {
		let Some(AgentAccess::Session(account)) = identity.context.get::<AgentAccess>() else {
			return Err(denied());
		};
		let session = identity
			.caller
			.as_deref()
			.filter(|s| !s.is_empty())
			.ok_or_else(denied)?;
		let mut entries = self.0.lock().map_err(|_| denied())?;
		let entry = entries
			.get_mut(id)
			.filter(|entry| {
				entry.expires > Instant::now()
					&& &entry.action.grant.account == account
					&& !matches!(entry.state, State::Approved)
			})
			.ok_or_else(denied)?;

		if let Some(form) = form {
			if !matches!(&entry.state, State::Reviewing { session: expected, nonce } if session == expected && &form.approve == nonce)
			{
				return Err(denied());
			}
			entry.state = State::Approved;

			return Ok("Approved once. Return to your terminal to repeat the command.".into());
		}

		let nonce = random_id()?;
		entry.state = State::Reviewing {
			session: session.to_owned(),
			nonce: nonce.clone(),
		};
		let action = &entry.action;
		Ok(format!(
			r#"<!doctype html><meta charset="utf-8"><title>Review command</title>
<h1>Review command</h1>
<p>Only approve a command you requested. Check the client, operation and every argument.</p>
<p>Client <code>{}</code> requests <code>{}</code></p>
<h2>{}</h2><pre>{}</pre>
<form method="post"><button name="approve" value="{nonce}">Approve once</button></form>"#,
			text(&action.grant.client),
			text(action.name),
			text(&action.prompt),
			text(&action.arguments),
		))
	}
}

#[derive(Deserialize)]
struct Confirmation {
	approve: String,
}

fn text(value: &str) -> String {
	value
		.replace('&', "&amp;")
		.replace('<', "&lt;")
		.replace('>', "&gt;")
}

pub(super) fn challenge(prefix: &str, id: &str) -> Response {
	(
		StatusCode::PRECONDITION_REQUIRED,
		[(header::CACHE_CONTROL, "no-store")],
		Json(json!({
			"code": REQUIRED,
			"approval_id": id,
			"approval_path": format!("{prefix}/-/approvals/{id}"),
			"expires_in": TTL.as_secs(),
		})),
	)
		.into_response()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn action(name: &'static str) -> Action {
		Action {
			grant: UserGrant {
				account: "ada".into(),
				client: "notes".into(),
				id: "one".into(),
			},
			caller: "delegation:one".into(),
			service: None,
			name,
			prompt: "Delete?".into(),
			arguments: "{}".into(),
			input: Sha256::digest("{}").into(),
		}
	}

	#[test]
	fn expiry_and_other_operations_never_authorize_dispatch() {
		let approvals = Approvals::default();
		let request = || action("delete");
		let error = approvals.verify(None, request()).unwrap_err();
		let id = error.message();
		approvals.0.lock().unwrap().get_mut(id).unwrap().state = State::Approved;
		assert!(approvals.verify(Some(id), action("publish")).is_err());
		let mut other_service = request();
		other_service.service = Some("billing");

		assert!(approvals.verify(Some(id), other_service).is_err());
		approvals.0.lock().unwrap().get_mut(id).unwrap().expires = Instant::now();
		assert!(approvals.verify(Some(id), request()).is_err());
		assert!(approvals.0.lock().unwrap().is_empty());
	}
}
