//! A refusal an agent can act on: what broke, where, the number that missed and the next edit.
use crate::strict::join;
use serde::Serialize;
use serde_json::Value;
use std::{fmt, io, path::Path};

pub type Result<T> = std::result::Result<T, Failure>;

/// Stable identifiers. An agent may branch on these; the message is for reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
	Usage,
	InvalidRecipe,
	UnsupportedVersion,
	UnknownReference,
	InvalidInput,
	LimitExceeded,
	InvalidGeometry,
	CodecFailed,
	CheckFailed,
	/// Two traces were given each other's cameras.
	SwappedCamera,
	/// A trace is not of the shape that the others show.
	InconsistentViews,
	InvalidStore,
	/// `head` no longer names the revision that an edit started from.
	ParentMoved,
	UnknownRevision,
	UnknownPart,
	InvalidCamera,
	NoAdapter,
	OutOfView,
	RenderFailed,
	Io,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
	pub code: Code,
	/// The `id` of the step at fault, when one step is.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub step: Option<String>,
	/// Where the value sits in the recipe, such as `steps[0].profile.wear`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub field: Option<String>,
	pub message: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub measured: Option<Value>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub allowed: Option<Value>,
	/// One concrete edit or command that moves past this failure.
	pub next: String,
	/// Further failed checks from the same evaluation, largest first.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub related: Vec<Detail>,
}

/// Boxed so that a `Result` stays small on the paths that succeed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Failure(Box<Detail>);

impl Failure {
	pub fn new(code: Code, message: impl Into<String>, next: impl Into<String>) -> Self {
		Self(Box::new(Detail {
			code,
			step: None,
			field: None,
			message: message.into(),
			measured: None,
			allowed: None,
			next: next.into(),
			related: Vec::new(),
		}))
	}

	pub fn io(action: &str, path: &Path, error: &io::Error) -> Self {
		Self::new(
			Code::Io,
			format!("cannot {action} {}: {error}", path.display()),
			"check that the path exists and that this process may read and write it",
		)
	}

	#[must_use]
	pub fn step(mut self, id: &str) -> Self {
		self.0.step = Some(id.to_owned());
		self
	}

	#[must_use]
	pub fn field(mut self, field: impl Into<String>) -> Self {
		self.0.field = Some(field.into());
		self
	}

	/// The same failure, seen from the document that holds its field at `prefix`.
	#[must_use]
	pub fn within(mut self, prefix: &str) -> Self {
		let field = self.0.field.take().unwrap_or_default();
		self.0.field = Some(join(prefix, &field));
		self
	}

	#[must_use]
	pub fn measured(mut self, value: impl Into<Value>) -> Self {
		self.0.measured = Some(value.into());
		self
	}

	#[must_use]
	pub fn allowed(mut self, value: impl Into<Value>) -> Self {
		self.0.allowed = Some(value.into());
		self
	}

	#[must_use]
	pub fn related(mut self, others: impl IntoIterator<Item = Self>) -> Self {
		self.0
			.related
			.extend(others.into_iter().map(|other| *other.0));
		self
	}

	#[cfg(test)]
	pub fn detail(&self) -> &Detail {
		&self.0
	}
}

impl fmt::Display for Failure {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}. Next: {}", self.0.message, self.0.next)
	}
}

impl std::error::Error for Failure {}

/// The one shape of every reply: `ok` with the answer's fields, or `ok: false` with
/// the failure under `error`.
pub fn envelope(outcome: &Result<Value>) -> Value {
	match outcome {
		Ok(Value::Object(answer)) => {
			let mut reply = answer.clone();
			reply.insert("ok".into(), Value::Bool(true));
			Value::Object(reply)
		}
		Ok(answer) => serde_json::json!({"ok": true, "answer": answer}),
		Err(failure) => serde_json::json!({"ok": false, "error": failure}),
	}
}
