//! Owned server-function protocol, encoding, error, and trait definitions for
//! `leptoskit_rpc`.
//!
//! Replaces external `leptos::server_fn` so `#[api]`, `#[server]`, `FnError`,
//! OpenAPI export, and SDK generation run with zero external Leptos
//! dependencies.

use std::fmt;
use std::marker::PhantomData;

pub use leptoskit_rpc_macros::server;
use serde::Deserialize;
use serde::Serialize;

/// Content type carried on the wire by an encoding or error encoder.
pub trait ContentType {
	/// MIME media type (for example `application/json`).
	const CONTENT_TYPE: &'static str;
}

/// Request or response wire encoding for an HTTP server function.
pub trait Encoding: ContentType {
	/// HTTP method used when this encoding is the request input encoding.
	const METHOD: http::Method;
}

/// Standard HTTP protocol pairing an input [`Encoding`] and output [`Encoding`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Http<Input, Output>(PhantomData<fn() -> (Input, Output)>);

/// Marker error type used when a server function has no custom application
/// error type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoCustomError;

impl fmt::Display for NoCustomError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("no custom error")
	}
}

impl std::error::Error for NoCustomError {}

/// Standard wire-serializable encodings for `#[server]` functions.
pub mod codec {
	use super::ContentType;
	use super::Encoding;

	/// URL-encoded `POST` form body (`application/x-www-form-urlencoded`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PostUrl;
	impl ContentType for PostUrl {
		const CONTENT_TYPE: &'static str = "application/x-www-form-urlencoded";
	}
	impl Encoding for PostUrl {
		const METHOD: http::Method = http::Method::POST;
	}

	/// URL query string on `GET` (`application/x-www-form-urlencoded`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct GetUrl;
	impl ContentType for GetUrl {
		const CONTENT_TYPE: &'static str = "application/x-www-form-urlencoded";
	}
	impl Encoding for GetUrl {
		const METHOD: http::Method = http::Method::GET;
	}

	/// URL-encoded `PUT` form body (`application/x-www-form-urlencoded`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PutUrl;
	impl ContentType for PutUrl {
		const CONTENT_TYPE: &'static str = "application/x-www-form-urlencoded";
	}
	impl Encoding for PutUrl {
		const METHOD: http::Method = http::Method::PUT;
	}

	/// URL-encoded `PATCH` form body (`application/x-www-form-urlencoded`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PatchUrl;
	impl ContentType for PatchUrl {
		const CONTENT_TYPE: &'static str = "application/x-www-form-urlencoded";
	}
	impl Encoding for PatchUrl {
		const METHOD: http::Method = http::Method::PATCH;
	}

	/// URL query string on `DELETE` (`application/x-www-form-urlencoded`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct DeleteUrl;
	impl ContentType for DeleteUrl {
		const CONTENT_TYPE: &'static str = "application/x-www-form-urlencoded";
	}
	impl Encoding for DeleteUrl {
		const METHOD: http::Method = http::Method::DELETE;
	}

	/// JSON body on `POST` or JSON response (`application/json`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct Json;
	impl ContentType for Json {
		const CONTENT_TYPE: &'static str = "application/json";
	}
	impl Encoding for Json {
		const METHOD: http::Method = http::Method::POST;
	}

	/// JSON body on `PUT` (`application/json`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PutJson;
	impl ContentType for PutJson {
		const CONTENT_TYPE: &'static str = "application/json";
	}
	impl Encoding for PutJson {
		const METHOD: http::Method = http::Method::PUT;
	}

	/// JSON body on `PATCH` (`application/json`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PatchJson;
	impl ContentType for PatchJson {
		const CONTENT_TYPE: &'static str = "application/json";
	}
	impl Encoding for PatchJson {
		const METHOD: http::Method = http::Method::PATCH;
	}

	/// Plain-text response/error encoding (`text/plain`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct PlainText;
	impl ContentType for PlainText {
		const CONTENT_TYPE: &'static str = "text/plain";
	}
	impl Encoding for PlainText {
		const METHOD: http::Method = http::Method::POST;
	}

	/// Streaming text encoding (rejected by `#[api]`).
	#[derive(Debug, Clone, Copy, Default)]
	pub struct StreamingText;
	impl ContentType for StreamingText {
		const CONTENT_TYPE: &'static str = "text/plain";
	}
	impl Encoding for StreamingText {
		const METHOD: http::Method = http::Method::POST;
	}

	/// Placeholder text stream type for compile-fail / diagnostic tests.
	#[derive(Debug, Default)]
	pub struct TextStream;
}

/// Wire error encoder metadata for server-function error types.
pub trait FromServerFnError: Sized {
	/// Encoding used to serialize this error over HTTP.
	type Encoder: ContentType;

	/// Wraps a generic server-fn failure into `Self`.
	fn from_server_fn_error(value: ServerFnErrorErr) -> Self;
}

/// Underlying error cases carried by [`ServerFnError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerFnErrorErr {
	/// Error registering the server function.
	Registration(String),
	/// Network / request transport failure.
	Request(String),
	/// Response transport failure.
	Response(String),
	/// Server handler failure.
	ServerError(String),
	/// Deserialization failure.
	Deserialization(String),
	/// Serialization failure.
	Serialization(String),
	/// Argument parsing failure.
	Args(String),
	/// Missing required argument.
	MissingArg(String),
	/// Middleware failure.
	MiddlewareError(String),
}

/// Standard server-function error type compatible with [`crate::FnError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerFnError<E = NoCustomError> {
	/// A custom application error value.
	WrappedServerError(E),
	/// Error registering the server function.
	Registration(String),
	/// Network / request transport failure.
	Request(String),
	/// Response transport failure.
	Response(String),
	/// Server handler failure.
	ServerError(String),
	/// Deserialization failure.
	Deserialization(String),
	/// Serialization failure.
	Serialization(String),
	/// Argument parsing failure.
	Args(String),
	/// Missing required argument.
	MissingArg(String),
	/// Middleware failure.
	MiddlewareError(String),
}

/// Wire-serialized form of a [`ServerFnError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerializedServerFnError {
	/// `Kind|message` wire body.
	pub body: String,
}

impl<E> ServerFnError<E> {
	/// Constructs a [`ServerFnError::ServerError`] from any displayable value.
	#[allow(
		clippy::needless_pass_by_value,
		reason = "matches ServerFnError::new(impl ToString) API"
	)]
	pub fn new(msg: impl ToString) -> Self {
		Self::ServerError(msg.to_string())
	}
}

impl<E: fmt::Display> ServerFnError<E> {
	/// Serializes this error into its `Kind|message` wire representation.
	#[must_use]
	pub fn ser(&self) -> SerializedServerFnError {
		let body = match self {
			Self::WrappedServerError(err) => format!("WrappedServerFn|{err}"),
			Self::Registration(msg) => format!("Registration|{msg}"),
			Self::Request(msg) => format!("Request|{msg}"),
			Self::Response(msg) => format!("Response|{msg}"),
			Self::ServerError(msg) => format!("ServerError|{msg}"),
			Self::Deserialization(msg) => format!("Deserialization|{msg}"),
			Self::Serialization(msg) => format!("Serialization|{msg}"),
			Self::Args(msg) => format!("Args|{msg}"),
			Self::MissingArg(msg) => format!("MissingArg|{msg}"),
			Self::MiddlewareError(msg) => format!("MiddlewareError|{msg}"),
		};

		SerializedServerFnError { body }
	}
}

impl ServerFnError<NoCustomError> {
	/// Deserializes a `Kind|message` wire body back into a [`ServerFnError`].
	#[must_use]
	pub fn de(body: impl AsRef<str>) -> Self {
		let text = body.as_ref();
		let Some((kind, msg)) = text.split_once('|') else {
			return Self::ServerError(text.to_owned());
		};
		let msg = msg.to_owned();

		match kind {
			"Registration" => Self::Registration(msg),
			"Request" => Self::Request(msg),
			"Response" => Self::Response(msg),
			"ServerError" | "WrappedServerFn" => Self::ServerError(msg),
			"Deserialization" => Self::Deserialization(msg),
			"Serialization" => Self::Serialization(msg),
			"Args" => Self::Args(msg),
			"MissingArg" => Self::MissingArg(msg),
			"MiddlewareError" => Self::MiddlewareError(msg),
			_ => Self::ServerError(text.to_owned()),
		}
	}
}

impl<E: fmt::Display> fmt::Display for ServerFnError<E> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::WrappedServerError(err) => write!(f, "{err}"),
			Self::Registration(msg)
			| Self::Request(msg)
			| Self::Response(msg)
			| Self::ServerError(msg)
			| Self::Deserialization(msg)
			| Self::Serialization(msg)
			| Self::Args(msg)
			| Self::MissingArg(msg)
			| Self::MiddlewareError(msg) => f.write_str(msg),
		}
	}
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for ServerFnError<E> {}

impl<E> FromServerFnError for ServerFnError<E> {
	type Encoder = codec::PlainText;

	fn from_server_fn_error(value: ServerFnErrorErr) -> Self {
		match value {
			ServerFnErrorErr::Registration(m) => Self::Registration(m),
			ServerFnErrorErr::Request(m) => Self::Request(m),
			ServerFnErrorErr::Response(m) => Self::Response(m),
			ServerFnErrorErr::ServerError(m) => Self::ServerError(m),
			ServerFnErrorErr::Deserialization(m) => Self::Deserialization(m),
			ServerFnErrorErr::Serialization(m) => Self::Serialization(m),
			ServerFnErrorErr::Args(m) => Self::Args(m),
			ServerFnErrorErr::MissingArg(m) => Self::MissingArg(m),
			ServerFnErrorErr::MiddlewareError(m) => Self::MiddlewareError(m),
		}
	}
}

impl From<String> for ServerFnError<NoCustomError> {
	fn from(msg: String) -> Self {
		Self::ServerError(msg)
	}
}

impl From<&str> for ServerFnError<NoCustomError> {
	fn from(msg: &str) -> Self {
		Self::ServerError(msg.to_owned())
	}
}

/// Metadata contract implemented by `#[server]`-generated argument structs.
pub trait ServerFn: Sized {
	/// Full HTTP path (for example `/api/list_todos`).
	const PATH: &'static str;
	/// Success return type.
	type Output;
	/// Error type returned on failure.
	type Error: FromServerFnError;
	/// Wire protocol (for example `Http<PostUrl, Json>`).
	type Protocol;
}

/// Marker protocol for WebSocket server functions (rejected by `#[api]`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Websocket<Input, Output>(PhantomData<fn() -> (Input, Output)>);

/// Marker JSON encoding alias for WebSocket protocol tests.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonEncoding;
