//! Resolve command paths, flags and examples once for clap, dispatch and discovery.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Context, Scope, argument_names, flag, kebab, rust_string, type_name};
use crate::schema::{Shape, analyze};
use crate::spec::{ApiFunction, ApiKind, ApiParam, ApiSpec};

pub(super) struct Operation<'a> {
	pub function: &'a ApiFunction,
	pub group: Option<&'a str>,
	pub variant: String,
	pub name: String,
	pub arguments: Vec<Argument<'a>>,
	pub example: String,
	pub warning: &'static str,
	pub approval: bool,
}

pub(super) struct Argument<'a> {
	pub param: &'a ApiParam,
	pub ident: String,
	pub hint: String,
	pub ty: String,
}

impl<'a> Operation<'a> {
	/// Resolve names once so help, discovery and dispatch agree even when an RPC shadows a flag.
	pub fn new(
		context: &Context<'a>,
		function: &'a ApiFunction,
		app: bool,
		signed: bool,
		names: &mut Scope,
		variants: &mut Scope,
		types: &mut crate::rust::RustTypes,
	) -> Self {
		let (group, name) = if let Some(agent) = function.agent.as_ref().filter(|_| app) {
			(agent.group.as_deref(), agent.verb.clone())
		} else {
			(None, names.bind(&kebab(&function.name)))
		};

		let variant = variants.bind(&format!("Rpc{}", type_name(&function.name)));
		let approval = super::requires_approval(context, function);
		let arguments: Vec<_> = function
			.params
			.iter()
			.zip(argument_names(function, signed, approval))
			.map(|(param, ident)| Argument {
				param,
				ident,
				hint: hint(context.spec, &param.schema),
				ty: crate::rust::param_type(context, function, param, types),
			})
			.collect();
		let mut example = format!("{} ", context.options.package_name);

		if let Some(group) = group {
			example.push_str(group);
			example.push(' ');
		}

		example.push_str(&name);

		for arg in arguments.iter().filter(|arg| arg.param.required) {
			let value = sample(context.spec, &arg.param.schema, 0, &mut 128);

			let text = match &value {
				Value::String(s) if !s.starts_with('"') && !s.chars().any(char::is_control) => {
					s.clone()
				}

				_ => value.to_string(),
			};

			example.push_str(&format!(
				" --{}='{}'",
				flag(&arg.ident),
				text.replace('\'', "'\\''")
			));
		}

		let warning = if approval {
			"Warning: this write needs browser approval. Review the request before retrying once with --approval <ID> and unchanged arguments. Keep any idempotency key."
		} else if function
			.agent
			.as_ref()
			.is_some_and(|a| a.confirm.is_some() || a.effect == crate::AgentEffect::Destructive)
		{
			"Warning: this operation requires verified MCP approval. Direct calls cannot approve it."
		} else {
			match function.kind {
				ApiKind::Mutation => {
					"Warning: changes server data. Reuse an idempotency key only for the same call."
				}
				ApiKind::Action => {
					"Warning: may have external effects. Do not retry automatically."
				}
				ApiKind::Query => "",
				_ => "Warning: effects unspecified. Check before running.",
			}
		};

		Self {
			function,
			group,
			variant,
			name,
			arguments,
			example,
			warning,
			approval,
		}
	}

	pub fn path(&self) -> Vec<&str> {
		self.group.into_iter().chain([self.name.as_str()]).collect()
	}

	/// Clap needs the same required fields for flags and JSON, but only one input source at a time.
	pub fn declaration(&self) -> String {
		let function = self.function;
		let permissions = if function.scopes.is_empty() {
			"No OAuth scopes declared. Server access rules still apply.".to_owned()
		} else {
			function.scopes.join(" ")
		};

		let mut details = format!("Permissions: {permissions}\nExample: {}", self.example);

		if !self.warning.is_empty() {
			details.push_str(&format!("\n{}", self.warning));
		}

		if function.deprecated {
			details.push_str("\nDeprecated.");
		}

		let mut out = format!(
			"\t#[command(name = {})]\n\t#[command(about = {}, after_help = {})]\n\t{} {{\n",
			rust_string(&self.name),
			rust_string(if function.docs.is_empty() {
				"Call the RPC."
			} else {
				&function.docs
			}),
			rust_string(&details),
			self.variant,
		);

		for arg in &self.arguments {
			let param = arg.param;

			let ty = &arg.ty;
			let (required, rule) = if param.required {
				("required", ", required_unless_present = \"input_json\"")
			} else {
				("optional", "")
			};

			let help = format!("{} [{required}]", param.docs.trim());
			out.push_str(&format!(
				"\t\t#[arg(long = {}, help = {}, value_name = {}, conflicts_with = \"input_json\"{rule})]\n\t\t{}: Option<Json<{ty}>>,\n",
				rust_string(&flag(&arg.ident)), rust_string(help.trim()), rust_string(&arg.hint), arg.ident,
			));
		}

		out.push_str("\t\t/// Read a JSON object of wire arguments from @file or - (stdin), instead of argument flags.\n\t\t#[arg(long, value_name = \"@FILE|-\")]\n\t\tinput_json: Option<String>,\n");

		if function.kind == ApiKind::Query {
			out.push_str("\t\t/// Watch changes as newline-delimited JSON until interrupted.\n\t\t#[arg(long)]\n\t\twatch: bool,\n");
		}

		if function.kind.is_idempotent_with_key() {
			out.push_str("\t\t/// Use the same key to retry this exact mutation once the response is lost.\n\t\t#[arg(long)]\n\t\tidempotency_key: Option<String>,\n");
		}

		if self.approval {
			out.push_str("\t\t/// Resume this exact write once after the account owner approves it in a browser.\n\t\t#[arg(long, value_name = \"ID\")]\n\t\tapproval: Option<String>,\n");
		}

		out.push_str("\t},\n");
		out
	}

	pub fn metadata(&self) -> Value {
		let f = self.function;
		let properties: BTreeMap<_, _> = f
			.params
			.iter()
			.map(|p| {
				let mut schema = p.schema.clone();
				if !p.docs.is_empty() && schema.is_object() {
					schema["description"] = json!(p.docs);
				}

				(&p.name, schema)
			})
			.collect();
		let required: Vec<_> = f
			.params
			.iter()
			.filter(|p| p.required)
			.map(|p| &p.name)
			.collect();
		let flags: BTreeMap<_, _> = self
			.arguments
			.iter()
			.map(|a| (&a.param.name, format!("--{}", flag(&a.ident))))
			.collect();

		let risk = match &f.agent {
			Some(agent) => json!(agent.effect),
			None => json!(match f.kind {
				ApiKind::Query => "read",
				ApiKind::Mutation | ApiKind::Action => "write",
				_ => "unknown",
			}),
		};

		let mut metadata = json!({
			"id": f.name, "path": self.path(), "description": f.docs, "kind": f.kind,
			"risk": risk, "scopes": f.scopes, "deprecated": f.deprecated, "flags": flags,
			"examples": [self.example], "warning": self.warning,
			"input_schema": {"type":"object", "properties":properties, "required":required, "additionalProperties":false},
			"output_schema": f.output_schema,
		});

		if self.approval {
			metadata["approval"] = json!({"required": true, "method": "browser", "resume_flag": "--approval", "exit_code": 7});
		}

		metadata
	}
}

/// Keep value names safe because shell completions can insert them directly into scripts.
fn hint(spec: &ApiSpec, schema: &Value) -> String {
	let analysis = analyze(schema);

	let mut name = match analysis.shape {
		Shape::Ref(name) => {
			if let Some(target) = spec.schemas.get(name)
				&& let Shape::String {
					values: Some(values),
					..
				} = analyze(target).shape
			{
				values.join("|")
			} else {
				name.to_owned()
			}
		}
		Shape::String {
			values: Some(values),
			..
		} => values.join("|"),
		Shape::String { .. } => "string".to_owned(),
		Shape::Integer { .. } => "integer".to_owned(),
		Shape::Number { .. } => "number".to_owned(),
		Shape::Boolean => "true|false".to_owned(),
		Shape::Array { .. } | Shape::Tuple(_) => "JSON array".to_owned(),
		Shape::Object(_) | Shape::Map { .. } => "JSON object".to_owned(),
		_ => "JSON".to_owned(),
	};

	if name.is_empty()
		|| !name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b" |_-.".contains(&b))
	{
		"JSON".clone_into(&mut name);
	}

	if analysis.nullable {
		name.push_str("|null");
	}

	name
}

/// Bound both depth and total expansion because remote schemas can be recursive or very wide.
fn sample(spec: &ApiSpec, schema: &Value, depth: usize, remaining: &mut usize) -> Value {
	if depth >= 8 || *remaining == 0 {
		return Value::Null;
	}
	*remaining -= 1;

	if let Some(value) = schema.get("const").or_else(|| schema["examples"].get(0)) {
		return value.clone();
	}

	let mut nested = |value| sample(spec, value, depth + 1, remaining);

	match analyze(schema).shape {
		Shape::Ref(name) => spec.schemas.get(name).map_or(Value::Null, nested),
		Shape::Boolean => json!(true),
		Shape::Integer { .. } | Shape::Number { .. } => {
			schema.get("minimum").cloned().unwrap_or(json!(1))
		}
		Shape::String { values, .. } => {
			json!(values.and_then(|v| v.first().copied()).unwrap_or("example"))
		}
		Shape::Object(object) => {
			let mut value = json!({});
			for (key, property) in &object.properties {
				if object.is_required(key) {
					value[*key] = nested(property);
				}
			}

			value
		}
		Shape::Map { .. } => json!({}),
		Shape::Array { .. } => json!([]),
		Shape::Tuple(items) => Value::Array(items.into_iter().map(nested).collect()),
		Shape::Union(items) => items.first().map_or(Value::Null, |v| nested(v)),
		Shape::Any | Shape::Null => Value::Null,
	}
}
