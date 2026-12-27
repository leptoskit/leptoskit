//! Headless query and mutation scopes for `/.well-known/mcp-connect.json` and
//! `/mcp-tokens` Personal Access Token management.
//!
//! Uses `leptoskit_auth::client::send` so browser cookies and native bearer
//! sessions work automatically across web, desktop, and mobile.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::client::HttpResponse;
use leptoskit_auth::client::Method;
use leptoskit_auth::client::send;
use leptoskit_mcp::ConnectMetadata;
use leptoskit_mcp::tables::CreatePersonalAccessTokenRequest;
use leptoskit_mcp::tables::CreatedPersonalAccessToken;
use leptoskit_mcp::tables::PersonalAccessTokenSummary;
use leptoskit_query::MutationScope;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryScope;
use leptoskit_query::Retry;
use leptoskit_query::use_query;
use serde::de::DeserializeOwned;

/// Fetches public MCP connection discovery metadata from
/// `GET /.well-known/mcp-connect.json`.
#[must_use]
pub fn connect_metadata() -> QueryScope<(), ConnectMetadata, ErrorResponse> {
	QueryScope::new(|()| async {
		let response = send(
			Method::Get,
			"/.well-known/mcp-connect.json".to_owned(),
			None,
		)
		.await?;
		decode_json(&response)
	})
	.with_retry(transient())
}

/// Subscribes to [`connect_metadata`] as a reactive [`QueryHandle`].
#[track_caller]
#[must_use]
pub fn use_connect_metadata() -> QueryHandle<ConnectMetadata, ErrorResponse> {
	use_query(connect_metadata(), || ())
}

/// Lists the signed-in account's Personal Access Tokens from `GET /mcp-tokens`.
#[must_use]
pub fn personal_access_tokens() -> QueryScope<(), Vec<PersonalAccessTokenSummary>, ErrorResponse> {
	QueryScope::new(|()| async {
		let response = send(Method::Get, "/mcp-tokens".to_owned(), None).await?;
		decode_json(&response)
	})
	.with_retry(transient())
}

/// Subscribes to [`personal_access_tokens`] as a reactive [`QueryHandle`].
#[track_caller]
#[must_use]
pub fn use_personal_access_tokens() -> QueryHandle<Vec<PersonalAccessTokenSummary>, ErrorResponse> {
	use_query(personal_access_tokens(), || ())
}

/// Creates a new Personal Access Token (`POST /mcp-tokens`) and invalidates
/// [`personal_access_tokens`] on success.
#[must_use]
pub fn create_personal_access_token()
-> MutationScope<CreatePersonalAccessTokenRequest, CreatedPersonalAccessToken, ErrorResponse> {
	MutationScope::new(|request: CreatePersonalAccessTokenRequest| async move {
		let body = serde_json::to_string(&request).map_err(|err| {
			make_error(
				"invalid_request",
				format!("failed to encode request: {err}"),
			)
		})?;
		let response = send(Method::Post, "/mcp-tokens".to_owned(), Some(body)).await?;
		decode_json(&response)
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_scope(&personal_access_tokens())
			.await;
	})
}

/// Immediately revokes a Personal Access Token (`DELETE /mcp-tokens/{id}`) and
/// invalidates [`personal_access_tokens`] on success.
#[must_use]
pub fn revoke_personal_access_token() -> MutationScope<String, bool, ErrorResponse> {
	MutationScope::new(|token_id: String| async move {
		let path = format!("/mcp-tokens/{token_id}");
		let response = send(Method::Delete, path, None).await?;
		match response.status {
			200 | 204 => Ok(true),
			404 => Ok(false),
			_ => Err(decode_error(&response)),
		}
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_scope(&personal_access_tokens())
			.await;
	})
}

fn decode_json<T: DeserializeOwned>(response: &HttpResponse) -> Result<T, ErrorResponse> {
	if !(200..300).contains(&response.status) {
		return Err(decode_error(response));
	}

	serde_json::from_slice(&response.body).map_err(|err| {
		make_error(
			"invalid_response",
			format!("invalid JSON from MCP endpoint: {err}"),
		)
	})
}

fn decode_error(response: &HttpResponse) -> ErrorResponse {
	if let Ok(err) = serde_json::from_slice::<ErrorResponse>(&response.body) {
		return err;
	}

	if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&response.body)
		&& let Some(code) = value.get("error").and_then(serde_json::Value::as_str)
	{
		let message = value
			.get("error_description")
			.or_else(|| value.get("message"))
			.and_then(serde_json::Value::as_str)
			.unwrap_or("request failed");

		return make_error(code, message);
	}

	let code = match response.status {
		401 => "login_required",
		403 => "forbidden",
		404 => "not_found",
		429 => "rate_limited",
		_ => "server_error",
	};

	make_error(code, format!("HTTP {}", response.status))
}

fn make_error(error: impl Into<String>, message: impl Into<String>) -> ErrorResponse {
	ErrorResponse {
		error: error.into(),
		message: message.into(),
		retry_after: None,
	}
}

fn transient() -> Retry<ErrorResponse> {
	Retry::decide(|attempt, error: &ErrorResponse| attempt < 2 && error.error == "network")
}
