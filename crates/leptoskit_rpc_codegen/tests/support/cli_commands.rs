//! App commands and legacy RPC clients share one generator and transport.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use super::cli_auth::{Request, request};

use leptoskit_rpc_codegen::{
	AgentEffect, AgentOperation, ApiKind, AppCliParts, CliCommands, CliUpdates, GenerateOptions,
	Generated, HttpInput, Scaffold, TargetLanguage,
};
use serde_json::{Value, json};

fn app_spec() -> super::ApiSpec {
	let mut spec = super::spec();
	spec.servers = vec!["https://example.invalid".to_owned()];
	let mut read = super::api_function("search_notes", "POST", HttpInput::Json);
	"/rpc/search_notes".clone_into(&mut read.path);
	read.kind = ApiKind::Query;
	"Find notes by title.".clone_into(&mut read.docs);
	read.scopes = vec!["notes:read".to_owned()];
	read.params = vec![
		super::param("title", "Text to find.", json!({"type":"string"}), true),
		super::param(
			"max_results",
			"Maximum matches.",
			json!({"type":"integer"}),
			false,
		),
	];
	read.output_schema = json!({"type":"string"});
	read.agent = Some(AgentOperation {
		cli: true,
		mcp: true,
		group: Some("notes".to_owned()),
		verb: "find".to_owned(),
		effect: AgentEffect::Read,
		confirm: None,
	});

	let mut write = read.clone();
	"add_note".clone_into(&mut write.name);
	"/rpc/add_note".clone_into(&mut write.path);
	write.kind = ApiKind::Mutation;
	"Add a note.".clone_into(&mut write.docs);
	write.params.truncate(1);
	"Title for the new note.".clone_into(&mut write.params[0].docs);
	write.scopes = vec!["notes:write".to_owned()];
	let agent = write.agent.as_mut().unwrap();
	"add".clone_into(&mut agent.verb);
	agent.effect = AgentEffect::Write;
	spec.functions.extend([read, write]);
	spec
}

fn app() -> Generated {
	app_spec()
		.generate_app_cli(&GenerateOptions::new(TargetLanguage::Cli, "todos-cli"))
		.unwrap()
}

#[test]
fn only_selected_operations_and_reachable_schemas_ship() {
	let generated = app();
	let source = |path: &str| {
		&generated
			.files
			.iter()
			.find(|file| file.path == Path::new(path))
			.unwrap()
			.contents
	};
	let main = source("src/main.rs");
	let parsed = syn::parse_file(main).unwrap();
	let metadata = parsed
		.items
		.iter()
		.find_map(|item| {
			let syn::Item::Const(item) = item else {
				return None;
			};
			if item.ident != "OPERATIONS" {
				return None;
			}

			let syn::Expr::Lit(literal) = &*item.expr else {
				return None;
			};
			let syn::Lit::Str(text) = &literal.lit else {
				return None;
			};
			serde_json::from_str::<Value>(&text.value()).ok()
		})
		.unwrap();
	let operations = metadata["operations"].as_array().unwrap();
	assert_eq!(operations.len(), 2);
	assert_eq!(operations[0]["id"], "search_notes");

	assert_eq!(operations[0]["path"], json!(["notes", "find"]));
	assert_eq!(operations[0]["input_schema"]["required"], json!(["title"]));
	assert_eq!(operations[0]["flags"]["max_results"], "--max-results");
	assert_eq!(operations[0]["output_schema"], json!({"type":"string"}));
	assert_eq!(operations[1]["risk"], "write");
	assert_eq!(operations[1]["scopes"], json!(["notes:write"]));
	assert!(main.contains("todos-cli notes find --title='example'"));
	assert!(main.contains("api.search_notes(title, max_results)"));

	assert!(main.contains("api.with_idempotency_key(key)"));
	assert!(main.contains("notes:write"));
	assert!(!main.contains("list-todos"));
	assert!(!source("src/api/mod.rs").contains("list_todos"));
	assert!(!source("src/api/models.rs").contains("TodoFilter"));
	assert!(!main.contains("todo-room-join"));
	assert!(source("SKILL.md").contains("todos-cli discover"));
}

#[test]
fn builtins_and_flags_clear_published_names() {
	let mut spec = super::spec();
	spec.functions = [
		"discover",
		"discover2",
		"describe",
		"completions",
		"help",
		"fooBar",
		"foo_bar",
	]
	.into_iter()
	.map(|name| super::api_function(name, "POST", HttpInput::Json))
	.collect();
	spec.functions[0].params = ["input_json", "idempotency_key", "json", "non_interactive"]
		.into_iter()
		.map(|name| super::param(name, "", json!({"type":"string"}), false))
		.collect();
	let generated = spec.generate(&GenerateOptions::new(TargetLanguage::Cli, "todos-cli"));
	let main = &generated
		.files
		.iter()
		.find(|file| file.path == Path::new("src/main.rs"))
		.unwrap()
		.contents;
	syn::parse_file(main).unwrap();
	for name in [
		"discover3",
		"describe2",
		"completions2",
		"help2",
		"foo-bar2",
	] {
		assert!(
			main.contains(&format!("#[command(name = \"{name}\")]")),
			"{name}"
		);
	}
	for flag in [
		"input-json2",
		"idempotency-key2",
		"json2",
		"non-interactive2",
	] {
		assert!(main.contains(&format!("long = \"{flag}\"")), "{flag}");
	}
}

#[test]
fn signed_downloads_reserve_update_only_when_enabled() {
	let options = GenerateOptions::new(TargetLanguage::Cli, "todos-cli");
	let pinned = |spec: &super::ApiSpec| {
		spec.generate_app_cli_with(
			&options,
			AppCliParts {
				updates: Some(CliUpdates {
					app: "notes",
					public_key: &"01".repeat(32),
					default_manifest: None,
				}),
				..AppCliParts::default()
			},
		)
	};
	let mut spec = app_spec();
	for generated in [
		spec.generate(&options),
		spec.generate_app_cli(&options).unwrap(),
	] {
		assert!(generated.files.iter().all(|f| {
			f.path != Path::new("src/update.rs")
				&& f.path != Path::new("build.rs")
				&& !f.contents.contains("update::Options")
				&& !f.contents.contains("update_failed")
		}));
	}
	for (group, verb, conflict) in [
		(Some("notes"), "update", false),
		(None, "update", true),
		(Some("update"), "find", true),
	] {
		let agent = spec
			.functions
			.iter_mut()
			.find(|f| f.name == "search_notes")
			.unwrap()
			.agent
			.as_mut()
			.unwrap();
		agent.group = group.map(str::to_owned);
		verb.clone_into(&mut agent.verb);
		spec.generate_app_cli(&options).unwrap();
		assert_eq!(pinned(&spec).is_err(), conflict);
	}
}

#[test]
fn an_apps_own_commands_join_only_when_it_has_some() {
	let options = GenerateOptions::new(TargetLanguage::Cli, "todos-cli");
	let spec = app_spec();
	let own = spec
		.generate_app_cli_with(
			&options,
			AppCliParts {
				commands: Some(CliCommands {
					package: "todos-commands",
					path: "../commands",
				}),
				..AppCliParts::default()
			},
		)
		.unwrap();
	let source = |generated: &Generated, path: &str| {
		generated
			.files
			.iter()
			.find(|file| file.path == Path::new(path))
			.unwrap()
			.contents
			.clone()
	};
	let main = source(&own, "src/main.rs");
	syn::parse_file(&main).unwrap();
	syn::parse_file(&source(&own, "src/ux.rs")).unwrap();
	assert!(main.contains("#[command(flatten)]\n\tApp(app_commands::Commands),"));
	// An argument of theirs called `profile` is not the program's `--profile`.
	assert!(main.contains("id = \"cli.profile\", long = \"profile\", value_name = \"PROFILE\""));
	// They run before the runtime and the client that server calls need.
	assert!(main.find("command.run()").unwrap() < main.find("tokio::runtime").unwrap());

	let manifest: toml::Table = source(&own, "Cargo.toml").parse().unwrap();
	assert_eq!(
		manifest["dependencies"]["app_commands"],
		toml::Value::Table(toml::toml! { package = "todos-commands" path = "../commands" })
	);
	assert_eq!(
		manifest["profile"]["release"]["package"]["clap_builder"]["debug-assertions"].as_bool(),
		Some(true)
	);
	assert!(source(&own, "SKILL.md").contains("todos-cli --help"));

	for file in &spec.generate_app_cli(&options).unwrap().files {
		for own in [
			"app_commands",
			"command_failed",
			"debug-assertions",
			"id = \"cli.",
			"of its own",
		] {
			assert!(
				!file.contents.contains(own),
				"{own}: {}",
				file.path.display()
			);
		}
	}
}

#[test]
fn app_commands_reserve_offline_entry_points_only_at_the_root() {
	let generate = |group: Option<&str>, verb: &str| {
		let mut spec = app_spec();
		let read = spec
			.functions
			.iter_mut()
			.find(|f| f.name == "search_notes")
			.unwrap();
		let agent = read.agent.as_mut().unwrap();
		agent.group = group.map(str::to_owned);
		verb.clone_into(&mut agent.verb);
		spec.generate_app_cli(&GenerateOptions::new(TargetLanguage::Cli, "todos-cli"))
	};

	for name in ["snapshot", "discover", "describe", "completions"] {
		generate(Some("notes"), name).unwrap();

		for result in [generate(None, name), generate(Some(name), "find")] {
			let error = result.unwrap_err().to_string();
			assert!(
				error.contains("search_notes") && error.contains(name),
				"{error}"
			);
		}
	}
}

fn serve(listener: &TcpListener, requests: &Sender<Request>) {
	for stream in listener.incoming() {
		let mut stream = stream.unwrap();
		let request = request(&stream);

		if request.path == "/stop" {
			break;
		}

		assert_eq!(request.method, "POST");
		let body: Value = serde_json::from_str(&request.body).unwrap();

		let status = match body["title"].as_str().unwrap() {
			"expired" => 401,
			"denied" => 403,
			"failure" => 500,
			_ => 200,
		};

		requests.send(request).unwrap();
		let response = if status == 200 {
			r#""ok""#
		} else {
			"private-credential"
		};

		write!(
			stream,
			"HTTP/1.1 {status} RPC\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{response}"
		)
		.unwrap();
	}
}

struct Cli<'a> {
	binary: &'a Path,
	config: &'a Path,
	origin: &'a str,
}

impl Cli<'_> {
	fn run(&self, args: &[&str], input: &str, token: bool, status: i32) -> String {
		let mut command = Command::new(self.binary);
		command
			.current_dir(self.config)
			.env("XDG_CONFIG_HOME", self.config)
			.env("TODOS_CLI_TOKEN_ORIGIN", self.origin)
			.env_remove("TODOS_CLI_TOKEN")
			.args(["--server-url", self.origin])
			.args(args)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());

		if token {
			command.env("TODOS_CLI_TOKEN", "private-credential");
		}

		let mut child = command.spawn().unwrap();
		child
			.stdin
			.take()
			.unwrap()
			.write_all(input.as_bytes())
			.unwrap();
		let output = child.wait_with_output().unwrap();
		let stdout = String::from_utf8(output.stdout).unwrap();

		let stderr = String::from_utf8(output.stderr).unwrap();
		assert!(!stdout.contains("private-") && !stderr.contains("private-"));
		assert_eq!(
			output.status.code(),
			Some(status),
			"{args:?}: {stdout} {stderr}"
		);

		if status == 0 {
			return stdout;
		}

		assert!(stdout.is_empty());
		let error: Value = serde_json::from_str(&stderr).unwrap();
		assert_eq!(error["ok"], false);
		error["error"]["code"].as_str().unwrap().to_owned()
	}

	fn json(&self, args: &[&str]) -> Value {
		serde_json::from_str(&self.run(args, "", true, 0)).unwrap()
	}
}

fn offline(cli: &Cli<'_>) {
	let help = cli.run(&["notes", "find", "--help"], "", true, 0);
	for text in [
		"Text to find",
		"string",
		"required",
		"Maximum matches",
		"integer",
		"optional",
		"notes:read",
		"Example:",
		"--watch",
	] {
		assert!(help.contains(text), "{text}: {help}");
	}
	assert!(
		cli.run(&["notes", "add", "--help"], "", true, 0)
			.contains("Warning:")
	);
	let discovery = cli.json(&["discover"]);
	let operations = discovery["operations"].as_array().unwrap();
	assert_eq!(operations.len(), 2);
	let read = &operations[0];
	assert_eq!(read["id"], "search_notes");

	assert_eq!(read["risk"], "read");
	assert_eq!(operations[1]["id"], "add_note");
	assert_eq!(operations[1]["risk"], "write");
	assert_eq!(read["input_schema"]["required"], json!(["title"]));
	assert_eq!(read["output_schema"], json!({"type": "string"}));
	assert_eq!(read["flags"]["max_results"], "--max-results");
	assert_eq!(
		read["examples"][0],
		"todos-cli notes find --title='example'"
	);
	assert_eq!(cli.json(&["describe", "notes", "find"])["operation"], *read);

	assert_eq!(cli.json(&["describe", "search_notes"])["operation"], *read);
	let full = cli.json(&["snapshot", "notes", "find"]);
	assert_eq!(full["commands"][0]["path"], json!(["notes", "find"]));
	assert_eq!(
		full,
		cli.json(&["snapshot", "--view", "full", "notes", "find"])
	);
	assert_eq!(full, cli.json(&["notes", "find", "--snapshot"]));
	let light = cli.json(&["snapshot", "--view", "light", "notes", "find"]);
	assert!(light["commands"][0].get("summary").is_none());
	assert!(light["commands"][0].get("options").is_some());
	let index = cli.json(&["snapshot", "notes", "--view", "index"]);
	assert_eq!(index["commands"][0]["path"], json!(["notes"]));
	assert!(index["commands"][0].get("options").is_none());
	assert!(
		cli.run(&["completions", "bash"], "", true, 0)
			.contains("notes")
	);
	assert!(cli.config.read_dir().unwrap().next().is_none());
}

const FIND: &[&str] = &["--json", "--non-interactive", "notes", "find"];

fn local_errors(cli: &Cli<'_>) {
	fn find<'a>(args: &[&'a str]) -> Vec<&'a str> {
		[FIND, args].concat()
	}
	assert_eq!(
		cli.run(&find(&["--title", "test"]), "", false, 3),
		"authentication_required"
	);
	assert_eq!(
		cli.run(&["--json", "login"], "", false, 3),
		"authentication_required"
	);
	let stdin = &["--input-json", "-"][..];
	for (args, input) in [
		(&[][..], ""),
		(stdin, "[]"),
		(stdin, r#"{"title":1}"#),
		(stdin, r#"{"title":"t","private-unknown":1}"#),
		(stdin, r#"{"max_results":1}"#),
		(&["--input-json", "-", "--title", "x"], r#"{"title":"x"}"#),
		(&["--title", "x", "--max-results", "private-argument"], ""),
		(&["--title", "x", "--idempotency-key", "private-key"], ""),
	] {
		assert_eq!(cli.run(&find(args), input, true, 2), "invalid_input");
	}
}

fn calls(cli: &Cli<'_>, requests: &Receiver<Request>) {
	let check = |path: &str, key: Option<&str>, body: Value| {
		let request = requests.try_recv().unwrap();
		assert_eq!(request.path, path);
		assert_eq!(request.auth.as_deref(), Some("Bearer private-credential"));
		assert_eq!(request.key.as_deref(), key);
		assert_eq!(serde_json::from_str::<Value>(&request.body).unwrap(), body);
	};
	let search = "/rpc/search_notes";
	assert_eq!(cli.json(&["notes", "find", "--title=example"]), "ok");
	check(search, None, json!({"title":"example"}));

	for spelling in ["A note", r#""A note""#] {
		let args = [FIND, &["--title", spelling]].concat();
		assert_eq!(cli.json(&args), json!({"ok":true,"result":"ok"}));
		check(search, None, json!({"title":"A note"}));
	}

	let payload = json!({"title":"from file","max_results":0});
	let input = payload.to_string();
	std::fs::write(cli.config.join("args.json"), &input).unwrap();

	for (source, stdin) in [("@args.json", ""), ("-", input.as_str())] {
		cli.run(&[FIND, &["--input-json", source]].concat(), stdin, true, 0);
		check(search, None, payload.clone());
	}

	cli.run(
		&[
			"notes",
			"add",
			"--title",
			"new",
			"--idempotency-key",
			"unique-1",
		],
		"",
		true,
		0,
	);
	check("/rpc/add_note", Some("unique-1"), json!({"title":"new"}));
	for (title, status, code) in [
		("expired", 3, "authentication_required"),
		("denied", 4, "forbidden"),
		("failure", 5, "rpc_failed"),
	] {
		let args = [FIND, &["--title", title]].concat();
		assert_eq!(cli.run(&args, "", true, status), code);
		check(search, None, json!({"title":title}));
	}
}

#[test]
#[ignore = "builds a generated CLI against the registry and runs a loopback RPC server"]
fn generated_app_commands() {
	let directory = tempfile::tempdir().unwrap();
	let dir = directory.path();
	app().write_to(dir, Scaffold::Full).unwrap();
	assert!(
		Command::new("cargo")
			.args(["build", "--quiet"])
			.current_dir(dir)
			.status()
			.unwrap()
			.success()
	);

	let config = tempfile::tempdir().unwrap();
	let listener = TcpListener::bind("127.0.0.1:0").unwrap();
	let addr = listener.local_addr().unwrap();
	let (sender, requests) = mpsc::channel();
	let server = std::thread::spawn(move || serve(&listener, &sender));
	let cli = Cli {
		binary: &dir.join("target/debug/todos-cli"),
		config: config.path(),
		origin: &format!("http://{addr}"),
	};
	offline(&cli);
	assert_eq!(requests.try_recv().unwrap_err(), TryRecvError::Empty);

	local_errors(&cli);
	assert_eq!(requests.try_recv().unwrap_err(), TryRecvError::Empty);
	calls(&cli, &requests);
	write!(
		TcpStream::connect(addr).unwrap(),
		"GET /stop HTTP/1.1\r\n\r\n"
	)
	.unwrap();
	server.join().unwrap();
	assert_eq!(requests.try_recv().unwrap_err(), TryRecvError::Disconnected);
}
