//! A 428 invites the account owner to review one write in the browser.
//! Never navigate to server-supplied URLs or approve or replay a request here.

use reqwest::header::HeaderValue;
use serde::Deserialize;
use serde_json::json;

use crate::{api, ux::Failure};

const PREFIX: &str = "__RPC_PREFIX__";

#[derive(Debug, Deserialize)]
pub struct Challenge {
	code: String,
	approval_id: String,
	approval_path: String,
	expires_in: u64,
}

fn valid_id(id: &str) -> bool {
	id.len() == 32
		&& id
			.bytes()
			.all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn header(id: String) -> Result<HeaderValue, Failure> {
	let invalid = || Failure::input("Expected --approval to be 32 lowercase hexadecimal digits");

	if !valid_id(&id) {
		return Err(invalid());
	}

	let mut value = HeaderValue::from_str(&id).map_err(|_| invalid())?;
	value.set_sensitive(true);
	Ok(value)
}

pub fn attach(api: api::Client, id: Option<HeaderValue>) -> api::Client {
	match id {
		Some(value) => api.with_header(
			reqwest::header::HeaderName::from_static("leptoskit-approval"),
			value,
		),
		None => api,
	}
}

pub fn run<T: serde::Serialize>(
	server: &str,
	outcome: Result<T, api::Error>,
	machine: bool,
) -> Result<String, Failure> {
	let Err(api::Error::Approval(challenge)) = outcome else {
		return super::run(outcome);
	};
	let Challenge {
		code,
		approval_id,
		approval_path,
		expires_in,
	} = challenge;
	let path = format!("{PREFIX}/-/approvals/{approval_id}");

	if code != "approval_required"
		|| !valid_id(&approval_id)
		|| approval_path != path
		|| expires_in == 0
	{
		return Err(Failure::remote());
	}
	let origin = reqwest::Url::parse(server)
		.map_err(|_| Failure::remote())?
		.origin();
	let review_url = format!("{}{path}", origin.ascii_serialization());
	let message = "Review in a signed-in browser. Only after approval, repeat the same command with the same arguments, credentials and any idempotency key.";

	if machine {
		eprintln!(
			"{}",
			json!({"ok": false, "error": {
				"code": code, "message": message, "review_url": review_url,
				"approval_id": approval_id, "expires_in": expires_in, "resume_flag": "--approval"
			}})
		);
	} else {
		eprintln!(
			"Approval required (expires in {expires_in} seconds): {review_url}\n{message}\nAdd --approval {approval_id}"
		);
	}

	std::process::exit(7)
}
