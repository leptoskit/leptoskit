//! The specification types: one plain-data description of the published RPC.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;

/// Marks a serialized [`ApiSpec`] so consumers can reject other JSON.
pub const SPEC_MARKER: &str = "leptoskit_rpc_spec";

/// The specification version this crate writes. Version 2 added
/// [`ApiFunction::kind`]; version 3 added [`ApiSpec::channels`] and
/// [`ApiSpec::live_path`]; version 4 made [`ApiParam::required`]
/// independent of nullability and added [`ApiSpec::rpc_path`]. This crate
/// still reads versions 1 to 3, whose functions are all [`ApiKind::Call`] in
/// version 1, which publish no channels before version 3, and whose nullable
/// arguments are optional.
pub const SPEC_VERSION: u32 = 4;

/// The prefix an operation's route mounts at by default, relative to its
/// origin, before `[rpc].path` moves it.
pub const DEFAULT_RPC_PATH: &str = "/rpc";

/// Schema annotation recording an argument's server-side default without
/// executing the default function or claiming its result is a fixed value.
pub const SERVER_DEFAULT_SCHEMA_KEY: &str = "x-leptoskit-server-default";

/// Where a server serves the live socket by default, relative to its
/// origin.
pub const DEFAULT_LIVE_PATH: &str = "/live";

/// The oldest specification version this crate reads.
pub const OLDEST_SPEC_VERSION: u32 = 1;

/// The environment variable naming the file the server writes its spec to
/// when asked (see `leptoskit_rpc::spec::export_if_requested`).
pub const SPEC_OUT_ENV: &str = "LEPTOSKIT_RPC_SPEC_OUT";
/// Overrides the spec title; set by the CLI from `leptoskit.toml`.
pub const SPEC_TITLE_ENV: &str = "LEPTOSKIT_RPC_SPEC_TITLE";
/// Overrides the spec version; set by the CLI from `leptoskit.toml`.
pub const SPEC_VERSION_ENV: &str = "LEPTOSKIT_RPC_SPEC_VERSION";
/// Overrides the spec description; set by the CLI from `leptoskit.toml`.
pub const SPEC_DESCRIPTION_ENV: &str = "LEPTOSKIT_RPC_SPEC_DESCRIPTION";
/// Overrides the server URLs, comma separated; set by the CLI from
/// `leptoskit.toml`.
pub const SPEC_SERVERS_ENV: &str = "LEPTOSKIT_RPC_SPEC_SERVERS";
/// Overrides where the live socket is served; set by the CLI from
/// `leptoskit.toml`'s `[rpc].live_path` (or `[rpc].path`/live).
pub const SPEC_LIVE_PATH_ENV: &str = "LEPTOSKIT_RPC_SPEC_LIVE_PATH";
/// Overrides where the operations mount, such as `/gateway`; set by the CLI
/// from `leptoskit.toml`'s `[rpc].path`.
pub const SPEC_PATH_ENV: &str = "LEPTOSKIT_RPC_SPEC_PATH";
/// Exports one service's spec instead of the app's: the operations declared
/// with `#[rpc::query(service = "...")]` and the like for that service.
pub const SPEC_SERVICE_ENV: &str = "LEPTOSKIT_RPC_SPEC_SERVICE";

/// What kind of operation a function is, which decides how a client may
/// call it.
///
/// Queries and mutations always speak JSON: a `POST` to `/api/<name>` with
/// the arguments as one JSON object, answered with the result as JSON or an
/// error as `Kind|message` text, exactly like a `#[server]` function with the
/// `Json` encoding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApiKind {
	/// A leptos `#[server]` function, with its own HTTP encoding.
	#[default]
	Call,
	/// An `#[rpc::query]`: reads, with no effects, so calling it twice is
	/// harmless.
	Query,
	/// An `#[rpc::mutation]`: one transaction. A call that sends an
	/// `Idempotency-Key` header runs once however often it is sent.
	Mutation,
	/// An `#[rpc::action]`: may call anything, outside any transaction, so
	/// a client never sends it twice by itself.
	Action,
	/// An `#[rpc::stream]`: items over time on the live connection, opened
	/// with credits. It has no one-shot HTTP form.
	Stream,
}

impl ApiKind {
	/// The kind's name in the spec: `call`, `query`, `mutation`, `action`,
	/// or `stream`.
	#[must_use]
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Call => "call",
			Self::Query => "query",
			Self::Mutation => "mutation",
			Self::Action => "action",
			Self::Stream => "stream",
		}
	}

	/// Whether a one-shot `POST` can call it: every kind but a stream,
	/// which only the live connection opens.
	#[must_use]
	pub fn is_callable_over_http(self) -> bool {
		!matches!(self, Self::Stream)
	}

	/// Whether a call can carry an idempotency key.
	#[must_use]
	pub fn is_idempotent_with_key(self) -> bool {
		matches!(self, Self::Mutation)
	}
}

/// Everything the tooling knows about one published server function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiFunction {
	/// The function name: the operation id, and the basis for client method
	/// and command names.
	pub name: String,
	/// What kind of operation it is. Absent in version 1 specs, where every
	/// function is a [`ApiKind::Call`].
	#[serde(default)]
	pub kind: ApiKind,
	/// Where the function lives, such as `my_app::api::todos`.
	pub module_path: String,
	/// The name of the struct the `#[server]` macro generates for the
	/// function, such as `ListTodos`.
	pub struct_name: String,
	/// The doc comment, with `///` markers stripped.
	#[serde(default)]
	pub docs: String,
	/// The route, beginning with a slash, such as `/api/list_todos`.
	pub path: String,
	/// The HTTP method, uppercase.
	pub method: String,
	/// How the request is encoded.
	pub input: HttpInput,
	/// How a successful response is encoded.
	pub output: HttpOutput,
	/// The content type errors come back as. The leptos default is
	/// `text/plain` holding `Kind|message`; custom error encodings say so
	/// here.
	pub error_content_type: String,
	/// The function's arguments, in declaration order.
	#[serde(default)]
	pub params: Vec<ApiParam>,
	/// The JSON Schema of the success value.
	pub output_schema: Value,
	/// Whether the function is internal: callable, just not publicized.
	/// Generated clients leave it out unless internal functions are asked
	/// for.
	#[serde(default)]
	pub internal: bool,
	/// Whether the function is deprecated.
	#[serde(default)]
	pub deprecated: bool,
	/// Grouping tags, from `#[api(tag = "...")]`.
	#[serde(default)]
	pub tags: Vec<String>,
	/// The OAuth scopes a third-party app's access token must carry to call
	/// the function, from `#[api(scope = ...)]`. Empty for a function only
	/// the app's own sessions may call.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub scopes: Vec<String>,
	/// Opt-in operation shared with agent surfaces. Absent in legacy specs.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub agent: Option<crate::AgentOperation>,
}

/// One argument of an [`ApiFunction`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiParam {
	/// The argument name, as it appears on the wire.
	pub name: String,
	/// The argument's doc, from the `# Arguments` section of the function's
	/// doc comment.
	#[serde(default)]
	pub docs: String,
	/// The JSON Schema of the argument's type.
	pub schema: Value,
	/// Whether the argument must be sent. Nullability describes its value,
	/// independently of whether its key may be omitted.
	#[serde(default = "default_true")]
	pub required: bool,
}

impl ApiParam {
	/// Whether a client must always send this argument.
	#[must_use]
	pub fn is_required(&self) -> bool {
		self.required
	}
}

fn default_true() -> bool {
	true
}

/// One published `#[rpc::channel]`: who may join is the server's business;
/// the spec carries what a client sends to join, what members send each
/// other, and what each shows the others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiChannel {
	/// The channel's name, as a client joins it.
	pub name: String,
	/// Where the channel is declared, such as `my_app::chat`.
	pub module_path: String,
	/// The join argument struct's name, such as `Chat`.
	pub struct_name: String,
	/// The doc comment, with `///` markers stripped.
	#[serde(default)]
	pub docs: String,
	/// The join arguments' wire names, in declaration order.
	///
	/// A client names the channel instance it joins with the arguments
	/// serialized as compact JSON in this order, the way the app's own Rust
	/// client does, so every client of the same instance meets in one room.
	#[serde(default)]
	pub fields: Vec<String>,
	/// The JSON Schema of the join arguments.
	pub args_schema: Value,
	/// The JSON Schema of a signal: what members send each other.
	pub message_schema: Value,
	/// The JSON Schema of a member's presence state.
	pub presence_schema: Value,
	/// Whether the channel is internal: joinable, just not publicized.
	#[serde(default)]
	pub internal: bool,
	/// Whether the channel is deprecated.
	#[serde(default)]
	pub deprecated: bool,
	/// Grouping tags, from `#[api(tag = "...")]`.
	#[serde(default)]
	pub tags: Vec<String>,
}

/// How a function's request is encoded.
///
/// The variants carry just enough for the generators to build requests; any
/// other content type survives in [`HttpInput::Other`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HttpInput {
	/// Parameters in the query string, as `serde_qs` writes them.
	Query,
	/// A form-urlencoded body, as `serde_qs` writes it.
	Form,
	/// A JSON request body.
	Json,
	/// An encoding the generators do not know how to build.
	Other {
		/// The request content type.
		content_type: String,
	},
}

impl HttpInput {
	/// The request content type for this encoding.
	#[must_use]
	pub fn content_type(&self) -> &str {
		match self {
			Self::Query | Self::Form => "application/x-www-form-urlencoded",
			Self::Json => "application/json",
			Self::Other { content_type } => content_type,
		}
	}

	/// Whether a generated client can build the function's request.
	#[must_use]
	pub fn is_supported(&self) -> bool {
		!matches!(self, Self::Other { .. })
	}
}

/// How a successful response is encoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HttpOutput {
	/// A JSON body.
	Json,
	/// An encoding the generators cannot decode.
	Other {
		/// The response content type.
		content_type: String,
	},
}

impl HttpOutput {
	/// The response content type for this encoding.
	#[must_use]
	pub fn content_type(&self) -> &str {
		match self {
			Self::Json => "application/json",
			Self::Other { content_type } => content_type,
		}
	}

	/// Whether a generated client can read the function's result.
	#[must_use]
	pub fn is_supported(&self) -> bool {
		!matches!(self, Self::Other { .. })
	}
}

/// The whole published RPC: metadata, the functions, and the shared type
/// schemas.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ApiSpec {
	/// A marker plus version, so consumers can reject foreign JSON.
	pub leptoskit_rpc_spec: u32,
	/// The RPC's human name.
	pub title: String,
	/// The RPC's version.
	pub version: String,
	/// A longer description, if the project configured one.
	#[serde(default)]
	pub description: Option<String>,
	/// Base URLs the RPC is served from.
	#[serde(default)]
	pub servers: Vec<String>,
	/// The functions, sorted by name.
	pub functions: Vec<ApiFunction>,
	/// The channels, sorted by name. Absent before version 3.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub channels: Vec<ApiChannel>,
	/// Where the live socket is served, relative to each server URL, such
	/// as `/live`. Absent before version 3, which means the default.
	#[serde(default = "default_live_path")]
	pub live_path: String,
	/// Where the operations mount, relative to each server URL, such as
	/// `/rpc`. Absent before version 4, which means the default. Every
	/// operation's [`path`](ApiFunction::path) begins with it, and a
	/// generated client sends every call there.
	#[serde(default = "default_rpc_path")]
	pub rpc_path: String,
	/// The named JSON Schemas referenced from the functions and channels,
	/// keyed by schema name.
	#[serde(default)]
	pub schemas: IndexMap<String, Value>,
}

// The remote representation constructs ApiSpec without calling its public
// Deserialize implementation again. New fields must be added here too or
// the derived constructor will not compile.
#[derive(Deserialize)]
#[serde(remote = "ApiSpec", deny_unknown_fields)]
struct ApiSpecWire {
	leptoskit_rpc_spec: u32,
	title: String,
	version: String,
	#[serde(default)]
	description: Option<String>,
	#[serde(default)]
	servers: Vec<String>,
	functions: Vec<ApiFunction>,
	#[serde(default)]
	channels: Vec<ApiChannel>,
	#[serde(default = "default_live_path")]
	live_path: String,
	#[serde(default = "default_rpc_path")]
	rpc_path: String,
	#[serde(default)]
	schemas: IndexMap<String, Value>,
}

impl<'de> Deserialize<'de> for ApiSpec {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let value = Value::deserialize(deserializer)?;
		Self::read_value(value).map_err(serde::de::Error::custom)
	}
}

fn default_live_path() -> String {
	DEFAULT_LIVE_PATH.to_owned()
}

fn default_rpc_path() -> String {
	DEFAULT_RPC_PATH.to_owned()
}

impl ApiSpec {
	/// An empty spec with the given title and version, for tests and seeds.
	#[must_use]
	pub fn empty(title: &str, version: &str) -> Self {
		Self {
			leptoskit_rpc_spec: SPEC_VERSION,
			title: title.to_owned(),
			version: version.to_owned(),
			description: None,
			servers: Vec::new(),
			functions: Vec::new(),
			channels: Vec::new(),
			live_path: default_live_path(),
			rpc_path: default_rpc_path(),
			schemas: IndexMap::new(),
		}
	}

	/// Serializes to pretty JSON.
	///
	/// # Errors
	///
	/// Returns an error when serialization fails, which for this plain-data
	/// type cannot happen in practice.
	pub fn to_json(&self) -> Result<String, CodegenError> {
		serde_json::to_string_pretty(self).map_err(CodegenError::Serialize)
	}

	/// Reads a spec written by [`ApiSpec::to_json`].
	///
	/// # Errors
	///
	/// Returns an error when the JSON is malformed, is not a leptoskit
	/// specification, or was written by an incompatible leptoskit version.
	pub fn from_json(json: &str) -> Result<Self, CodegenError> {
		let value: Value = serde_json::from_str(json).map_err(CodegenError::Deserialize)?;
		Self::read_value(value)
	}

	fn read_value(value: Value) -> Result<Self, CodegenError> {
		let found = value
			.get(SPEC_MARKER)
			.and_then(Value::as_u64)
			.ok_or(CodegenError::NotASpec)?;

		if !(u64::from(OLDEST_SPEC_VERSION)..=u64::from(SPEC_VERSION)).contains(&found) {
			return Err(CodegenError::Version {
				found,
				expected: SPEC_VERSION,
			});
		}

		let mut spec = ApiSpecWire::deserialize(value).map_err(CodegenError::Deserialize)?;

		if found < 4 {
			// Earlier servers marked `Option` arguments required, and clients
			// treated every nullable argument as optional.
			for param in spec
				.functions
				.iter_mut()
				.flat_map(|function| &mut function.params)
			{
				param.required &= !schema_is_nullable(&param.schema);
			}
		}

		spec.leptoskit_rpc_spec = SPEC_VERSION;
		Ok(spec)
	}

	/// The spec with internal functions and channels removed and
	/// unreferenced schemas garbage-collected: what gets publicized.
	#[must_use]
	pub fn public(&self) -> Self {
		self.filtered_by(|function| !function.internal, |channel| !channel.internal)
	}

	/// The spec with functions and channels whose name matches an `exclude`
	/// glob removed, alongside the internal ones.
	#[must_use]
	pub fn excluding(&self, exclude: &[String]) -> Self {
		self.published(false, exclude)
	}

	/// The spec a client is generated from: internal functions and channels
	/// only when `include_internal`, and nothing whose name matches an
	/// `exclude` glob.
	#[must_use]
	pub fn published(&self, include_internal: bool, exclude: &[String]) -> Self {
		let excluded = |name: &str| exclude.iter().any(|glob| glob_matches(glob, name));
		self.filtered_by(
			|function| (include_internal || !function.internal) && !excluded(&function.name),
			|channel| (include_internal || !channel.internal) && !excluded(&channel.name),
		)
	}

	/// Builds a copy keeping the functions accepted by `keep`, and every
	/// channel, then drops schemas nothing references anymore.
	#[must_use]
	pub fn filtered(&self, keep: impl Fn(&ApiFunction) -> bool) -> Self {
		self.filtered_by(keep, |_| true)
	}

	/// Builds a copy keeping the functions accepted by `keep` and the
	/// channels accepted by `keep_channel`, then drops schemas nothing
	/// references anymore.
	#[must_use]
	pub fn filtered_by(
		&self,
		keep: impl Fn(&ApiFunction) -> bool,
		keep_channel: impl Fn(&ApiChannel) -> bool,
	) -> Self {
		let mut spec = self.clone();
		spec.functions.retain(keep);
		spec.channels.retain(keep_channel);
		let mut reachable = BTreeSet::new();
		let mut stack: Vec<String> = Vec::new();

		for function in &spec.functions {
			let mut roots = BTreeSet::new();
			collect_refs(&function.output_schema, &mut roots);

			for param in &function.params {
				collect_refs(&param.schema, &mut roots);
			}

			stack.extend(roots);
		}

		for channel in &spec.channels {
			let mut roots = BTreeSet::new();
			collect_refs(&channel.args_schema, &mut roots);
			collect_refs(&channel.message_schema, &mut roots);
			collect_refs(&channel.presence_schema, &mut roots);
			stack.extend(roots);
		}

		while let Some(name) = stack.pop() {
			if !reachable.insert(name.clone()) {
				continue;
			}

			if let Some(schema) = self.schemas.get(&name) {
				let mut nested = BTreeSet::new();
				collect_refs(schema, &mut nested);
				stack.extend(nested);
			}
		}

		spec.schemas.retain(|name, _| reachable.contains(name));
		spec
	}

	/// The schema a `$ref` to `name` resolves to, if present.
	#[must_use]
	pub fn schema(&self, name: &str) -> Option<&Value> {
		self.schemas.get(name)
	}

	/// An object schema whose properties are the given function's parameters:
	/// exactly the shape the request body or query string carries.
	#[must_use]
	pub fn params_object_schema(function: &ApiFunction) -> Value {
		let properties: Map<String, Value> = function
			.params
			.iter()
			.map(|param| {
				let mut schema = param.schema.clone();
				if !param.docs.is_empty()
					&& let Some(object) = schema.as_object_mut()
				{
					object.insert("description".to_owned(), Value::String(param.docs.clone()));
				}
				(param.name.clone(), schema)
			})
			.collect();
		let required: Vec<Value> = function
			.params
			.iter()
			.filter(|param| param.is_required())
			.map(|param| Value::String(param.name.clone()))
			.collect();
		let mut object = Map::new();
		object.insert("type".to_owned(), Value::String("object".to_owned()));
		object.insert("properties".to_owned(), Value::Object(properties));

		if !required.is_empty() {
			object.insert("required".to_owned(), Value::Array(required));
		}

		Value::Object(object)
	}
}

/// Whether a schema admits `null`.
#[must_use]
pub fn schema_is_nullable(schema: &Value) -> bool {
	let Some(object) = schema.as_object() else {
		return false;
	};

	let typed_null = match object.get("type") {
		Some(Value::String(kind)) => kind == "null",
		Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind == "null"),
		_ => false,
	};

	if typed_null {
		return true;
	}

	if let Some(Value::Array(variants)) = object.get("anyOf") {
		return variants.iter().any(is_null_schema);
	}

	if let Some(Value::Array(variants)) = object.get("oneOf") {
		return variants.iter().any(is_null_schema);
	}

	false
}

fn is_null_schema(schema: &Value) -> bool {
	matches!(schema, Value::Object(map)
		if map.get("type") == Some(&Value::String("null".to_owned())))
}

/// Collects every schema name a schema references.
fn collect_refs(schema: &Value, refs: &mut BTreeSet<String>) {
	visit_schema(schema, &mut |schema| {
		if let Some(reference) = schema.get("$ref").and_then(Value::as_str)
			&& let Some(name) = ref_name(reference)
		{
			// A reference may address a field within a named definition.
			let name = name.split('/').next().unwrap_or(name);
			refs.insert(name.replace("~1", "/").replace("~0", "~"));
		}
	});
}

/// Visits schema positions only: examples, defaults and enum values are
/// application data even when they contain a key named `$ref`.
pub(crate) fn visit_schema(schema: &Value, visit: &mut impl FnMut(&Value)) {
	visit(schema);
	let Some(object) = schema.as_object() else {
		return;
	};
	for key in [
		"additionalProperties",
		"contains",
		"propertyNames",
		"not",
		"if",
		"then",
		"else",
		"unevaluatedProperties",
		"unevaluatedItems",
		"additionalItems",
		"contentSchema",
	] {
		if let Some(nested) = object.get(key) {
			visit_schema(nested, visit);
		}
	}
	// Older tuple schemas use an array under items; current ones use
	// prefixItems.
	if let Some(items) = object.get("items") {
		if let Some(items) = items.as_array() {
			for item in items {
				visit_schema(item, visit);
			}
		} else {
			visit_schema(items, visit);
		}
	}

	for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
		if let Some(variants) = object.get(key).and_then(Value::as_array) {
			for variant in variants {
				visit_schema(variant, visit);
			}
		}
	}
	for key in [
		"properties",
		"patternProperties",
		"dependentSchemas",
		"$defs",
		"definitions",
	] {
		if let Some(properties) = object.get(key).and_then(Value::as_object) {
			for property in properties.values() {
				visit_schema(property, visit);
			}
		}
	}

	if let Some(dependencies) = object.get("dependencies").and_then(Value::as_object) {
		for dependency in dependencies
			.values()
			.filter(|value| value.is_object() || value.is_boolean())
		{
			visit_schema(dependency, visit);
		}
	}
}
/// The schema name in a `$ref` pointing at the components, if it is one.
pub(crate) fn ref_name(reference: &str) -> Option<&str> {
	for prefix in ["/components/schemas/", "/$defs/"] {
		if let Some(name) = reference.strip_prefix(&format!("#{prefix}")) {
			return Some(name);
		}
	}

	None
}

/// Shell-style glob matching with `*` and `?`, as `rpc.exclude` uses it.
#[must_use]
pub fn glob_matches(pattern: &str, text: &str) -> bool {
	fn inner(pattern: &[char], text: &[char]) -> bool {
		match (pattern.first(), text.first()) {
			(None, None) => true,
			(Some('*'), _) => {
				inner(&pattern[1..], text) || (!text.is_empty() && inner(pattern, &text[1..]))
			}
			(Some('?'), Some(_)) => inner(&pattern[1..], &text[1..]),
			(Some(&expected), Some(&found)) => {
				expected == found && inner(&pattern[1..], &text[1..])
			}
			_ => false,
		}
	}
	let pattern: Vec<char> = pattern.chars().collect();
	let text: Vec<char> = text.chars().collect();
	inner(&pattern, &text)
}

/// Failures while reading a specification.
#[derive(Debug, thiserror::Error)]
pub enum CodegenError {
	/// An opt-in command cannot be exported safely or unambiguously.
	#[error("invalid app CLI operation `{operation}`: {reason}")]
	AppCli {
		/// RPC name.
		operation: String,
		/// Why selection failed.
		reason: String,
	},
	/// The spec could not be serialized.
	#[error("could not serialize the RPC specification")]
	Serialize(#[source] serde_json::Error),
	/// The spec could not be parsed.
	#[error("could not parse the RPC specification: {0}")]
	Deserialize(serde_json::Error),
	/// The JSON carries no `leptoskit_rpc_spec` marker.
	#[error(
		"this JSON is not a leptoskit RPC specification; export one with `leptoskit rpc spec` or \
		 `leptoskit_rpc::spec::export_if_requested`"
	)]
	NotASpec,
	/// The spec was written by an incompatible leptoskit version.
	#[error(
		"the RPC specification is version {found}, but this tool reads version {expected}; \
		 regenerate the spec with a matching leptoskit"
	)]
	Version {
		/// The version found in the file.
		found: u64,
		/// The version this tool understands.
		expected: u32,
	},
	/// An unknown generator target was requested.
	#[error(
		"unknown target `{0}`; expected one of typescript, python, go, rust, dart, cli, openapi"
	)]
	UnknownTarget(String),
	/// An unknown scaffold mode was requested.
	#[error("unknown scaffold mode `{0}`; expected create, full, or files")]
	UnknownScaffold(String),
}

#[cfg(test)]
mod tests {
	use super::*;

	fn function(name: &str, refs: &[&str], internal: bool) -> ApiFunction {
		let schema_of = |reference: &str| serde_json::json!({ "$ref": format!("#/components/schemas/{reference}") });
		let struct_name = name
			.split('_')
			.map(|word| {
				let mut characters = word.chars();
				match characters.next() {
					Some(first) => first.to_ascii_uppercase().to_string() + characters.as_str(),
					None => String::new(),
				}
			})
			.collect::<String>();
		ApiFunction {
			kind: ApiKind::Call,
			name: name.to_owned(),
			module_path: "app".to_owned(),
			struct_name,
			docs: String::new(),
			path: format!("/api/{name}"),
			method: "GET".to_owned(),
			input: HttpInput::Query,
			output: HttpOutput::Json,
			error_content_type: "text/plain".to_owned(),
			params: refs
				.iter()
				.enumerate()
				.map(|(index, reference)| ApiParam {
					name: format!("arg{index}"),
					docs: String::new(),
					schema: schema_of(reference),
					required: true,
				})
				.collect(),
			output_schema: schema_of("Todo"),
			internal,
			deprecated: false,
			tags: Vec::new(),
			scopes: Vec::new(),
			agent: None,
		}
	}

	#[test]
	fn public_filters_internals_and_collects_schema_garbage() {
		let mut spec = ApiSpec::empty("demo", "0.1.0");
		spec.functions = vec![
			function("list_todos", &["Filter"], false),
			function("purge_cache", &["Cache"], true),
		];
		spec.schemas.insert(
			"Filter".to_owned(),
			serde_json::json!({ "type": "object", "properties": { "todo": { "$ref": "#/components/schemas/Todo" } } }),
		);
		spec.schemas
			.insert("Cache".to_owned(), serde_json::json!({ "type": "string" }));
		spec.schemas
			.insert("Unused".to_owned(), serde_json::json!({ "type": "string" }));
		spec.schemas
			.insert("Todo".to_owned(), serde_json::json!({ "type": "string" }));

		let public = spec.public();
		assert!(public.functions.iter().all(|f| !f.internal));
		let mut names: Vec<&String> = public.schemas.keys().collect();
		names.sort_unstable();
		assert_eq!(names, ["Filter", "Todo"]);
	}

	#[test]
	fn excluding_drops_globbed_names() {
		let mut spec = ApiSpec::empty("demo", "0.1.0");
		spec.functions = vec![
			function("debug_all", &[], false),
			function("debug_cache", &[], false),
			function("list_todos", &[], false),
		];
		let filtered = spec.excluding(&["debug_*".to_owned()]);
		let names: Vec<&str> = filtered.functions.iter().map(|f| f.name.as_str()).collect();
		assert_eq!(names, ["list_todos"]);
	}

	#[test]
	fn globs_match_stars_and_question_marks() {
		assert!(glob_matches("*", "anything"));
		assert!(glob_matches("debug_*", "debug_cache"));
		assert!(!glob_matches("debug_*", "list_todos"));
		assert!(glob_matches("get_?ser", "get_user"));
		assert!(!glob_matches("get_?ser", "get_users"));
	}

	#[test]
	fn round_trips_through_json() {
		let mut spec = ApiSpec::empty("demo", "1.2.3");
		spec.functions = vec![function("list_todos", &["Filter"], false)];
		let json = spec.to_json().expect("serialize");
		let back = ApiSpec::from_json(&json).expect("parse");
		assert_eq!(spec, back);
	}

	#[test]
	fn version_three_nullable_arguments_stay_optional() {
		let mut list = function("list", &[], false);
		list.params = vec![ApiParam {
			name: "limit".to_owned(),
			docs: String::new(),
			schema: serde_json::json!({ "type": ["integer", "null"] }),
			required: true,
		}];
		let mut spec = ApiSpec::empty("demo", "1.2.3");
		spec.functions = vec![list];
		let mut json: Value =
			serde_json::from_str(&spec.to_json().expect("serialize")).expect("json");

		let current = ApiSpec::from_json(&json.to_string()).expect("current");
		assert!(current.functions[0].params[0].is_required());

		json[SPEC_MARKER] = Value::from(3);
		let migrated = ApiSpec::from_json(&json.to_string()).expect("version 3 still reads");
		assert!(
			!migrated.functions[0].params[0].is_required(),
			"an older server's `Option` argument may be omitted"
		);
	}

	#[test]
	fn serde_and_json_readers_share_version_validation_and_migration() {
		let mut list = function("list", &[], false);
		list.params = vec![ApiParam {
			name: "limit".to_owned(),
			docs: String::new(),
			schema: serde_json::json!({ "type": ["integer", "null"] }),
			required: true,
		}];
		let mut spec = ApiSpec::empty("demo", "1.2.3");
		spec.functions = vec![list];
		let mut document = serde_json::to_value(spec).expect("spec JSON");

		for version in OLDEST_SPEC_VERSION..=SPEC_VERSION {
			document[SPEC_MARKER] = Value::from(version);
			let json = document.to_string();
			let expected = ApiSpec::from_json(&json).expect("supported version");

			assert_eq!(expected.leptoskit_rpc_spec, SPEC_VERSION);
			assert_eq!(expected.functions[0].params[0].required, version >= 4);
			assert_eq!(expected.rpc_path, DEFAULT_RPC_PATH);
			assert_eq!(serde_json::from_str::<ApiSpec>(&json).unwrap(), expected);
			assert_eq!(
				serde_json::from_value::<ApiSpec>(document.clone()).unwrap(),
				expected
			);
		}

		for version in [0, 99, u64::MAX] {
			document[SPEC_MARKER] = Value::from(version);
			assert!(
				matches!(ApiSpec::from_json(&document.to_string()), Err(CodegenError::Version { found, .. }) if found == version)
			);
			assert!(serde_json::from_str::<ApiSpec>(&document.to_string()).is_err());
			assert!(serde_json::from_value::<ApiSpec>(document.clone()).is_err());
		}
	}

	#[test]
	fn serde_keeps_schema_validation_and_legacy_defaults() {
		let mut document = serde_json::json!({
			"leptoskit_rpc_spec": 1,
			"title": "demo",
			"version": "1.2.3",
			"functions": [],
		});
		let legacy: ApiSpec = serde_json::from_value(document.clone()).unwrap();
		assert_eq!(legacy.leptoskit_rpc_spec, SPEC_VERSION);
		assert_eq!(legacy.live_path, DEFAULT_LIVE_PATH);
		assert_eq!(legacy.rpc_path, DEFAULT_RPC_PATH);
		assert_eq!(legacy.channels, []);
		document["unknown"] = Value::Bool(true);
		assert!(serde_json::from_value::<ApiSpec>(document.clone()).is_err());

		document.as_object_mut().unwrap().remove("unknown");
		document["functions"] = Value::Bool(false);
		assert!(matches!(
			ApiSpec::from_json(&document.to_string()),
			Err(CodegenError::Deserialize(_))
		));
		assert!(serde_json::from_value::<ApiSpec>(document).is_err());
		for foreign in [
			serde_json::json!({}),
			serde_json::json!({"leptoskit_rpc_spec": "4"}),
		] {
			assert!(matches!(
				ApiSpec::from_json(&foreign.to_string()),
				Err(CodegenError::NotASpec)
			));
			assert!(serde_json::from_value::<ApiSpec>(foreign).is_err());
		}
	}

	#[test]
	fn a_version_three_spec_reads_with_the_default_rpc_path() {
		let mut spec = ApiSpec::empty("demo", "1.2.3");
		spec.rpc_path = "/gateway".to_owned();
		let mut json: Value =
			serde_json::from_str(&spec.to_json().expect("serialize")).expect("json");
		json[SPEC_MARKER] = Value::from(3);
		json.as_object_mut()
			.expect("object")
			.remove("rpc_path")
			.expect("the field version 4 added");

		let back = ApiSpec::from_json(&json.to_string()).expect("version 3 still reads");
		assert_eq!(back.rpc_path, DEFAULT_RPC_PATH);
		assert_eq!(back.live_path, DEFAULT_LIVE_PATH);
	}

	#[test]
	fn reads_version_one_as_calls() {
		let mut spec = ApiSpec::empty("demo", "1.2.3");
		let mut query = function("search", &[], false);
		query.kind = ApiKind::Query;
		spec.functions = vec![function("list_todos", &[], false), query];
		let mut json: Value =
			serde_json::from_str(&spec.to_json().expect("serialize")).expect("json");
		assert_eq!(json["functions"][1]["kind"], "query");
		json[SPEC_MARKER] = Value::from(1);

		for function in json["functions"].as_array_mut().expect("functions") {
			function.as_object_mut().expect("function").remove("kind");
		}

		let back = ApiSpec::from_json(&json.to_string()).expect("version 1 still reads");
		assert_eq!(back.leptoskit_rpc_spec, SPEC_VERSION);
		assert!(
			back.functions
				.iter()
				.all(|function| function.kind == ApiKind::Call)
		);
		assert_eq!(ApiKind::Mutation.as_str(), "mutation");
		assert_eq!(ApiKind::Action.as_str(), "action");
		assert!(!ApiKind::Action.is_idempotent_with_key());
		assert_eq!(ApiKind::Stream.as_str(), "stream");
		assert!(!ApiKind::Stream.is_callable_over_http());

		assert!(ApiKind::Query.is_callable_over_http());
		assert!(ApiKind::Mutation.is_idempotent_with_key());
		assert!(!ApiKind::Query.is_idempotent_with_key());
	}

	#[test]
	fn rejects_foreign_or_newer_json() {
		let error = ApiSpec::from_json("{}").expect_err("missing marker");
		assert!(matches!(error, CodegenError::NotASpec));
		let error =
			ApiSpec::from_json(&serde_json::json!({ "leptoskit_rpc_spec": 99 }).to_string())
				.expect_err("newer version");
		assert!(matches!(error, CodegenError::Version { found: 99, .. }));
		let error = ApiSpec::from_json("not json").expect_err("malformed");
		assert!(matches!(error, CodegenError::Deserialize(_)));
	}

	#[test]
	fn encodings_report_content_types_and_support() {
		assert_eq!(
			HttpInput::Query.content_type(),
			"application/x-www-form-urlencoded"
		);
		assert_eq!(
			HttpInput::Form.content_type(),
			"application/x-www-form-urlencoded"
		);
		assert_eq!(HttpInput::Json.content_type(), "application/json");
		let other = HttpInput::Other {
			content_type: "application/cbor".to_owned(),
		};
		assert_eq!(other.content_type(), "application/cbor");
		assert!(!other.is_supported() && HttpInput::Form.is_supported());
		assert_eq!(HttpOutput::Json.content_type(), "application/json");
		let other = HttpOutput::Other {
			content_type: "application/msgpack".to_owned(),
		};

		assert_eq!(other.content_type(), "application/msgpack");
		assert!(!other.is_supported() && HttpOutput::Json.is_supported());
	}

	#[test]
	fn nullability_is_detected_in_every_spelling() {
		assert!(schema_is_nullable(&serde_json::json!({ "type": "null" })));
		assert!(schema_is_nullable(
			&serde_json::json!({ "type": ["string", "null"] })
		));
		assert!(schema_is_nullable(
			&serde_json::json!({ "anyOf": [{ "type": "string" }, { "type": "null" }] })
		));
		assert!(schema_is_nullable(
			&serde_json::json!({ "oneOf": [{ "type": "null" }, { "type": "string" }] })
		));
		assert!(!schema_is_nullable(
			&serde_json::json!({ "oneOf": [{ "type": "integer" }, { "type": "string" }] })
		));
		assert!(!schema_is_nullable(
			&serde_json::json!({ "type": "string" })
		));
		assert!(!schema_is_nullable(&serde_json::json!(true)));
	}

	#[test]
	fn requiredness_is_independent_of_nullability() {
		let optional = ApiParam {
			name: "limit".to_owned(),
			docs: "How many.".to_owned(),
			schema: serde_json::json!({ "type": ["integer", "null"] }),
			required: true,
		};
		assert!(optional.is_required());
		let defaulted = ApiParam {
			name: "tags".to_owned(),
			docs: String::new(),
			schema: serde_json::json!({ "type": "array", "items": { "type": "string" } }),
			required: false,
		};
		assert!(!defaulted.is_required());
		let mut list = function("list", &[], false);
		list.params = vec![optional, defaulted];
		let object = ApiSpec::params_object_schema(&list);
		assert_eq!(object["required"], serde_json::json!(["limit"]));
		assert_eq!(
			object["properties"]["limit"]["description"],
			serde_json::json!("How many.")
		);
	}

	#[test]
	fn garbage_collection_follows_every_reference_keyword() {
		let reference =
			|name: &str| serde_json::json!({ "$ref": format!("#/components/schemas/{name}") });
		let mut spec = ApiSpec::empty("demo", "0.1.0");
		let mut root = function("root", &[], false);
		root.output_schema = serde_json::json!({ "allOf": [reference("ViaAllOf")] });
		spec.functions = vec![root];
		spec.schemas.insert(
			"ViaAllOf".to_owned(),
			serde_json::json!({ "items": reference("ViaItems") }),
		);
		spec.schemas.insert(
			"ViaItems".to_owned(),
			serde_json::json!({ "additionalProperties": reference("ViaMap") }),
		);
		spec.schemas.insert(
			"ViaMap".to_owned(),
			serde_json::json!({ "prefixItems": [reference("ViaTuple")] }),
		);
		spec.schemas.insert(
			"ViaTuple".to_owned(),
			serde_json::json!({ "properties": { "p": reference("ViaProperty") } }),
		);
		spec.schemas.insert(
			"ViaProperty".to_owned(),
			serde_json::json!({ "$ref": "#/$defs/ViaDefs" }),
		);
		spec.schemas.insert(
			"ViaDefs".to_owned(),
			serde_json::json!({ "type": "string" }),
		);

		spec.schemas
			.insert("Orphan".to_owned(), serde_json::json!({ "type": "string" }));
		let public = spec.public();
		let mut kept: Vec<&String> = public.schemas.keys().collect();
		kept.sort_unstable();
		assert_eq!(
			kept,
			[
				"ViaAllOf",
				"ViaDefs",
				"ViaItems",
				"ViaMap",
				"ViaProperty",
				"ViaTuple"
			]
		);
	}

	#[test]
	fn errors_explain_themselves() {
		assert!(
			CodegenError::NotASpec
				.to_string()
				.contains("leptoskit rpc spec")
		);
		assert!(
			CodegenError::UnknownTarget("x".to_owned())
				.to_string()
				.contains("typescript, python, go, rust, dart, cli, openapi")
		);
		assert!(
			CodegenError::UnknownScaffold("x".to_owned())
				.to_string()
				.contains("create, full, or files")
		);
		assert!(
			CodegenError::Version {
				found: 2,
				expected: 1
			}
			.to_string()
			.contains("version 2")
		);
	}
}
