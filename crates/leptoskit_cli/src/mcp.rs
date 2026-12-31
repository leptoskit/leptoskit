//! The `leptoskit mcp` server: the same device control API, spoken over the
//! Model Context Protocol.
//!
//! One JSON-RPC dispatcher answers both transports. `leptoskit mcp` speaks
//! newline-delimited JSON-RPC on standard input and output, which MCP clients
//! launch as a command. `leptoskit mcp http` accepts the same messages as
//! HTTP POST bodies, so a script, a test, an agent with nothing but curl can
//! drive devices without an MCP client — with the bearer token the first run
//! generated, since the tools act with the developer's own credentials and
//! devices, and anything that can merely reach the port must not drive them.
//!
//! The tools map straight onto the control document: `list_devices` reports
//! the inventory, `control` runs a whole document, and `screenshot` returns a
//! capture as image content so vision-capable agents see the screen inline.
//!
//! The devtools tools (`devtools_sessions`, `inspect_tree`, `inspect_node`,
//! `explain_styles`, `query_cache`, `navigate`, `highlight`, and `set_state`)
//! read a running app through the hub `leptoskit dev` starts; see
//! [`devtools`]. The review tools (`review_status`, `review_wait`,
//! `review_act`, and `review_plan`) are the agent's side of a guided review,
//! `leptoskit review`; see [`review`].

use std::io::BufRead;
use std::io::Write;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use anyhow::Context;
use anyhow::Result;
use clap::Subcommand;
use serde_json::Value;
use serde_json::json;

pub(crate) mod app;
pub(crate) mod cloud;
pub(crate) mod cms;
mod control;
mod crashes;
pub(crate) mod devtools;
mod doctor;
mod enable;
mod export;
mod review;
mod runs;
pub(crate) mod trace;
pub(crate) mod verify;

use control::Answer;
use runs::Run;

/// The protocol revisions this server speaks.
const PROTOCOL_VERSION: &str = "2025-06-18";
/// Older clients still in the wild.
const LEGACY_PROTOCOL_VERSION: &str = "2024-11-05";

/// MCP commands: both LeptosKit's own device/devtools server (`serve`, `http`)
/// and app-level MCP setup, codegen, auditing, and testing (`enable`, `spec`,
/// `list`, `doctor`, `plugin`, `install`, `call`).
#[derive(Debug, Subcommand)]
pub enum McpCommand {
	/// Serves MCP on standard input and output, as clients launch it.
	Serve,
	/// Serves MCP over HTTP POST, for direct JSON calls; requests need the
	/// generated bearer token.
	Http {
		/// The address to bind; loopback only by default.
		#[arg(long, default_value = "127.0.0.1")]
		address: String,
		/// The port to listen on.
		#[arg(long, default_value_t = 7331)]
		port: u16,
	},
	/// Enables `[mcp]` (and recommended `[auth.idp]` OAuth 2.1 flags) in
	/// `leptoskit.toml`.
	Enable {
		/// Default tool exposure policy written to `[mcp].expose`.
		#[arg(long, value_enum, default_value_t = app::ExposeArg::Annotated)]
		expose: app::ExposeArg,
		/// Authentication mode written to `[mcp].auth`.
		#[arg(long, value_enum, default_value_t = app::AuthArg::Auto)]
		auth: app::AuthArg,
		/// Print the updated `leptoskit.toml` without writing it.
		#[arg(long)]
		dry_run: bool,
	},
	/// Exports the app's compiled MCP manifest JSON (`LEPTOSKIT_MCP_SPEC_OUT`).
	Spec {
		/// Write to this file (relative to project root) instead of stdout.
		#[arg(long)]
		out: Option<String>,
		/// Read the manifest from a JSON file or URL instead of compiling the
		/// server binary.
		#[arg(long)]
		from: Option<String>,
	},
	/// Lists published MCP tools, access levels, review classes, resources,
	/// and prompts.
	List {
		/// Read the manifest from a JSON file or URL instead of compiling the
		/// server binary.
		#[arg(long)]
		from: Option<String>,
	},
	/// Audits `[mcp]`, `[auth.idp]`, provider compatibility, and generated
	/// plugin drift.
	Doctor {
		/// Enforce production release checks (HTTPS origin, non-public
		/// exposure, `OpenAI` domain verification env var).
		#[arg(long)]
		release: bool,
		/// Optional MCP manifest file or URL to also check generated plugins
		/// for drift.
		#[arg(long)]
		from: Option<String>,
	},
	/// Generates or lists AI provider plugins, `.mcpb` bundles, `TOOLS.md`,
	/// `server.json`, and marketplace indexes.
	Plugin {
		#[command(subcommand)]
		command: app::McpPluginCommand,
	},
	/// Installs this app's MCP server into a local AI client config (or prints
	/// its one-click deeplink / connector instructions).
	Install {
		/// Provider ID (`claude`, `claude-desktop`, `chatgpt`, `gemini`,
		/// `grok`, `muse`, `cursor`, `vscode`, `registry`, or a custom ID).
		provider: String,
		/// Override the MCP endpoint URL.
		#[arg(long)]
		url: Option<String>,
		/// Optional MCP manifest JSON file or URL.
		#[arg(long)]
		from: Option<String>,
		/// Write into the current project directory instead of the user's home
		/// config directory.
		#[arg(long)]
		local: bool,
		/// Preview the merged JSON config without writing it.
		#[arg(long)]
		dry_run: bool,
	},
	/// Calls one MCP tool over Streamable HTTP (`2026-07-28`) and prints the
	/// JSON-RPC response.
	Call {
		/// Tool name to invoke.
		tool: String,
		/// MCP endpoint URL (defaults to the project's configured origin +
		/// `[mcp].path`).
		#[arg(long)]
		url: Option<String>,
		/// Bearer token (OAuth access token or `pat_...`); falls back to
		/// `LEPTOSKIT_MCP_TOKEN`.
		#[arg(long)]
		token: Option<String>,
		/// JSON object of tool arguments.
		#[arg(long, default_value = "{}")]
		args: String,
		/// Value sent in the `MCP-Protocol-Version` header.
		#[arg(long, default_value = leptoskit_mcp::PROTOCOL_VERSION_LATEST)]
		protocol_version: String,
	},
}

/// Dispatches MCP commands.
pub fn run(command: McpCommand) -> Result<()> {
	match command {
		McpCommand::Serve => stdio(),
		McpCommand::Http { address, port } => http(&address, port),
		McpCommand::Enable {
			expose,
			auth,
			dry_run,
		} => app::enable(expose, auth, dry_run),
		McpCommand::Spec { out, from } => app::spec(out, from.as_deref()),
		McpCommand::List { from } => app::list(from.as_deref()),
		McpCommand::Doctor { release, from } => app::doctor(release, from.as_deref()),
		McpCommand::Plugin { command } => app::plugin(command),
		McpCommand::Install {
			provider,
			url,
			from,
			local,
			dry_run,
		} => app::install(&provider, url.as_deref(), from.as_deref(), local, dry_run),
		McpCommand::Call {
			tool,
			url,
			token,
			args,
			protocol_version,
		} => app::call_tool(&tool, url, token, &args, &protocol_version),
	}
}

/// Answers newline-delimited JSON-RPC on standard input until it ends.
fn stdio() -> Result<()> {
	serve(std::io::stdin().lock(), std::io::stdout())
}

/// Answers newline-delimited JSON-RPC read from `input`, one response per
/// line on `output`, until `input` ends. A call that keeps a device busy
/// doesn't hold up the messages after it.
fn serve(input: impl BufRead, output: impl Write + Send) -> Result<()> {
	let output = &Mutex::new(output);
	let write = |response: &Value| -> std::io::Result<()> {
		let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
		writeln!(output, "{response}")?;
		output.flush()
	};

	std::thread::scope(|scope| {
		for line in input.lines() {
			let line = line.context("reading a message from standard input")?;

			if line.trim().is_empty() {
				continue;
			}

			let message: Value = match serde_json::from_str(&line) {
				Ok(message) => message,
				Err(error) => {
					write(&error_response(&Value::Null, -32700, &error.to_string()))?;
					continue;
				}
			};

			match begin(&message) {
				None => {}
				Some(Reply::Ready(response)) => write(&response)?,
				Some(running) => {
					// A client that hung up doesn't read the answer.
					scope.spawn(move || drop(write(&running.wait())));
				}
			}
		}

		Ok(())
	})
}

/// The HTTP transport's app: one route, the dispatcher behind it, and the
/// guards that keep every caller but the developer's own out — a bearer
/// token first, then a check that keeps web pages out.
///
/// `hosts` lists the `Host` headers the server answers. With `None` (a
/// server bound to every interface) any host is accepted, since anything on
/// the network can reach it already. `dispatcher` answers the JSON-RPC
/// bodies; tests pass a stand-in so they can see what reaches it.
fn http_router(
	hosts: Option<Vec<String>>,
	token: &str,
	dispatcher: fn(&Value) -> Option<Value>,
) -> axum::Router {
	use axum::Router;
	use axum::extract::State;
	use axum::http::StatusCode;
	use axum::routing::post;

	#[derive(Clone)]
	struct Dispatcher(fn(&Value) -> Option<Value>);

	async fn message(
		State(dispatcher): State<Dispatcher>,
		body: String,
	) -> axum::response::Response {
		use axum::response::IntoResponse;

		match serde_json::from_str::<Value>(&body) {
			Ok(request) => {
				// The control executor blocks on drivers and platform tools;
				// it belongs on the blocking pool, not a request worker.
				let answer = tokio::task::spawn_blocking(move || (dispatcher.0)(&request))
					.await
					.expect("dispatch cannot panic");
				match answer {
					// `Json` sets `application/json`. A plain string is
					// `text/plain`, which streamable HTTP clients reject.
					Some(response) => (StatusCode::OK, axum::Json(response)).into_response(),
					// A notification: accepted, with nothing to answer.
					None => StatusCode::ACCEPTED.into_response(),
				}
			}
			Err(error) => (
				StatusCode::BAD_REQUEST,
				axum::Json(error_response(&Value::Null, -32700, &error.to_string())),
			)
				.into_response(),
		}
	}

	Router::new()
		.route("/", post(message))
		// The streamable-HTTP transport allows servers without
		// server-initiated streams to refuse the GET channel.
		.route(
			"/",
			axum::routing::get(|| async {
				(
					StatusCode::METHOD_NOT_ALLOWED,
					"POST JSON-RPC messages only",
				)
			}),
		)
		.with_state(Dispatcher(dispatcher))
		.layer(axum::middleware::from_fn_with_state(
			Arc::new(hosts),
			refuse_web_pages,
		))
		// The last layer wraps the rest, so the token is checked before a
		// request reaches the page guard or the tools.
		.layer(axum::middleware::from_fn_with_state(
			Arc::new(token.to_owned()),
			require_bearer_token,
		))
}

/// Refuses requests a web page could make. The `control` tool can launch
/// browsers with chosen capabilities and read pages, so a page the developer
/// visits must not reach it. MCP clients send no `Origin`, a page's `fetch`
/// always does; requiring a JSON body makes any cross-origin page preflight,
/// which this server never answers; and the `Host` check stops a rebound DNS
/// name from reading the replies.
async fn refuse_web_pages(
	axum::extract::State(hosts): axum::extract::State<Arc<Option<Vec<String>>>>,
	request: axum::extract::Request,
	next: axum::middleware::Next,
) -> axum::response::Response {
	use axum::http::Method;
	use axum::http::StatusCode;
	use axum::response::IntoResponse;

	let headers = request.headers();
	let value = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());

	if let Some(hosts) = hosts.as_ref()
		&& !hosts
			.iter()
			.any(|host| Some(host.as_str()) == value("host"))
	{
		return (StatusCode::FORBIDDEN, "the Host header is not this server").into_response();
	}

	if headers.contains_key("origin") || headers.contains_key("sec-fetch-site") {
		return (StatusCode::FORBIDDEN, "browser requests are refused").into_response();
	}

	let json = value("content-type").is_some_and(|kind| {
		kind.split(';')
			.next()
			.is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
	});

	if request.method() == Method::POST && !json {
		return (
			StatusCode::UNSUPPORTED_MEDIA_TYPE,
			"POST JSON-RPC messages with content-type: application/json",
		)
			.into_response();
	}

	next.run(request).await
}

/// Refuses requests without the transport's bearer token, compared in
/// constant time. The tools act with the developer's own credentials — the
/// cloud tools spend the stored cloud session, the control tool drives real
/// devices — so a caller that can merely reach the port, such as another
/// local user or a sandboxed process, must not run them. The token lives in
/// a private file (`http_token`), so reaching the port is not enough.
async fn require_bearer_token(
	axum::extract::State(expected): axum::extract::State<Arc<String>>,
	request: axum::extract::Request,
	next: axum::middleware::Next,
) -> axum::response::Response {
	use axum::http::StatusCode;
	use axum::response::IntoResponse;
	use subtle::ConstantTimeEq as _;

	let presented = request
		.headers()
		.get(axum::http::header::AUTHORIZATION)
		.and_then(|value| value.to_str().ok())
		.and_then(|value| value.strip_prefix("Bearer "));

	// The comparison runs in constant time, so timing the refusal does not
	// walk an attacker towards the token.
	let authorized =
		presented.is_some_and(|token| token.as_bytes().ct_eq(expected.as_bytes()).into());

	if !authorized {
		return (
			StatusCode::UNAUTHORIZED,
			"missing or invalid mcp bearer token",
		)
			.into_response();
	}

	next.run(request).await
}

/// The `Host` headers a server bound to `address` answers: the loopback
/// names, plus the address itself. A server on every interface answers any.
fn allowed_hosts(address: &str, port: u16) -> Option<Vec<String>> {
	let ip = address.parse::<std::net::IpAddr>().ok();

	if ip.is_some_and(|ip| ip.is_unspecified()) {
		return None;
	}

	let shown = match ip {
		Some(std::net::IpAddr::V6(ip)) => format!("[{ip}]:{port}"),
		_ => format!("{address}:{port}"),
	};

	let mut hosts = vec![
		format!("127.0.0.1:{port}"),
		format!("localhost:{port}"),
		format!("[::1]:{port}"),
	];

	if !hosts.contains(&shown) {
		hosts.push(shown);
	}

	Some(hosts)
}

/// Answers HTTP `POSTed` JSON-RPC bodies on one listener, loopback by
/// default. Every request must carry the bearer token [`http_token`] keeps
/// in a private file, so only callers the developer equipped can run the
/// tools.
fn http(address: &str, port: u16) -> Result<()> {
	let (token, token_path) = http_token()?;
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.build()?;
	let address = address.to_owned();
	let bound = runtime
		.block_on(async { tokio::net::TcpListener::bind((address.as_str(), port)).await })?;
	let port = bound.local_addr()?.port();
	let router = http_router(allowed_hosts(&address, port), &token, dispatch);
	println!("leptoskit mcp listening on http://{address}:{port}");
	println!(
		"send requests with `Authorization: Bearer <token>`; the token is kept in {}",
		token_path.display()
	);

	if address
		.parse::<std::net::IpAddr>()
		.map_or(address != "localhost", |ip| !ip.is_loopback())
	{
		eprintln!(
			"warning: {address} is not a loopback address; requests must carry the bearer token, \
			 which plain HTTP sends in the clear"
		);
	}
	runtime.block_on(async { axum::serve(bound, router).await })?;
	Ok(())
}

/// The HTTP transport's bearer token, and the private file that keeps it.
/// The first run generates the token and every run after reads the same one,
/// so a developer can put it in their MCP client's configuration once. The
/// file is `0o600` inside a `0o700` directory, the way the cloud credential
/// store keeps sessions: a caller that cannot read the developer's files
/// cannot learn the token, and a caller that cannot reach the file cannot
/// borrow the tools either.
fn http_token() -> Result<(String, std::path::PathBuf)> {
	let path = http_token_path()?;

	if let Some(token) = stored_token(&path)? {
		return Ok((token, path));
	}

	let mut bytes = [0_u8; 32];
	getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
	let token = hex::encode(bytes);
	write_token(&path, &token)?;
	// A second transport started at the same moment may have stored its own
	// token first; whichever reached the file is the one to use.
	let token = stored_token(&path)?.context("the mcp http token did not stay stored")?;
	println!(
		"the mcp http bearer token, kept in {}: {token}",
		path.display()
	);
	Ok((token, path))
}

/// The file the HTTP transport's bearer token is kept in, under the
/// configuration root next to the cloud session.
fn http_token_path() -> Result<std::path::PathBuf> {
	let root = match std::env::var_os("XDG_CONFIG_HOME") {
		Some(root) => std::path::PathBuf::from(root),
		None => std::path::PathBuf::from(
			std::env::var_os("HOME").context("Set HOME or XDG_CONFIG_HOME.")?,
		)
		.join(".config"),
	};

	Ok(root.join("leptoskit/mcp-http.token"))
}

/// Reads the stored token, if there is one, refusing a file or directory
/// that is a symbolic link or wider than private.
fn stored_token(path: &std::path::Path) -> Result<Option<String>> {
	if !path.try_exists()? {
		return Ok(None);
	}

	let parent = path.parent().context("The token file needs a parent.")?;
	check_private(parent, 0o700)?;
	check_private(path, 0o600)?;

	let token = std::fs::read_to_string(path)?;
	anyhow::ensure!(
		!token.trim().is_empty(),
		"The mcp http token file is empty. Delete it and start `leptoskit mcp http` again."
	);
	Ok(Some(token.trim().to_owned()))
}

/// Stores the token as a `0o600` file inside a `0o700` directory. If another
/// transport stored one first, it keeps that token and this one is dropped.
fn write_token(path: &std::path::Path, token: &str) -> Result<()> {
	let parent = path.parent().context("The token file needs a parent.")?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt as _;
		std::fs::DirBuilder::new()
			.recursive(true)
			.mode(0o700)
			.create(parent)?;
	}
	#[cfg(not(unix))]
	std::fs::create_dir_all(parent)?;

	let mut options = std::fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	{
		use std::os::unix::fs::OpenOptionsExt as _;
		options.mode(0o600);
	}

	match options.open(path) {
		Ok(mut file) => {
			use std::io::Write as _;
			file.write_all(token.as_bytes())?;
			check_private(parent, 0o700)?;
			check_private(path, 0o600)?;
			Ok(())
		}

		Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
		Err(error) => Err(error.into()),
	}
}

/// Refuses a path that is a symbolic link or wider than `mode`, the way the
/// cloud credential store keeps sessions private.
#[cfg_attr(
	not(unix),
	expect(
		clippy::unnecessary_wraps,
		reason = "the same signature as on Unix, where the check can fail"
	)
)]
fn check_private(path: &std::path::Path, mode: u32) -> Result<()> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt as _;

		use anyhow::ensure;

		let metadata = std::fs::symlink_metadata(path)?;
		ensure!(
			!metadata.file_type().is_symlink(),
			"{} must not be a symbolic link.",
			path.display()
		);
		ensure!(
			metadata.permissions().mode() & 0o777 == mode,
			"{} must be private. Run: chmod {mode:o} '{}'",
			path.display(),
			path.display()
		);
	}
	// Elsewhere the file is private by where the account keeps it.
	#[cfg(not(unix))]
	let _ = (path, mode);
	Ok(())
}

/// Answers one JSON-RPC message, returning [`None`] for notifications.
fn dispatch(message: &Value) -> Option<Value> {
	begin(message).map(Reply::wait)
}

/// Dispatches a single MCP JSON-RPC request in-process (used by integration
/// tests and embedded tool callers).
#[must_use]
pub fn dispatch_message(message: &Value) -> Option<Value> {
	dispatch(message)
}

/// What a client's agent reads about this server before it needs any tool.
const INSTRUCTIONS: &str = concat!(
	"LeptosKit's developer tools.\n\n",
	"To see or control the screen of a device, whatever app is on it, use `list_devices`, ",
	"`snapshot`, and `control`: they work with iOS simulators, Android emulators, phones, ",
	"desktop apps, and websites, with or without a LeptosKit project. Use them to change a ",
	"setting, fill in a form, try out an app, or check what a person would see. `snapshot` ",
	"prints the screen as text with a ref such as `@e3` for everything that takes input. Put ",
	"the steps that belong together into one `control` call and end it with a `snapshot` ",
	"step.\n\n",
	"To find out why a LeptosKit app looks or behaves as it does, start with ",
	"`devtools_sessions`. The `trace_` tools replay a crash, the `cloud_` tools manage ",
	"LeptosKit Cloud, and the `cms_` tools audit, draft, publish, and roll back CMS content.",
);

/// The reply to one JSON-RPC message, which a device may still be working on.
enum Reply {
	Ready(Value),
	Running { id: Value, run: Arc<Run> },
}

impl Reply {
	/// The response itself, once there is one.
	fn wait(self) -> Value {
		match self {
			Self::Ready(response) => response,
			Self::Running { id, run } => {
				json!({"jsonrpc": "2.0", "id": id, "result": run.answer()})
			}
		}
	}
}

/// Answers one JSON-RPC message, or starts the work that will.
fn begin(message: &Value) -> Option<Reply> {
	// Notifications carry no id; there is nothing to answer.
	let id = message.get("id").cloned()?;
	let refuse = |code, message: &str| Some(Reply::Ready(error_response(&id, code, message)));
	let method = message.get("method").and_then(Value::as_str).unwrap_or("");
	let params = message.get("params");

	let result = match method {
		"initialize" => {
			let requested = params
				.and_then(|params| params.get("protocolVersion"))
				.and_then(Value::as_str);
			let version = match requested {
				Some(PROTOCOL_VERSION | LEGACY_PROTOCOL_VERSION) => requested,
				_ => Some(PROTOCOL_VERSION),
			};

			json!({
				"protocolVersion": version,
				"capabilities": {"tools": {}},
				"serverInfo": {
					"name": "leptoskit",
					"version": env!("CARGO_PKG_VERSION"),
				},
				"instructions": INSTRUCTIONS,
			})
		}
		"ping" => json!({}),
		"tools/list" => json!({"tools": tools()}),
		"tools/call" => match call_tool(params) {
			Ok(Answer::Ready(result)) => result,
			Ok(Answer::Running(run)) => return Some(Reply::Running { id, run }),
			Err(error) => return refuse(-32602, &error),
		},
		"" => return refuse(-32600, "not a request"),
		other => return refuse(-32601, &format!("unknown method {other:?}")),
	};

	Some(Reply::Ready(
		json!({"jsonrpc": "2.0", "id": id, "result": result}),
	))
}

fn error_response(id: &Value, code: i64, message: &str) -> Value {
	json!({
		"jsonrpc": "2.0",
		"id": id.clone(),
		"error": {"code": code, "message": message},
	})
}

/// Every tool this server has.
fn tools() -> Value {
	let mut tools = control::tools();

	if let Value::Array(tools) = &mut tools {
		tools.extend(devtools::tools());
		tools.extend(review::tools());
		tools.extend(trace::tools());
		tools.extend(crashes::tools());
		tools.extend(cloud::tools());
		tools.extend(verify::tools());
		tools.extend(cms::tools());
	}

	tools
}

/// Runs one tool call, or starts it; the error is a JSON-RPC error message.
fn call_tool(params: Option<&Value>) -> Result<Answer, String> {
	let Some(params) = params else {
		return Err("tools/call needs parameters".to_owned());
	};
	let name = params
		.get("name")
		.and_then(Value::as_str)
		.ok_or("tools/call needs a tool name")?;
	let arguments = params.get("arguments").cloned().unwrap_or(json!({}));

	if devtools::NAMES.contains(&name) {
		return Ok(Answer::Ready(devtools::call(name, &arguments)));
	}

	if review::NAMES.contains(&name) {
		return Ok(Answer::Ready(review::call(name, &arguments)));
	}

	if trace::NAMES.contains(&name) {
		return Ok(Answer::Ready(trace::call(name, &arguments)));
	}

	if crashes::NAMES.contains(&name) {
		return Ok(Answer::Ready(crashes::call(&arguments)));
	}

	if cloud::NAMES.contains(&name) {
		return Ok(Answer::Ready(cloud::call(name, &arguments)));
	}

	if verify::NAMES.contains(&name) {
		return Ok(Answer::Ready(verify::call(name, &arguments)));
	}

	if cms::NAMES.contains(&name) {
		return Ok(Answer::Ready(cms::call(name, &arguments)));
	}

	control::call(name, arguments).unwrap_or_else(|| Err(format!("unknown tool {name:?}")))
}

/// A tool result that says why the call failed.
fn failure(text: &str) -> Value {
	json!({"content": [{"type": "text", "text": text}], "isError": true})
}

fn text_result(text: &str) -> Value {
	json!({"content": [{"type": "text", "text": text}]})
}

#[cfg(test)]
mod tests {
	use super::*;

	/// What `http_router` takes as the transport's stored token in tests.
	const TEST_TOKEN: &str = "test-mcp-http-token";
	/// The `Authorization` header a request with that token carries.
	const TEST_TOKEN_HEADER: &str = "Bearer test-mcp-http-token";
	/// The messages that have reached the counting dispatcher.
	static DISPATCHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

	/// Counts the messages that reach the dispatcher, so the auth test can
	/// prove a refusal happens before any tool runs.
	#[expect(
		clippy::unnecessary_wraps,
		reason = "the dispatcher state is a fn pointer returning an Option"
	)]
	fn counting_dispatch(_message: &Value) -> Option<Value> {
		DISPATCHED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
		Some(json!({"counted": true}))
	}

	#[test]
	fn initialize_answers_the_client_revision_or_ours() {
		let request = json!({
			"jsonrpc": "2.0",
			"id": 1,
			"method": "initialize",
			"params": {"protocolVersion": "2024-11-05", "capabilities": {}},
		});
		let response = dispatch(&request).unwrap();
		assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
		let request = json!({
			"jsonrpc": "2.0",
			"id": 2,
			"method": "initialize",
			"params": {"protocolVersion": "1999-01-01", "capabilities": {}},
		});
		let response = dispatch(&request).unwrap();
		assert_eq!(response["result"]["protocolVersion"], PROTOCOL_VERSION);
		assert_eq!(response["result"]["serverInfo"]["name"], "leptoskit");
		let instructions = response["result"]["instructions"].as_str().unwrap();
		assert!(instructions.contains("`control`"), "{instructions}");
		assert!(!instructions.contains("  "), "{instructions}");
	}

	#[test]
	fn notifications_are_silent_and_unknown_methods_are_rejected() {
		assert!(
			dispatch(&json!({
				"jsonrpc": "2.0",
				"method": "notifications/initialized",
			}))
			.is_none()
		);
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 7,
			"method": "workspace/attach",
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32601);
	}

	#[test]
	fn tools_list_names_the_control_surface() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 1,
			"method": "tools/list",
		}))
		.unwrap();
		let names: Vec<&str> = response["result"]["tools"]
			.as_array()
			.unwrap()
			.iter()
			.map(|tool| tool["name"].as_str().unwrap())
			.collect();
		assert_eq!(
			names,
			[
				"list_devices",
				"control",
				"snapshot",
				"screenshot",
				"read_logs",
				"devtools_sessions",
				"inspect_tree",
				"inspect_node",
				"explain_styles",
				"query_cache",
				"navigate",
				"highlight",
				"set_state",
				"runtime_errors",
				"performance",
				"inspect_reactive_graph",
				"why_rendered",
				"flight_recorder",
				"review_status",
				"review_wait",
				"review_act",
				"review_plan",
				"trace_list",
				"trace_show",
				"trace_replay",
				"trace_inspect",
				"crashes",
				"cloud_estimate",
				"cloud_deploy",
				"cloud_status",
				"cloud_logs",
				"cloud_secrets_list",
				"cloud_test_status",
				"cloud_invite_redeem",
				"cloud_env_wake",
				"cloud_billing_status",
				"cloud_billing_solana_prepare",
				"cloud_billing_solana_verify",
				"cloud_billing_solana_cancel_prepare",
				"cloud_billing_solana_resume_prepare",
				"db_check",
				"verify_live_site",
				"verify_deployment_policy",
				"audit_project_safety",
				"verify_receipt",
				"verify_trust_score",
				"cms_audit",
				"cms_list",
				"cms_get",
				"cms_set_draft",
				"cms_publish",
				"cms_rollback",
				"cms_search",
				"cms_diff",
				"cms_history",
				"cms_create_preview_url",
				"cms_release_publish",
				"cms_redirect_add",
			]
		);
		// The control tool carries the document schema, so clients validate
		// journeys before sending them.
		let schema = &response["result"]["tools"][1]["inputSchema"];
		assert_eq!(schema["title"], "leptoskit control document");
		assert!(schema["$defs"]["Step"].is_object());
	}

	/// A minimal W3C driver: one reply per request, over a real socket.
	fn fake_driver(replies: Vec<(&'static str, Value)>) -> (String, std::thread::JoinHandle<()>) {
		use std::io::BufRead;
		use std::io::BufReader;
		use std::io::Read;
		use std::io::Write;
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		listener.set_nonblocking(true).unwrap();
		let endpoint = format!("http://{}", listener.local_addr().unwrap());
		let handle = std::thread::spawn(move || {
			for (expected, value) in replies {
				let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
				let mut stream = loop {
					match listener.accept() {
						Ok((stream, _)) => break stream,
						Err(error)
							if error.kind() == std::io::ErrorKind::WouldBlock
								&& std::time::Instant::now() < deadline =>
						{
							std::thread::sleep(std::time::Duration::from_millis(5));
						}
						Err(error) => panic!("expected {expected}: {error}"),
					}
				};

				stream.set_nonblocking(false).unwrap();
				let mut reader = BufReader::new(&stream);
				let mut first = String::new();
				reader.read_line(&mut first).unwrap();
				assert!(
					first.contains(expected),
					"{first} should contain {expected}"
				);
				let mut length = 0;
				loop {
					let mut line = String::new();
					reader.read_line(&mut line).unwrap();
					if line == "\r\n" {
						break;
					}
					if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
						length = value.trim().parse().unwrap();
					}
				}

				let mut bytes = vec![0; length];
				if length > 0 {
					reader.read_exact(&mut bytes).unwrap();
				}

				let body = json!({"value": value}).to_string();
				write!(
					stream,
					"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \
					 {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				)
				.unwrap();
			}
		});
		(endpoint, handle)
	}

	fn png() -> Vec<u8> {
		let mut bytes = Vec::new();
		{
			let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
			encoder.set_color(png::ColorType::Rgb);
			encoder
				.write_header()
				.unwrap()
				.write_image_data(&[255, 0, 0, 0, 255, 0])
				.unwrap();
		}
		bytes
	}

	#[test]
	fn tools_run_whole_documents_and_return_screenshots() {
		use base64::Engine;
		let bytes = png();
		let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
		let replies = |encoded: String| {
			vec![
				("GET /status ", json!({"ready": true})),
				("POST /session ", json!({"sessionId": "s"})),
				("POST /session/s/timeouts ", Value::Null),
				("POST /session/s/url ", Value::Null),
				("GET /session/s/screenshot ", json!(encoded)),
				("DELETE /session/s ", Value::Null),
			]
		};
		let (endpoint, server) = fake_driver(replies(encoded.clone()));
		let outcome = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 9,
			"method": "tools/call",
			"params": {
				"name": "control",
				"arguments": {
					"target": {
						"kind": "web",
						"url": "http://127.0.0.1:1/",
						"endpoint": endpoint,
					},
					"steps": [{"action": "screenshot", "label": "tool"}],
				},
			},
		}))
		.unwrap();
		assert_eq!(outcome["result"]["isError"], false);
		let content = &outcome["result"]["content"];
		let said = content[0]["text"].as_str().unwrap();
		assert!(said.starts_with("1. screenshot: "), "{said}");
		assert!(said.contains("original: 2x1"), "{said}");
		assert_eq!(content[1]["data"], json!(encoded));

		let (endpoint, screenshot_server) = fake_driver(replies(encoded));
		let shot = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 10,
			"method": "tools/call",
			"params": {
				"name": "screenshot",
				"arguments": {
					"kind": "web",
					"url": "http://127.0.0.1:1/",
					"endpoint": endpoint,
					"label": "inline",
				},
			},
		}))
		.unwrap();
		assert_eq!(shot["result"]["content"][0]["type"], "image");
		assert_eq!(shot["result"]["content"][0]["mimeType"], "image/png");
		let image = shot["result"]["content"][0]["data"].as_str().unwrap();
		assert_eq!(
			base64::engine::general_purpose::STANDARD
				.decode(image)
				.unwrap(),
			bytes
		);
		let summary = shot["result"]["content"][1]["text"].as_str().unwrap();
		assert!(summary.contains("original: 2x1"), "{summary}");

		assert!(summary.contains("returned: 2x1"), "{summary}");
		assert!(
			summary.contains("multiply x by 1.0000 and y by 1.0000"),
			"{summary}"
		);
		let path = summary.lines().next().unwrap();
		std::fs::remove_file(path).unwrap();

		server.join().unwrap();
		screenshot_server.join().unwrap();
	}

	#[tokio::test]
	async fn the_http_transport_answers_posts_and_refuses_get() {
		use axum::http::Request;
		use axum::http::StatusCode;
		use tower::ServiceExt;

		let app = http_router(allowed_hosts("127.0.0.1", 7331), TEST_TOKEN, dispatch);
		let ping = app
			.clone()
			.oneshot(
				Request::post("/")
					.header("host", "127.0.0.1:7331")
					.header("authorization", TEST_TOKEN_HEADER)
					.header("content-type", "application/json")
					.body(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_owned())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(ping.status(), StatusCode::OK);
		// Streamable HTTP clients reject anything that is not JSON or an event
		// stream. `(StatusCode, String)` is `text/plain`, so every tool call
		// fails in those clients before the body is read.
		assert_eq!(
			ping.headers()
				.get("content-type")
				.and_then(|value| value.to_str().ok()),
			Some("application/json")
		);
		let body = axum::body::to_bytes(ping.into_body(), 4096).await.unwrap();
		assert!(
			std::str::from_utf8(&body)
				.unwrap()
				.contains(r#""result":{}"#)
		);

		let notification = app
			.clone()
			.oneshot(
				Request::post("/")
					.header("host", "localhost:7331")
					.header("authorization", TEST_TOKEN_HEADER)
					.header("content-type", "application/json")
					.body(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_owned())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(notification.status(), StatusCode::ACCEPTED);

		let malformed = app
			.clone()
			.oneshot(
				Request::post("/")
					.header("host", "[::1]:7331")
					.header("authorization", TEST_TOKEN_HEADER)
					.header("content-type", "application/json")
					.body("not json".to_owned())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

		let get = app
			.oneshot(
				Request::get("/")
					.header("host", "127.0.0.1:7331")
					.header("authorization", TEST_TOKEN_HEADER)
					.body(axum::body::Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);
	}

	#[tokio::test]
	async fn the_http_transport_refuses_what_a_web_page_can_send() {
		use axum::http::Request;
		use axum::http::StatusCode;
		use tower::ServiceExt;

		let app = http_router(allowed_hosts("127.0.0.1", 7331), TEST_TOKEN, dispatch);
		let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
		let send = |request: Request<String>| {
			let app = app.clone();
			async move { app.oneshot(request).await.unwrap().status() }
		};

		// A page's `fetch(..., {mode: "no-cors"})` carries its Origin.
		let cross_origin = Request::post("/")
			.header("host", "127.0.0.1:7331")
			.header("authorization", TEST_TOKEN_HEADER)
			.header("origin", "https://attacker.example")
			.header("content-type", "application/json")
			.body(ping.to_owned())
			.unwrap();
		assert_eq!(send(cross_origin).await, StatusCode::FORBIDDEN);

		// A form post, or a text/plain body: the requests a browser sends
		// without asking first.
		for kind in ["text/plain", "application/x-www-form-urlencoded"] {
			let simple = Request::post("/")
				.header("host", "127.0.0.1:7331")
				.header("authorization", TEST_TOKEN_HEADER)
				.header("content-type", kind)
				.body(ping.to_owned())
				.unwrap();
			assert_eq!(send(simple).await, StatusCode::UNSUPPORTED_MEDIA_TYPE);
		}

		// A DNS name rebound to loopback still names itself in Host.
		let rebound = Request::post("/")
			.header("host", "attacker.example:7331")
			.header("authorization", TEST_TOKEN_HEADER)
			.header("content-type", "application/json")
			.body(ping.to_owned())
			.unwrap();
		assert_eq!(send(rebound).await, StatusCode::FORBIDDEN);

		let fetch_metadata = Request::post("/")
			.header("host", "127.0.0.1:7331")
			.header("authorization", TEST_TOKEN_HEADER)
			.header("sec-fetch-site", "cross-site")
			.header("content-type", "application/json")
			.body(ping.to_owned())
			.unwrap();
		assert_eq!(send(fetch_metadata).await, StatusCode::FORBIDDEN);
	}

	#[tokio::test]
	async fn the_http_transport_refuses_requests_without_its_bearer_token() {
		use axum::http::Request;
		use axum::http::StatusCode;
		use std::sync::atomic::Ordering;
		use tower::ServiceExt;

		let app = http_router(
			allowed_hosts("127.0.0.1", 7331),
			TEST_TOKEN,
			counting_dispatch,
		);
		let send = |authorization: Option<&'static str>| {
			let app = app.clone();
			let mut request = Request::post("/")
				.header("host", "127.0.0.1:7331")
				.header("content-type", "application/json")
				.body(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_owned())
				.unwrap();

			if let Some(authorization) = authorization {
				request.headers_mut().insert(
					axum::http::header::AUTHORIZATION,
					authorization.parse().unwrap(),
				);
			}

			async move {
				let response = app.oneshot(request).await.unwrap();
				let status = response.status();
				let body = axum::body::to_bytes(response.into_body(), 4096)
					.await
					.unwrap();
				(status, body)
			}
		};

		// No token, a wrong token, and a truncated token are all refused
		// before the dispatcher runs.
		for authorization in [
			None,
			Some("Bearer not-the-token"),
			Some("Bearer test-mcp-http-toke"),
		] {
			let (status, body) = send(authorization).await;
			assert_eq!(status, StatusCode::UNAUTHORIZED, "{authorization:?}");
			assert!(std::str::from_utf8(&body).unwrap().contains("bearer token"));
		}
		assert_eq!(DISPATCHED.load(Ordering::SeqCst), 0);

		// The stored token reaches the dispatcher.
		let (status, body) = send(Some(TEST_TOKEN_HEADER)).await;
		assert_eq!(status, StatusCode::OK);
		assert!(
			std::str::from_utf8(&body)
				.unwrap()
				.contains(r#""counted":true"#)
		);
		assert_eq!(DISPATCHED.load(Ordering::SeqCst), 1);
	}

	#[test]
	fn the_http_token_is_stored_once_in_a_private_file() {
		let root = tempfile::tempdir().unwrap();
		let path = root.path().join("leptoskit").join("mcp-http.token");

		// Nothing stored yet; a write creates the directory and the file.
		assert!(stored_token(&path).unwrap().is_none());
		write_token(&path, "generated").unwrap();

		// A second transport keeps the stored token instead of replacing it.
		write_token(&path, "another").unwrap();
		assert_eq!(stored_token(&path).unwrap().as_deref(), Some("generated"));

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt as _;

			assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
			let directory = path.parent().unwrap();
			assert_eq!(
				directory.metadata().unwrap().permissions().mode() & 0o777,
				0o700
			);

			// A file widened after the fact is refused, not read.
			std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
			assert!(stored_token(&path).is_err());
		}
	}

	#[test]
	fn the_http_transport_answers_the_hosts_it_is_bound_to() {
		let loopback = allowed_hosts("127.0.0.1", 7331).unwrap();
		assert!(loopback.contains(&"localhost:7331".to_owned()));
		assert!(!loopback.iter().any(|host| host.contains("example")));

		let lan = allowed_hosts("192.168.1.20", 7331).unwrap();
		assert!(lan.contains(&"192.168.1.20:7331".to_owned()));
		assert_eq!(
			allowed_hosts("::1", 9000).unwrap().last().unwrap(),
			"[::1]:9000"
		);
		assert_eq!(allowed_hosts("0.0.0.0", 7331), None);
	}

	#[test]
	fn the_screenshot_schema_resolves_every_ref() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 1,
			"method": "tools/list",
		}))
		.unwrap();
		let tools = response["result"]["tools"].as_array().unwrap();
		let screenshot = tools
			.iter()
			.find(|tool| tool["name"] == "screenshot")
			.expect("screenshot");
		let schema = &screenshot["inputSchema"];
		fn resolve(root: &Value, node: &Value) {
			if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
				let mut cursor = root;

				for part in reference.trim_start_matches("#/").split('/') {
					cursor = cursor.get(part).unwrap_or(&Value::Null);
				}

				assert!(
					!cursor.is_null(),
					"{reference} does not resolve inside the screenshot schema"
				);
			}

			match node {
				Value::Array(items) => {
					for item in items {
						resolve(root, item);
					}
				}
				Value::Object(fields) => {
					for (key, value) in fields {
						if key != "$ref" {
							resolve(root, value);
						}
					}
				}
				_ => {}
			}
		}
		resolve(schema, schema);
		assert!(
			schema.to_string().contains("label"),
			"the capture's label has to be part of the tool schema"
		);

		assert!(
			schema.to_string().contains("max_edge"),
			"max_edge has to be part of the screenshot schema"
		);

		let snapshot = tools
			.iter()
			.find(|tool| tool["name"] == "snapshot")
			.expect("snapshot");
		let snap_schema = &snapshot["inputSchema"];
		resolve(snap_schema, snap_schema);

		for field in ["interactive", "depth", "unchanged_since", "driver"] {
			assert!(
				snap_schema.to_string().contains(field),
				"{field} missing from snapshot schema"
			);
		}
	}

	#[test]
	fn list_devices_answers_with_the_inventory() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 34,
			"method": "tools/call",
			"params": {"name": "list_devices", "arguments": {"local": true}},
		}))
		.unwrap();
		let text = response["result"]["content"][0]["text"].as_str().unwrap();
		let inventory: Value = serde_json::from_str(text).unwrap();
		assert_ne!(inventory["devices"], json!([]));

		// Combining local: true with remotes is rejected.
		let bad = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 35,
			"method": "tools/call",
			"params": {
				"name": "list_devices",
				"arguments": {"local": true, "remotes": ["studio"]},
			},
		}))
		.unwrap();
		assert_eq!(bad["error"]["code"], -32602);

		// Passing a URL as a remote name is rejected.
		let url_rejected = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 36,
			"method": "tools/call",
			"params": {
				"name": "read_logs",
				"arguments": {
					"kind": "android",
					"device": "emulator-5554",
					"remote": "ssh://evil",
				},
			},
		}))
		.unwrap();
		assert_eq!(url_rejected["error"]["code"], -32602);
	}

	#[test]
	fn screenshots_of_session_targets_choose_the_session_step() {
		let shot = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 33,
			"method": "tools/call",
			"params": {
				"name": "screenshot",
				"arguments": {
					"kind": "macos",
					"application": {"kind": "identifier", "value": "dev.app"},
					// No driver listens, and the session's readiness loop
					// otherwise waits out the whole startup budget.
					"startup_seconds": 1,
				},
			},
		}))
		.unwrap();
		// The document runs, fails for want of a driver, and reports the
		// outcome — through the session step, not the device camera.
		assert_eq!(shot["result"]["isError"], true);
		let said = shot["result"]["content"][0]["text"].as_str().unwrap();
		assert!(said.starts_with("1. screenshot: failed: "), "{said}");
	}

	#[test]
	fn failing_documents_report_is_errors() {
		// A document that parses but whose step fails against a bogus device:
		// the reply is a result with isError set, not a protocol error.
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 31,
			"method": "tools/call",
			"params": {
				"name": "control",
				"arguments": {
					"target": {
						"kind": "ios_simulator",
						"device": "00000000-0000-0000-0000-000000000000",
					},
					"steps": [{"action": "boot"}],
				},
			},
		}))
		.unwrap();
		assert_eq!(response["result"]["isError"], true);
		let said = response["result"]["content"][0]["text"].as_str().unwrap();
		assert!(said.starts_with("1. boot: failed: "), "{said}");

		// A screenshot that cannot be taken reports its outcome the same way.
		let shot = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 32,
			"method": "tools/call",
			"params": {
				"name": "screenshot",
				"arguments": {
					"kind": "ios_simulator",
					"device": "00000000-0000-0000-0000-000000000000",
					"label": "nothing",
				},
			},
		}))
		.unwrap();
		assert_eq!(shot["result"]["isError"], true);
		assert_eq!(shot["result"]["content"][0]["type"], "text");
	}

	#[test]
	fn a_busy_device_does_not_hold_up_other_messages() {
		let waiting = json!({
			"jsonrpc": "2.0",
			"id": "slow",
			"method": "tools/call",
			"params": {
				"name": "control",
				"arguments": {
					"target": {"kind": "web", "url": "http://127.0.0.1:1/"},
					"steps": [{"action": "wait", "milliseconds": 300}],
				},
			},
		});
		let ping = json!({"jsonrpc": "2.0", "id": "quick", "method": "ping"});
		let mut output = Vec::new();
		serve(format!("{waiting}\n{ping}\n").as_bytes(), &mut output).unwrap();

		let answered: Vec<Value> = String::from_utf8(output)
			.unwrap()
			.lines()
			.map(|line| serde_json::from_str::<Value>(line).unwrap()["id"].clone())
			.collect();
		assert_eq!(answered, ["quick", "slow"]);
	}

	#[test]
	fn tools_call_without_parameters_is_rejected() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 8,
			"method": "tools/call",
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32602);
	}

	#[test]
	fn stdio_answers_one_response_per_line_and_swallows_notifications() {
		let input = "not json\n".to_owned()
			+ r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
			+ "\n" + r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#
			+ "\n\n";
		let mut output = Vec::new();
		serve(std::io::Cursor::new(input), &mut output).unwrap();
		let lines: Vec<&str> = std::str::from_utf8(&output).unwrap().lines().collect();
		assert_eq!(lines.len(), 2, "{lines:?}");
		assert!(lines[0].contains("-32700"));
		assert!(lines[1].contains(r#""result":{}"#));
	}

	#[test]
	fn calling_an_unknown_tool_is_an_invalid_params_error() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 3,
			"method": "tools/call",
			"params": {"name": "teleport", "arguments": {}},
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32602);
	}

	#[test]
	fn control_rejects_documents_that_do_not_parse() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 4,
			"method": "tools/call",
			"params": {"name": "control", "arguments": {"target": {"kind": "web"}}},
		}))
		.unwrap();
		// The target is missing its url; parse fails before the run starts.
		assert_eq!(response["error"]["code"], -32602);
	}

	#[test]
	fn read_logs_rejects_a_browser_and_reports_a_missing_device() {
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 11,
			"method": "tools/call",
			"params": {"name": "read_logs", "arguments": {"kind": "web", "device": "x"}},
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32602);
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 12,
			"method": "tools/call",
			"params": {"name": "read_logs", "arguments": {"device": "emulator-5554"}},
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32602);
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 13,
			"method": "tools/call",
			"params": {
				"name": "read_logs",
				"arguments": {"kind": "android", "device": "no-such-serial", "tail": 5},
			},
		}))
		.unwrap();
		assert_eq!(response["result"]["isError"], true);
		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 14,
			"method": "tools/call",
			"params": {
				"name": "read_logs",
				"arguments": {"kind": "ios_simulator", "device": "UDID"},
			},
		}))
		.unwrap();
		assert_eq!(response["result"]["isError"], true);

		let response = dispatch(&json!({
			"jsonrpc": "2.0",
			"id": 15,
			"method": "tools/call",
			"params": {"name": "read_logs", "arguments": {"kind": "android", "device": " "}},
		}))
		.unwrap();
		assert_eq!(response["error"]["code"], -32602);
	}
}
