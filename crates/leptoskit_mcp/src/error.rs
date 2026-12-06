//! Error types for `leptoskit_mcp`.

use serde_json::Value;
use serde_json::json;

use crate::protocol;

/// Result alias for MCP handlers and server operations.
pub type Result<T, E = McpError> = std::result::Result<T, E>;

/// Errors produced by MCP protocol validation, authentication, authorization,
/// and handler execution.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
	/// Malformed JSON-RPC request body (`-32700`).
	#[error("parse error: {0}")]
	ParseError(String),
	/// Structurally invalid JSON-RPC envelope (`-32600`).
	#[error("invalid request: {0}")]
	InvalidRequest(String),
	/// Unknown JSON-RPC method (`-32601`).
	#[error("method not found: {0}")]
	MethodNotFound(String),
	/// Invalid parameters or unknown tool/prompt name (`-32602`).
	#[error("invalid params: {0}")]
	InvalidParams(String),
	/// Caller is not authenticated (`-32001` / HTTP `401`).
	#[error("unauthorized: {0}")]
	Unauthorized(String),
	/// Caller lacks one or more required scopes (`tools/call` returns an
	/// in-band `_meta["mcp/www_authenticate"]` step-up challenge).
	#[error("insufficient scope: {message}")]
	InsufficientScope {
		/// Required OAuth/PAT scopes that were missing.
		required: Vec<String>,
		/// Actionable explanation shown to the caller or model.
		message: String,
	},
	/// Requested resource URI does not exist (`-32002`).
	#[error("resource not found: {uri}")]
	ResourceNotFound {
		/// The URI that could not be resolved.
		uri: String,
	},
	/// `Mcp-Method` or `Mcp-Name` HTTP header disagreed with the JSON-RPC body (`-32020`).
	#[error("header/body mismatch: {0}")]
	HeaderMismatch(String),
	/// Requested protocol version is not supported (`-32022`).
	#[error("unsupported protocol version `{requested}`")]
	UnsupportedProtocolVersion {
		/// The version the client requested.
		requested: String,
		/// Versions this server supports.
		supported: Vec<String>,
	},
	/// Caller exceeded the MCP per-caller rate limit.
	#[error("rate limited (retry after {retry_after_secs}s)")]
	RateLimited {
		/// Seconds until the next request is allowed.
		retry_after_secs: u64,
	},
	/// Handler paused to request user confirmation or form input (MCP `2026-07-28` MRTR).
	#[cfg(feature = "server")]
	#[error("input required: {}", .0.message)]
	InputRequired(Box<crate::elicitation::ElicitationRequest>),
	/// User declined or cancelled an MRTR elicitation prompt.
	#[cfg(feature = "server")]
	#[error("cancelled by user: {0}")]
	ElicitationCancelled(String),
	/// Invalid server or config setup.
	#[error("configuration error: {0}")]
	Config(String),
	/// Failure returned by an underlying RPC operation.
	#[error("rpc error: {0}")]
	Rpc(#[from] leptoskit_rpc::Error),
	/// Failure returned by the database layer.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[error("database error: {0}")]
	Db(#[from] leptoskit_db::DbError),
	/// Failure returned by the authentication layer.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[error("auth error: {0}")]
	Auth(#[from] leptoskit_auth::AuthError),
	/// Failure returned by the identity provider.
	#[cfg(any(feature = "postgres", feature = "sqlite"))]
	#[error("idp error: {0}")]
	Idp(#[from] leptoskit_idp::IdpError),
	/// Internal server error (`-32603`).
	#[error("internal error: {0}")]
	Internal(String),
}

impl McpError {
	/// Constructs an [`McpError::InvalidParams`].
	#[must_use]
	pub fn invalid_params(message: impl Into<String>) -> Self {
		Self::InvalidParams(message.into())
	}

	/// Constructs an [`McpError::ResourceNotFound`].
	#[must_use]
	pub fn resource_not_found(uri: impl Into<String>) -> Self {
		Self::ResourceNotFound { uri: uri.into() }
	}

	/// Constructs an [`McpError::Internal`].
	#[must_use]
	pub fn internal(message: impl Into<String>) -> Self {
		Self::Internal(message.into())
	}

	/// Converts this error into a JSON-RPC error object suitable for the wire.
	/// Never includes internal stack details for unexpected server failures.
	#[must_use]
	pub fn to_json_rpc_error(&self) -> protocol::JsonRpcError {
		match self {
			Self::ParseError(msg) => protocol::JsonRpcError::new(protocol::PARSE_ERROR, msg),
			Self::InvalidRequest(msg) => {
				protocol::JsonRpcError::new(protocol::INVALID_REQUEST, msg)
			}
			Self::MethodNotFound(msg) => {
				protocol::JsonRpcError::new(protocol::METHOD_NOT_FOUND, msg)
			}
			Self::InvalidParams(msg) => protocol::JsonRpcError::new(protocol::INVALID_PARAMS, msg),
			Self::Unauthorized(msg) => protocol::JsonRpcError::new(protocol::UNAUTHORIZED, msg),
			Self::InsufficientScope { required, message } => protocol::JsonRpcError::with_data(
				protocol::UNAUTHORIZED,
				message,
				json!({ "requiredScopes": required }),
			),
			Self::ResourceNotFound { uri } => protocol::JsonRpcError::with_data(
				protocol::RESOURCE_NOT_FOUND,
				format!("resource not found: {uri}"),
				json!({ "uri": uri }),
			),
			Self::HeaderMismatch(msg) => {
				protocol::JsonRpcError::new(protocol::HEADER_MISMATCH, msg)
			}
			Self::UnsupportedProtocolVersion {
				requested,
				supported,
			} => protocol::JsonRpcError::with_data(
				protocol::UNSUPPORTED_PROTOCOL_VERSION,
				format!("unsupported MCP protocol version `{requested}`"),
				json!({ "requested": requested, "supported": supported }),
			),
			Self::RateLimited { retry_after_secs } => protocol::JsonRpcError::with_data(
				protocol::INTERNAL_ERROR,
				format!("rate limited; retry after {retry_after_secs}s"),
				json!({ "retryAfterSecs": retry_after_secs }),
			),
			#[cfg(feature = "server")]
			Self::InputRequired(req) => protocol::JsonRpcError::new(protocol::INVALID_PARAMS, &req.message),
			#[cfg(feature = "server")]
			Self::ElicitationCancelled(msg) => protocol::JsonRpcError::new(protocol::INVALID_PARAMS, msg),
			Self::Rpc(err) => rpc_error_to_json_rpc(err),
			Self::Config(msg) => protocol::JsonRpcError::new(protocol::INTERNAL_ERROR, msg),
			Self::Internal(_) => {
				protocol::JsonRpcError::new(protocol::INTERNAL_ERROR, "internal server error")
			}
			#[cfg(any(feature = "postgres", feature = "sqlite"))]
			Self::Db(_) | Self::Auth(_) | Self::Idp(_) => {
				protocol::JsonRpcError::new(protocol::INTERNAL_ERROR, "internal server error")
			}
		}
	}

	/// Whether this error represents a client HTTP `400 Bad Request` on the
	/// Streamable HTTP transport per MCP `2026-07-28`.
	#[must_use]
	pub const fn is_http_bad_request(&self) -> bool {
		matches!(
			self,
			Self::ParseError(_)
				| Self::InvalidRequest(_)
				| Self::HeaderMismatch(_)
				| Self::UnsupportedProtocolVersion { .. }
		)
	}
}

fn rpc_error_to_json_rpc(err: &leptoskit_rpc::Error) -> protocol::JsonRpcError {
	match err {
		leptoskit_rpc::Error::Invalid(msg) | leptoskit_rpc::Error::NotFound(msg) => {
			protocol::JsonRpcError::new(protocol::INVALID_PARAMS, msg)
		}
		leptoskit_rpc::Error::Unauthorized(msg) | leptoskit_rpc::Error::Forbidden(msg) => {
			protocol::JsonRpcError::new(protocol::UNAUTHORIZED, msg)
		}
		leptoskit_rpc::Error::RateLimited { retry_after } => protocol::JsonRpcError::with_data(
			protocol::INTERNAL_ERROR,
			format!("rate limited; retry after {}s", retry_after.as_secs()),
			Value::Object(serde_json::Map::from_iter([(
				"retryAfterSecs".to_owned(),
				Value::from(retry_after.as_secs()),
			)])),
		),
		other => protocol::JsonRpcError::new(protocol::INTERNAL_ERROR, other.to_string()),
	}
}

impl From<serde_json::Error> for McpError {
	fn from(error: serde_json::Error) -> Self {
		Self::InvalidParams(error.to_string())
	}
}
