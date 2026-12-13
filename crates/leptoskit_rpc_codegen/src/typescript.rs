//! The TypeScript client: one dependency-free module over `fetch`.
//!
//! Everything lands in a single `index.ts` so the package works unchanged
//! under Deno, Bun, Node with a TypeScript loader, or a bundler — there are no
//! relative imports whose extension rules differ between them. Types are
//! structural translations of the JSON Schemas; requests are encoded exactly
//! as leptos's `serde_qs` and JSON codecs expect, and error bodies are parsed
//! into a `FnError` classified like `leptoskit_rpc::FnError`.

// Generators build source text; the allocation `write!` would save is noise here.
#![allow(clippy::format_push_string)]

use std::collections::HashMap;

use serde_json::Value;

use crate::generate::Context;
use crate::generate::Generated;
use crate::generate::GeneratedFile;
use crate::naming::Scope;
use crate::naming::TS_RESERVED_METHODS;
use crate::naming::TS_RESERVED_TYPES;
use crate::naming::component_names;
use crate::naming::ts_method;
use crate::naming::ts_property_key;
use crate::naming::ts_string;
use crate::schema::ObjectShape;
use crate::schema::Shape;
use crate::schema::analyze;
use crate::schema::description;
use crate::schema::has_default;
use crate::spec::ApiFunction;
use crate::spec::ApiKind;
use crate::spec::HttpInput;

pub(crate) fn generate(context: &Context<'_>) -> Generated {
	let names = component_names(context.spec, &mut Scope::new(TS_RESERVED_TYPES));
	let (methods, channels) = member_names(context);
	let mut index = context.banner("//");
	index.push_str(LIVE_IMPORTS);

	if context.options.wire {
		index.push_str(WIRE_IMPORTS);
	}

	index.push_str(&types_section(context, &names));
	index.push_str(&runtime(context.options.wire, context.options.default_wire));

	index.push_str(&client_section(context, &names, &methods, &channels));
	let mut live = context.banner("//");

	live.push_str(include_str!("templates/live.ts"));
	let mut files = vec![
		GeneratedFile::code("index.ts", index),
		GeneratedFile::code("live.ts", live),
	];

	if context.options.wire {
		let mut wire = context.banner("//");
		wire.push_str(include_str!("templates/wire.ts"));
		files.push(GeneratedFile::code("wire.ts", wire));
	}

	files.extend([
		GeneratedFile::scaffold("package.json", package_json(context)),
		GeneratedFile::scaffold(
			"tsconfig.json",
			if context.options.wire {
				TSCONFIG_WIRE
			} else {
				TSCONFIG
			}
			.to_owned(),
		),
		GeneratedFile::scaffold("README.md", readme(context, &methods, &channels)),
	]);
	Generated { files }
}

/// The member name of every callable function and then every channel, in
/// order, clear of `BaseClient`'s members and of each other.
fn member_names(context: &Context<'_>) -> (Vec<String>, Vec<String>) {
	let mut scope = Scope::new(TS_RESERVED_METHODS);
	let methods = context
		.functions()
		.map(|function| scope.bind(&ts_method(&function.name)))
		.collect();
	let channels = context
		.spec
		.channels
		.iter()
		.map(|channel| scope.bind(&ts_method(&channel.name)))
		.collect();
	(methods, channels)
}

/// What `index.ts` takes from the live runtime next to it, and hands on.
const LIVE_IMPORTS: &str = "import { channelKey, LiveConnection, liveUrl } from \
                            \"./live.ts\";\nimport type { ChannelHandle, JoinOptions, LiveError, \
                            LiveOptions, Unsubscribe } from \"./live.ts\";\n\nexport * from \
                            \"./live.ts\";\n\n";

/// What `index.ts` takes from `wire.ts` when LKW wire support is enabled.
const WIRE_IMPORTS: &str = "import { WIRE_CONTENT_TYPE, decodeWire, encodeWire, wireAcceptHeader } \
                            from \"./wire.ts\";\nimport type { WireTransport } from \
                            \"./wire.ts\";\n\nexport * from \"./wire.ts\";\n\n";

/// `export interface`/`export type` for every component schema, under the
/// names in `names`.
fn types_section(context: &Context<'_>, names: &HashMap<String, String>) -> String {
	let mut out = String::new();

	for (name, schema) in &context.spec.schemas {
		let ts_name = &names[name];
		push_jsdoc(&mut out, description(schema), "");
		let analyzed = analyze(schema);

		match (&analyzed.shape, analyzed.nullable) {
			(Shape::Object(object), false) if !object.properties.is_empty() => {
				out.push_str(&format!("export interface {ts_name} {{\n"));
				for (property, property_schema) in &object.properties {
					push_jsdoc(&mut out, description(property_schema), "\t");
					let optional = !object.is_required(property) || has_default(property_schema);
					out.push_str(&format!(
						"\t{}{}: {};\n",
						ts_property_key(property),
						if optional { "?" } else { "" },
						render(property_schema, names)
					));
				}

				out.push_str("}\n\n");
			}

			_ => {
				out.push_str(&format!(
					"export type {ts_name} = {};\n\n",
					render(schema, names)
				));
			}
		}
	}

	out
}

/// A TypeScript type expression for a schema, naming components as `names`
/// does. References to schemas the spec does not carry render as `unknown`
/// rather than as a name nothing defines.
fn render(schema: &Value, names: &HashMap<String, String>) -> String {
	let analyzed = analyze(schema);

	let base = match analyzed.shape {
		Shape::Ref(name) => names
			.get(name)
			.cloned()
			.unwrap_or_else(|| "unknown".to_owned()),
		Shape::Any => "unknown".to_owned(),
		Shape::Null => "null".to_owned(),
		Shape::Boolean => "boolean".to_owned(),
		Shape::Integer { .. } | Shape::Number { .. } => "number".to_owned(),
		Shape::String {
			values: Some(values),
			..
		} => values
			.iter()
			.map(|value| ts_string(value))
			.collect::<Vec<_>>()
			.join(" | "),
		Shape::String {
			constant: Some(constant),
			..
		} => ts_string(constant),
		Shape::String { .. } => "string".to_owned(),
		Shape::Array { items } => render_array(items, names),
		Shape::Tuple(items) => render_tuple(&items, names),
		Shape::Object(object) => render_object(&object, names),
		Shape::Map { values } => render_map(values, names),
		Shape::Union(variants) => render_union(&variants, names),
	};

	if analyzed.nullable && base != "null" {
		format!("{base} | null")
	} else {
		base
	}
}

/// An array's type, in parentheses when its item type holds a space.
fn render_array(items: Option<&Value>, names: &HashMap<String, String>) -> String {
	let inner = items.map_or_else(|| "unknown".to_owned(), |items| render(items, names));

	if inner.contains(' ') {
		format!("({inner})[]")
	} else {
		format!("{inner}[]")
	}
}

/// A fixed-length tuple's type.
fn render_tuple(items: &[&Value], names: &HashMap<String, String>) -> String {
	format!(
		"[{}]",
		items
			.iter()
			.map(|item| render(item, names))
			.collect::<Vec<_>>()
			.join(", ")
	)
}

/// An object's type: its fields, or a record when it has none.
fn render_object(object: &ObjectShape<'_>, names: &HashMap<String, String>) -> String {
	if object.properties.is_empty() {
		return match object.additional {
			Some(values) => format!("Record<string, {}>", render(values, names)),
			None => "Record<string, never>".to_owned(),
		};
	}

	let fields: Vec<String> = object
		.properties
		.iter()
		.map(|(property, property_schema)| {
			let optional = !object.is_required(property) || has_default(property_schema);
			format!(
				"{}{}: {}",
				ts_property_key(property),
				if optional { "?" } else { "" },
				render(property_schema, names)
			)
		})
		.collect();
	format!("{{ {} }}", fields.join("; "))
}

/// A free-form map's type.
fn render_map(values: Option<&Value>, names: &HashMap<String, String>) -> String {
	format!(
		"Record<string, {}>",
		values.map_or_else(|| "unknown".to_owned(), |values| render(values, names))
	)
}

/// A union's type.
fn render_union(variants: &[&Value], names: &HashMap<String, String>) -> String {
	variants
		.iter()
		.map(|variant| render(variant, names))
		.collect::<Vec<_>>()
		.join(" | ")
}

/// The type of a function's input object, or `None` for no arguments.
fn input_type(function: &ApiFunction, names: &HashMap<String, String>) -> Option<String> {
	if function.params.is_empty() {
		return None;
	}

	let fields: Vec<String> = function
		.params
		.iter()
		.map(|param| {
			// The argument's doc, from its doc comment or the `# Arguments`
			// section, escaped like every other doc block.
			let mut field = String::new();
			push_jsdoc(&mut field, Some(&param.docs), "\t");
			field.push_str(&format!(
				"\t{}{}: {}",
				ts_property_key(&param.name),
				if param.is_required() { "" } else { "?" },
				render(&param.schema, names)
			));
			field
		})
		.collect();
	Some(format!("{{\n{}\n}}", fields.join(";\n")))
}

fn client_section(
	context: &Context<'_>,
	names: &HashMap<String, String>,
	methods: &[String],
	channels: &[String],
) -> String {
	let mut out = String::new();
	out.push_str(&format!(
		"/** The server origin baked in at generation time; `undefined` means the page's own \
		 origin. */\nexport const DEFAULT_SERVER_URL: string | undefined = {};\n\n/** Where the \
		 server serves the live socket, relative to its origin. */\nexport const LIVE_PATH = \
		 {};\n\n",
		context
			.server_url
			.as_deref()
			.map_or_else(|| "undefined".to_owned(), ts_string),
		ts_string(&context.spec.live_path),
	));
	push_jsdoc(
		&mut out,
		Some(&format!(
			"A typed client for the {} RPC, version {}.",
			context.spec.title, context.spec.version
		)),
		"",
	);
	out.push_str("export class Client extends BaseClient {\n");

	for (function, method) in context.functions().zip(methods) {
		out.push('\n');
		let mut docs = function.docs.clone();
		push_arguments(&mut docs, function);

		if function.deprecated {
			docs.push_str(if docs.is_empty() {
				"@deprecated"
			} else {
				"\n\n@deprecated"
			});
		}

		push_jsdoc(&mut out, (!docs.is_empty()).then_some(docs.as_str()), "\t");
		let output = render(&function.output_schema, names);
		let encoding = encoding(function);

		if matches!(function.kind, ApiKind::Query | ApiKind::Mutation) {
			out.push_str(&live_member(function, method, &output, names));
			continue;
		}

		// A mutation takes an idempotency key, so a retried call runs once.
		let (options, key) = if function.kind.is_idempotent_with_key() {
			("options?: CallOptions", ", options?.idempotencyKey")
		} else {
			("", "")
		};

		match input_type(function, names) {
			Some(input) => {
				let separator = if options.is_empty() { "" } else { ", " };
				out.push_str(&format!(
					"\t{method}(input: {}{separator}{options}): Promise<{output}> {{\n\t\treturn \
					 this.call<{output}>({}, {}, {}, input{key});\n\t}}\n",
					input.replace('\n', "\n\t"),
					ts_string(&function.method),
					ts_string(&function.path),
					ts_string(encoding),
				));
			}
			None => {
				out.push_str(&format!(
					"\t{method}({options}): Promise<{output}> {{\n\t\treturn \
					 this.call<{output}>({}, {}, {}, {{}}{key});\n\t}}\n",
					ts_string(&function.method),
					ts_string(&function.path),
					ts_string(encoding),
				));
			}
		}
	}

	for (channel, member) in context.spec.channels.iter().zip(channels) {
		out.push('\n');
		out.push_str(&channel_member(channel, member, names));
	}

	out.push_str("}\n\n");
	out.push_str(
		"/** A client with the default options; construct `new Client(...)` for anything else. \
		 */\nexport const client = new Client();\n",
	);
	out
}

/// A query or mutation: callable for the one-shot HTTP call, with the live
/// form beside it, `.subscribe` for a query and `.live` for a mutation.
fn live_member(
	function: &ApiFunction,
	member: &str,
	output: &str,
	names: &HashMap<String, String>,
) -> String {
	let input = input_type(function, names);
	// The input type, as a parameter at `indent`.
	let parameter = |indent: &str| {
		input.as_ref().map_or_else(String::new, |input| {
			format!("input: {}", input.replace('\n', &format!("\n{indent}")))
		})
	};
	let argument = if input.is_some() { "input" } else { "{}" };
	let call = format!(
		"this.call<{output}>({}, {}, {}, {argument}",
		ts_string(&function.method),
		ts_string(&function.path),
		ts_string(encoding(function)),
	);
	let name = ts_string(&function.name);

	if function.kind == ApiKind::Query {
		let input_line = if input.is_some() {
			format!("\t\t\t\t{},\n", parameter("\t\t\t\t"))
		} else {
			String::new()
		};
		return format!(
			"\treadonly {member} = Object.assign(\n\t\t({one_shot}): Promise<{output}> \
			 =>\n\t\t\t{call}),\n\t\t{{\n\t\t\t/**\n\t\t\t * Watches the result: `onValue` gets \
			 the first value and each new one, until the\n\t\t\t * returned function is called. A \
			 failure goes to `onError`, and the\n\t\t\t * subscription recovers on the next \
			 change.\n\t\t\t */\n\t\t\tsubscribe: (\n{input_line}\t\t\t\tonValue: (value: \
			 {output}, version: number) => void,\n\t\t\t\tonError?: (error: LiveError) => \
			 void,\n\t\t\t): Unsubscribe => this.live.subscribe<{output}>({name}, {argument}, \
			 onValue, onError),\n\t\t}},\n\t);\n",
			one_shot = parameter("\t\t"),
		);
	}

	let separator = if input.is_some() { ", " } else { "" };
	format!(
		"\treadonly {member} = Object.assign(\n\t\t({one_shot}{separator}options?: CallOptions): \
		 Promise<{output}> =>\n\t\t\t{call}, options?.idempotencyKey),\n\t\t{{\n\t\t\t/**\n\t\t\t \
		 * Runs the mutation over the live socket. It resolves once this client's\n\t\t\t * \
		 subscriptions show the write, and a call whose answer is lost is sent\n\t\t\t * again \
		 after a reconnect with the same key, so it runs once.\n\t\t\t */\n\t\t\tlive: \
		 ({live}{separator}options?: CallOptions): Promise<{output}> \
		 =>\n\t\t\t\tthis.live.mutate<{output}>({name}, {argument}, \
		 options?.idempotencyKey),\n\t\t}},\n\t);\n",
		one_shot = parameter("\t\t"),
		live = parameter("\t\t\t"),
	)
}

/// A channel: `.join(args, options)` returns the joined channel.
fn channel_member(
	channel: &crate::spec::ApiChannel,
	member: &str,
	names: &HashMap<String, String>,
) -> String {
	let mut out = String::new();
	let mut docs = channel.docs.clone();

	if channel.deprecated {
		docs.push_str(if docs.is_empty() {
			"@deprecated"
		} else {
			"\n\n@deprecated"
		});
	}

	push_jsdoc(&mut out, (!docs.is_empty()).then_some(docs.as_str()), "\t");
	let args = render(&channel.args_schema, names);
	let message = render(&channel.message_schema, names);
	let presence = render(&channel.presence_schema, names);
	let fields = channel
		.fields
		.iter()
		.map(|field| ts_string(field))
		.collect::<Vec<_>>()
		.join(", ");
	out.push_str(&format!(
		"\treadonly {member} = {{\n\t\t/**\n\t\t * Joins the channel: signals and presence arrive \
		 through `options`, and the\n\t\t * join is made again after a reconnect, until \
		 `leave()`.\n\t\t */\n\t\tjoin: (\n\t\t\targs: {args},\n\t\t\toptions?: \
		 JoinOptions<{message}, {presence}>,\n\t\t): ChannelHandle<{message}, {presence}> \
		 =>\n\t\t\tthis.live.join<{message}, \
		 {presence}>(\n\t\t\t\t{name},\n\t\t\t\tchannelKey([{fields}], args as unknown as \
		 Record<string, unknown>),\n\t\t\t\targs,\n\t\t\t\toptions,\n\t\t\t),\n\t}};\n",
		name = ts_string(&channel.name),
	));
	out
}

/// Appends an `# Arguments`-style block listing each argument's doc.
pub(crate) fn push_arguments(docs: &mut String, function: &ApiFunction) {
	let documented: Vec<&crate::spec::ApiParam> = function
		.params
		.iter()
		.filter(|param| !param.docs.is_empty())
		.collect();

	if documented.is_empty() {
		return;
	}

	docs.push_str("\n\n");

	for param in documented {
		docs.push_str(&format!("- `{}` — {}\n", param.name, param.docs.trim()));
	}

	docs.pop();
}

pub(crate) fn encoding(function: &ApiFunction) -> &'static str {
	match function.input {
		HttpInput::Query => "query",
		HttpInput::Form => "form",
		HttpInput::Json | HttpInput::Other { .. } => "json",
	}
}

/// Pushes a `JSDoc` block at `indent`.
pub(crate) fn push_jsdoc(out: &mut String, docs: Option<&str>, indent: &str) {
	let Some(docs) = docs else {
		return;
	};
	let docs = docs.trim();

	if docs.is_empty() {
		return;
	}

	let safe = docs.replace("*/", "*\\/");
	let lines: Vec<&str> = safe.lines().collect();

	if lines.len() == 1 && !lines[0].starts_with("- ") {
		out.push_str(&format!("{indent}/** {} */\n", lines[0]));
	} else {
		out.push_str(&format!("{indent}/**\n"));

		for line in lines {
			if line.is_empty() {
				out.push_str(&format!("{indent} *\n"));
			} else {
				out.push_str(&format!("{indent} * {line}\n"));
			}
		}

		out.push_str(&format!("{indent} */\n"));
	}
}

fn package_json(context: &Context<'_>) -> String {
	let files = if context.options.wire {
		serde_json::json!(["index.ts", "live.ts", "wire.ts", "README.md"])
	} else {
		serde_json::json!(["index.ts", "live.ts", "README.md"])
	};

	let value = serde_json::json!({
		"name": context.options.package_name,
		"version": context.version,
		"description": format!("A typed client for the {} RPC.", context.spec.title),
		"type": "module",
		"exports": "./index.ts",
		"types": "./index.ts",
		"files": files,
		"sideEffects": false,
	});
	serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"
}

fn readme(context: &Context<'_>, methods: &[String], channels: &[String]) -> String {
	let example =
		context
			.functions()
			.zip(methods)
			.next()
			.map_or_else(String::new, |(function, method)| {
				let args = if function.params.is_empty() {
					String::new()
				} else {
					let fields: Vec<String> = function
						.params
						.iter()
						.filter(|param| param.is_required())
						.map(|param| format!("{}: /* ... */", ts_property_key(&param.name)))
						.collect();
					format!("{{ {} }}", fields.join(", "))
				};

				format!("const result = await api.{method}({args});\n")
			});
	let live = live_readme(context, methods, channels);
	let mut skipped = String::new();

	if !context.skipped.is_empty() {
		skipped.push_str("\n## Not generated\n\n");

		for (name, reason) in &context.skipped {
			skipped.push_str(&format!("- `{name}`: {reason}\n"));
		}
	}

	format!(
		"# {name}

A typed TypeScript client for the **{title} {version}** RPC, generated by `leptoskit rpc generate \
		 --target typescript`.

It has no dependencies and uses the platform `fetch`; the calls go to the same routes the app \
		 itself uses. The package ships TypeScript source (`index.ts`), which Deno, Bun, and \
		 TypeScript-aware bundlers load directly; for plain Node, compile it with `npx tsc -p .`.

## Usage

```ts
import {{ Client, FnError }} from {import_name};

const api = new Client({{ serverUrl: {server_url} }});

try {{
	{example}}} catch (error) {{
	if (error instanceof FnError && error.retryable) {{
		// a network or server failure: safe to try again
	}}
	throw error;
}}
```

`Client` takes `serverUrl` (defaults to the page's own origin), `headers` sent with every request \
		 (for example `Authorization`), and a `fetch` implementation.

Errors are `FnError` instances with a `kind` of `network`, `invalid`, `server`, `decode`, or \
		 `other`, mirroring the server's classification; `retryable` is true only for \
		 `network`.\n{live}{skipped}",
		name = context.options.package_name,
		title = context.spec.title,
		version = context.spec.version,
		import_name = ts_string(&context.options.package_name),
		server_url = ts_string(
			context
				.server_url
				.as_deref()
				.unwrap_or("https://example.com")
		),
	)
}

/// The README's live section: what the socket gives, with the first query,
/// mutation and channel as examples.
fn live_readme(context: &Context<'_>, methods: &[String], channels: &[String]) -> String {
	let example = |kind: ApiKind| {
		context
			.functions()
			.zip(methods)
			.find(|(function, _)| function.kind == kind)
	};
	let mut lines = Vec::new();

	if let Some((function, method)) = example(ApiKind::Query) {
		let args = if function.params.is_empty() {
			""
		} else {
			"{ /* ... */ }, "
		};

		lines.push(format!(
			"const stop = api.{method}.subscribe({args}(value) => render(value));"
		));
	}

	if let Some((function, method)) = example(ApiKind::Mutation) {
		let args = if function.params.is_empty() {
			""
		} else {
			"{ /* ... */ }"
		};

		lines.push(format!("await api.{method}.live({args});"));
	}

	if let Some(member) = channels.first() {
		lines.push(format!(
			"const room = api.{member}.join({{ /* ... */ }}, {{ onSignal: (message, from) => \
			 show(message), onPresence: (members) => list(members) }});\nroom.signal(/* ... */);"
		));
	}

	if lines.is_empty() {
		return String::new();
	}

	format!(
		"\n## Live\n\nQueries, mutations and channels also run over one WebSocket to the server's \
		 `{path}`, opened on first use:\n\n```ts\n{examples}\n```\n\nA subscription gets the \
		 first value and every change; lists of rows change by patch, so a long list costs about \
		 one row per update. `.live(...)` resolves once your own subscriptions show the write, or \
		 after `readYourWritesMs` (2 seconds by default) if none of them changes. The connection \
		 reconnects with backoff, subscribes again, and re-sends a mutation whose answer was lost \
		 with the same key, so it runs once. Sign in with `new Client({{ live: {{ token: () => \
		 accessToken }} }})`; watch `api.live.onStatus(...)` for a connection banner, and call \
		 `api.live.close()` when done.\n",
		path = context.spec.live_path,
		examples = lines.join("\n"),
	)
}

const TSCONFIG: &str = r#"{
	"compilerOptions": {
		"target": "ES2022",
		"module": "ESNext",
		"moduleResolution": "Bundler",
		"lib": ["ES2022", "DOM"],
		"strict": true,
		"declaration": true,
		"outDir": "dist",
		"rewriteRelativeImportExtensions": true,
		"skipLibCheck": true
	},
	"include": ["index.ts", "live.ts"]
}
"#;

const TSCONFIG_WIRE: &str = r#"{
	"compilerOptions": {
		"target": "ES2022",
		"module": "ESNext",
		"moduleResolution": "Bundler",
		"lib": ["ES2022", "DOM"],
		"strict": true,
		"declaration": true,
		"outDir": "dist",
		"rewriteRelativeImportExtensions": true,
		"skipLibCheck": true
	},
	"include": ["index.ts", "live.ts", "wire.ts"]
}
"#;

fn runtime(wire: bool, default_wire: bool) -> String {
	if wire {
		let client = if default_wire {
			RUNTIME_WIRE_CLIENT.replace(
				"this.transport = options.transport ?? \"json\";",
				"this.transport = options.transport ?? \"wire\";",
			)
		} else {
			RUNTIME_WIRE_CLIENT.to_owned()
		};

		format!("{RUNTIME_COMMON}{client}")
	} else {
		format!("{RUNTIME_COMMON}{RUNTIME_JSON_CLIENT}")
	}
}

/// The runtime every generated TypeScript client shares.
const RUNTIME_COMMON: &str = r#"/** How a failed call is classified, mirroring `leptoskit_rpc::FnError`. */
export type FnErrorKind = "network" | "invalid" | "server" | "decode" | "refused" | "other";

/** A failed RPC call. */
export class FnError extends Error {
	/** The classification. */
	readonly kind: FnErrorKind;
	/** The HTTP status, when a response arrived. */
	readonly status: number | undefined;
	/** The raw response body, when a response arrived. */
	readonly raw: string | undefined;
	/** The stable name of the reason, such as `rate_limited`, when the server refused the call and said why. */
	readonly code: string | undefined;
	/** How many seconds to wait before trying again, when the server said. */
	readonly retryAfter: number | undefined;

	constructor(
		kind: FnErrorKind,
		message: string,
		options: {
			status?: number;
			raw?: string;
			cause?: unknown;
			code?: string;
			retryAfter?: number;
		} = {},
	) {
		super(message, options.cause === undefined ? undefined : { cause: options.cause });
		this.name = "FnError";
		this.kind = kind;
		this.status = options.status;
		this.raw = options.raw;
		this.code = options.code;
		this.retryAfter = options.retryAfter;
	}

	/**
	 * Whether retrying the call could plausibly succeed: only when no answer
	 * arrived. Server errors are final, because the server reports a refusal
	 * such as "not found" the same way as an outage.
	 */
	get retryable(): boolean {
		return this.kind === "network";
	}

	/**
	 * Parses leptos's error body: `Kind|message` as `text/plain`, where `Kind`
	 * is one of the `ServerFnError` variants.
	 */
	static fromResponse(status: number, body: string): FnError {
		const separator = body.indexOf("|");
		if (separator === -1) {
			return new FnError("other", body || `HTTP ${status}`, { status, raw: body });
		}
		const variant = body.slice(0, separator);
		const message = body.slice(separator + 1);
		if (variant === "Refused") {
			const refusal = FnError.refusal(message);
			if (refusal !== undefined) {
				return new FnError("refused", refusal.message, {
					status,
					raw: body,
					code: refusal.code,
					retryAfter: refusal.retryAfter,
				});
			}
		}
		let kind: FnErrorKind;
		switch (variant) {
			case "Request":
				kind = "network";
				break;
			case "Args":
			case "MissingArg":
				kind = "invalid";
				break;
			case "ServerError":
			case "MiddlewareError":
			case "WrappedServerFn":
				kind = "server";
				break;
			case "Deserialization":
			case "Serialization":
				kind = "decode";
				break;
			default:
				kind = "other";
		}
		return new FnError(kind, message, { status, raw: body });
	}

	/** Reads the JSON a refusal carries: its code, message, and wait. */
	private static refusal(
		text: string,
	): { code: string; message: string; retryAfter?: number } | undefined {
		try {
			const refusal = JSON.parse(text) as {
				code?: unknown;
				message?: unknown;
				retry_after?: unknown;
			};
			if (typeof refusal.code !== "string") {
				return undefined;
			}
			return {
				code: refusal.code,
				message: typeof refusal.message === "string" ? refusal.message : "",
				retryAfter:
					typeof refusal.retry_after === "number" ? refusal.retry_after : undefined,
			};
		} catch {
			return undefined;
		}
	}
}

"#;

const RUNTIME_JSON_CLIENT: &str = r#"/** Options for a `Client`. */
export interface ClientOptions {
	/** The origin the RPC is served from, without a trailing slash. Defaults to the page's own origin. */
	serverUrl?: string;
	/** Headers sent with every request, such as `Authorization`. */
	headers?: Record<string, string>;
	/** The `fetch` implementation to use; defaults to the global one. */
	fetch?: typeof fetch;
	/** How the live connection signs in and reconnects. */
	live?: LiveOptions;
}

/** Options for one call. */
export interface CallOptions {
	/**
	 * Any unique string, such as `crypto.randomUUID()`. Sending a mutation again
	 * with the same key and arguments returns the first call's result instead of
	 * running it twice, so a call whose answer was lost is safe to retry.
	 */
	idempotencyKey?: string;
}

/** How a request body is encoded; chosen per function by the server's codec. */
type Encoding = "query" | "form" | "json";

/**
 * Encodes a value the way `serde_qs` does: nested keys in brackets, arrays by
 * index, `null` as a bare key and empty collections as `key=`. As in JSON, an
 * `undefined` field is omitted and an `undefined` array element is `null`.
 */
export function toQueryString(value: Record<string, unknown>): string {
	const params: string[] = [];
	const scalar = (key: string, value: string): void => {
		params.push(new URLSearchParams([[key, value]]).toString());
	};
	const append = (key: string, item: unknown): void => {
		if (item === undefined) {
			return;
		}
		if (item === null) {
			params.push(new URLSearchParams([[key, ""]]).toString().slice(0, -1));
		} else if (Array.isArray(item)) {
			if (item.length === 0) scalar(key, "");
			// As in JSON, an undefined element or a hole is null, so indices
			// stay contiguous.
			for (let index = 0; index < item.length; index++) {
				append(`${key}[${index}]`, item[index] === undefined ? null : item[index]);
			}
		} else if (typeof item === "object") {
			const fields = Object.entries(item as Record<string, unknown>).filter(
				([, entry]) => entry !== undefined,
			);
			if (fields.length === 0) scalar(key, "");
			for (const [field, entry] of fields) {
				append(`${key}[${field}]`, entry);
			}
		} else {
			scalar(key, String(item));
		}
	};
	for (const [key, item] of Object.entries(value)) {
		append(key, item);
	}
	return params.join("&");
}

/** The transport shared by every generated method. */
export class BaseClient {
	readonly serverUrl: string;
	readonly headers: Record<string, string>;
	readonly fetchImpl: typeof fetch;
	readonly liveOptions: LiveOptions;
	#live: LiveConnection | null = null;

	constructor(options: ClientOptions = {}) {
		this.serverUrl = (options.serverUrl ?? DEFAULT_SERVER_URL ?? "").replace(/\/+$/, "");
		this.headers = { ...(options.headers ?? {}) };
		this.fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
		this.liveOptions = options.live ?? {};
	}

	/**
	 * The live connection: one WebSocket for every subscription, live mutation
	 * and channel, opened on first use. Read `live.status` or call
	 * `live.onStatus(...)` for a connection banner, and `live.close()` when done.
	 */
	get live(): LiveConnection {
		if (this.#live === null) {
			this.#live = new LiveConnection(liveUrl(this.serverUrl, LIVE_PATH), this.liveOptions);
		}
		return this.#live;
	}

	protected async call<T>(
		method: string,
		path: string,
		encoding: Encoding,
		input: Record<string, unknown>,
		idempotencyKey?: string,
	): Promise<T> {
		let url = `${this.serverUrl}${path}`;
		const headers: Record<string, string> = { Accept: "application/json", ...this.headers };
		if (idempotencyKey !== undefined) {
			headers["Idempotency-Key"] = idempotencyKey;
		}
		let body: string | undefined;
		if (encoding === "query") {
			const query = toQueryString(input);
			if (query !== "") {
				url += (url.includes("?") ? "&" : "?") + query;
			}
		} else if (encoding === "form") {
			headers["Content-Type"] = "application/x-www-form-urlencoded";
			body = toQueryString(input);
		} else {
			headers["Content-Type"] = "application/json";
			// Absent optional arguments are omitted, as `serde_qs` omits them:
			// the server fills `#[server(default)]` arguments in, and `Option`
			// arguments read a missing key as `None`.
			const present = Object.fromEntries(
				Object.entries(input).filter(([, item]) => item !== undefined),
			);
			body = JSON.stringify(present);
		}
		let response: Response;
		try {
			response = await this.fetchImpl(url, { method, headers, body });
		} catch (cause) {
			throw new FnError("network", `could not reach ${url}: ${String(cause)}`, { cause });
		}
		const text = await response.text();
		if (response.status >= 400) {
			throw FnError.fromResponse(response.status, text);
		}
		if (text === "") {
			return null as T;
		}
		try {
			return JSON.parse(text) as T;
		} catch (cause) {
			throw new FnError("decode", `the response was not JSON: ${String(cause)}`, {
				status: response.status,
				raw: text,
				cause,
			});
		}
	}
}

"#;

const RUNTIME_WIRE_CLIENT: &str = r#"/** Options for a `Client`. */
export interface ClientOptions {
	/** The origin the RPC is served from, without a trailing slash. Defaults to the page's own origin. */
	serverUrl?: string;
	/** Headers sent with every request, such as `Authorization`. */
	headers?: Record<string, string>;
	/** The `fetch` implementation to use; defaults to the global one. */
	fetch?: typeof fetch;
	/** How the live connection signs in and reconnects. */
	live?: LiveOptions;
	/** Wire transport (`"json"` default, or `"wire"` for smart Auto-LZ4 binary; optional `"wire+raw"`, `"wire+deflate"`). */
	transport?: WireTransport;
}

/** Options for one call. */
export interface CallOptions {
	/**
	 * Any unique string, such as `crypto.randomUUID()`. Sending a mutation again
	 * with the same key and arguments returns the first call's result instead of
	 * running it twice, so a call whose answer was lost is safe to retry.
	 */
	idempotencyKey?: string;
}

/** How a request body is encoded; chosen per function by the server's codec. */
type Encoding = "query" | "form" | "json";

/**
 * Encodes a value the way `serde_qs` does: nested keys in brackets, arrays by
 * index, `null` as a bare key and empty collections as `key=`. As in JSON, an
 * `undefined` field is omitted and an `undefined` array element is `null`.
 */
export function toQueryString(value: Record<string, unknown>): string {
	const params: string[] = [];
	const scalar = (key: string, value: string): void => {
		params.push(new URLSearchParams([[key, value]]).toString());
	};
	const append = (key: string, item: unknown): void => {
		if (item === undefined) {
			return;
		}
		if (item === null) {
			params.push(new URLSearchParams([[key, ""]]).toString().slice(0, -1));
		} else if (Array.isArray(item)) {
			if (item.length === 0) scalar(key, "");
			for (let index = 0; index < item.length; index++) {
				append(`${key}[${index}]`, item[index] === undefined ? null : item[index]);
			}
		} else if (typeof item === "object") {
			const fields = Object.entries(item as Record<string, unknown>).filter(
				([, entry]) => entry !== undefined,
			);
			if (fields.length === 0) scalar(key, "");
			for (const [field, entry] of fields) {
				append(`${key}[${field}]`, entry);
			}
		} else {
			scalar(key, String(item));
		}
	};
	for (const [key, item] of Object.entries(value)) {
		append(key, item);
	}
	return params.join("&");
}

/** The transport shared by every generated method. */
export class BaseClient {
	readonly serverUrl: string;
	readonly headers: Record<string, string>;
	readonly fetchImpl: typeof fetch;
	readonly liveOptions: LiveOptions;
	readonly transport: WireTransport;
	#live: LiveConnection | null = null;

	constructor(options: ClientOptions = {}) {
		this.serverUrl = (options.serverUrl ?? DEFAULT_SERVER_URL ?? "").replace(/\/+$/, "");
		this.headers = { ...(options.headers ?? {}) };
		this.fetchImpl = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
		this.liveOptions = options.live ?? {};
		this.transport = options.transport ?? "json";
	}

	/**
	 * The live connection: one WebSocket for every subscription, live mutation
	 * and channel, opened on first use. Read `live.status` or call
	 * `live.onStatus(...)` for a connection banner, and `live.close()` when done.
	 */
	get live(): LiveConnection {
		if (this.#live === null) {
			this.#live = new LiveConnection(liveUrl(this.serverUrl, LIVE_PATH), this.liveOptions);
		}
		return this.#live;
	}

	protected async call<T>(
		method: string,
		path: string,
		encoding: Encoding,
		input: Record<string, unknown>,
		idempotencyKey?: string,
	): Promise<T> {
		let url = `${this.serverUrl}${path}`;
		const useWire = encoding === "json" && this.transport !== "json";
		const headers: Record<string, string> = {
			Accept: useWire ? wireAcceptHeader(this.transport) : "application/json",
			...this.headers,
		};
		if (idempotencyKey !== undefined) {
			headers["Idempotency-Key"] = idempotencyKey;
		}
		let body: BodyInit | undefined;
		if (encoding === "query") {
			const query = toQueryString(input);
			if (query !== "") {
				url += (url.includes("?") ? "&" : "?") + query;
			}
		} else if (encoding === "form") {
			headers["Content-Type"] = "application/x-www-form-urlencoded";
			body = toQueryString(input);
		} else {
			const present = Object.fromEntries(
				Object.entries(input).filter(([, item]) => item !== undefined),
			);
			if (useWire) {
				headers["Content-Type"] = WIRE_CONTENT_TYPE;
				const encoded = await encodeWire(present, this.transport);
				body = new Uint8Array(encoded);
			} else {
				headers["Content-Type"] = "application/json";
				body = JSON.stringify(present);
			}
		}
		let response: Response;
		try {
			response = await this.fetchImpl(url, { method, headers, body });
		} catch (cause) {
			throw new FnError("network", `could not reach ${url}: ${String(cause)}`, { cause });
		}
		if (response.status >= 400) {
			throw FnError.fromResponse(response.status, await response.text());
		}
		const contentType = response.headers.get("content-type") ?? "";
		if (contentType.includes(WIRE_CONTENT_TYPE)) {
			const raw = new Uint8Array(await response.arrayBuffer());
			try {
				return (await decodeWire(raw)) as T;
			} catch (cause) {
				throw new FnError("decode", `the response was not valid LKW wire: ${String(cause)}`, {
					status: response.status,
					cause,
				});
			}
		}
		const text = await response.text();
		if (text === "") {
			return null as T;
		}
		try {
			return JSON.parse(text) as T;
		} catch (cause) {
			throw new FnError("decode", `the response was not JSON: ${String(cause)}`, {
				status: response.status,
				raw: text,
				cause,
			});
		}
	}
}

"#;
