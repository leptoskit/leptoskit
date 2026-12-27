//! Drive the generated command against a loopback JSON RPC endpoint.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use leptoskit_rpc_codegen::{
	AgentEffect, AgentOperation, ApiKind, GenerateOptions, Generated, HttpInput, Scaffold,
	TargetLanguage,
};
use serde_json::{Value, json};

const ID: &str = "0123456789abcdef0123456789abcdef";
const SECRET: &str = "private-title";
const TOKEN: &str = "private-bearer";
const KEY: &str = "private-key";

fn generate(origin: &str, wire: bool) -> Generated {
	let mut spec = super::spec();
	spec.servers = vec![origin.to_owned()];
	"/custom/rpc".clone_into(&mut spec.rpc_path);
	spec.functions = ["publish", "notify", "save"]
		.into_iter()
		.map(|name| {
			let mut f = super::api_function(name, "POST", HttpInput::Json);
			f.kind = if name == "notify" {
				ApiKind::Action
			} else {
				ApiKind::Mutation
			};

			f.path = format!("{}/{name}", spec.rpc_path);
			f.docs = format!("Run {name}.");
			f.scopes = vec!["notes:write".to_owned()];
			f.params = vec![super::param(
				"approval",
				"Note title.",
				json!({"type":"string"}),
				true,
			)];
			f.output_schema = json!({"type":"string"});
			f.agent = Some(AgentOperation {
				cli: true,
				mcp: false,
				group: Some("notes".to_owned()),
				verb: name.to_owned(),
				effect: AgentEffect::Write,
				confirm: (name != "save").then(|| "Publish {approval}?".to_owned()),
			});
			f
		})
		.collect();
	spec.generate_app_cli(
		&GenerateOptions::new(TargetLanguage::Cli, "notes-cli")
			.with_wire(wire)
			.with_default_wire(wire),
	)
	.unwrap()
}

#[test]
fn approval_is_local_to_confirmed_commands() {
	for wire in [false, true] {
		let generated = generate("https://notes.example", wire);
		let source = |name: &str| {
			&generated
				.files
				.iter()
				.find(|f| f.path == std::path::Path::new(name))
				.unwrap()
				.contents
		};
		let main = source("src/main.rs");
		syn::parse_file(main).unwrap();
		syn::parse_file(source("src/api/mod.rs")).unwrap();
		syn::parse_file(source("src/approval.rs")).unwrap();
		assert_eq!(main.matches("approval::run(").count(), 2);

		assert_eq!(
			main.matches("api.with_transport(api::Transport::Json)")
				.count(),
			if wire { 2 } else { 0 }
		);
		assert!(!main.contains("verified MCP approval"));

		for doc in ["SKILL.md", "README.md"] {
			assert!(source(doc).contains("--approval <approval_id>"));
			assert!(source(doc).contains("Never approve"));
		}
	}
}

struct Rpc {
	listener: TcpListener,
	binary: std::path::PathBuf,
}

impl Rpc {
	fn call(&self, args: &[&str], status: u16, body: &Value, resume: bool) -> Output {
		let mut process = self.command_for(args);
		let mut child = process
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.unwrap();
		let deadline = Instant::now() + Duration::from_secs(10);

		let mut stream = loop {
			match self.listener.accept() {
				Ok((socket, _)) => break socket,

				Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
					assert!(
						Instant::now() < deadline && child.try_wait().unwrap().is_none(),
						"expected one RPC"
					);
					std::thread::sleep(Duration::from_millis(10));
				}

				Err(error) => panic!("{error}"),
			}
		};

		stream.set_nonblocking(false).unwrap();
		stream
			.set_read_timeout(Some(Duration::from_secs(5)))
			.unwrap();
		let mut reader = BufReader::new(&stream);

		let mut line = String::new();
		reader.read_line(&mut line).unwrap();
		let name = if args.contains(&"save") {
			"save"
		} else {
			"publish"
		};

		assert_eq!(line, format!("POST /custom/rpc/{name} HTTP/1.1\r\n"));
		let mut headers = BTreeMap::new();

		for line in reader.by_ref().lines() {
			let line = line.unwrap();

			if line.is_empty() {
				break;
			}

			let (key, value) = line.split_once(':').unwrap();
			headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
		}

		assert_eq!(headers["authorization"], format!("Bearer {TOKEN}"));
		assert_eq!(headers["content-type"], "application/json");
		assert_eq!(headers["accept"], "application/json");
		assert_eq!(
			headers.get("leptoskit-approval").map(String::as_str),
			resume.then_some(ID)
		);
		assert_eq!(headers["idempotency-key"], KEY);
		let mut input = vec![0; headers["content-length"].parse().unwrap()];
		reader.read_exact(&mut input).unwrap();
		assert_eq!(
			serde_json::from_slice::<Value>(&input).unwrap(),
			json!({"approval": SECRET})
		);

		write!(
			stream,
			"HTTP/1.1 {status} RPC\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}"
		)
		.unwrap();
		drop(stream);
		let output = child.wait_with_output().unwrap();

		for text in [&output.stdout, &output.stderr] {
			for hidden in [SECRET, TOKEN, KEY, "evil.invalid"] {
				assert!(!String::from_utf8_lossy(text).contains(hidden));
			}
		}

		assert!(
			self.listener.accept().is_err(),
			"unexpected follow-up request"
		);
		output
	}

	fn command_for(&self, args: &[&str]) -> Command {
		let mut command = Command::new(&self.binary);
		command
			.env("NOTES_CLI_TOKEN", TOKEN)
			.env_remove("NOTES_CLI_TOKEN_ORIGIN")
			.env("NO_PROXY", "*")
			.args(args);
		command
	}
}

fn failure(output: &Output, exit: i32) -> Value {
	assert_eq!(output.status.code(), Some(exit), "{output:?}");
	assert!(output.stdout.is_empty());
	let response: Value = serde_json::from_slice(&output.stderr).unwrap();
	assert_eq!(response["ok"], false);
	response["error"].clone()
}

#[test]
#[ignore = "builds the generated CLI against the registry and exercises HTTP on loopback"]
fn generated_cli_requires_explicit_approval() {
	let dir = tempfile::tempdir().unwrap();
	let listener = TcpListener::bind("127.0.0.1:0").unwrap();
	listener.set_nonblocking(true).unwrap();
	let origin = format!("http://{}", listener.local_addr().unwrap());
	generate(&origin, true)
		.write_to(dir.path(), Scaffold::Full)
		.unwrap();
	assert!(
		Command::new("cargo")
			.args(["build", "--quiet"])
			.current_dir(dir.path())
			.status()
			.unwrap()
			.success()
	);
	let rpc = Rpc {
		listener,
		binary: dir.path().join("target/debug/notes-cli"),
	};

	for args in [vec!["discover"], vec!["describe", "notes", "publish"]] {
		let out = rpc.command_for(&args).output().unwrap();
		assert!(out.status.success());
		let data: Value = serde_json::from_slice(&out.stdout).unwrap();
		let op = if args.len() == 1 {
			&data["operations"][0]
		} else {
			&data["operation"]
		};

		assert_eq!(op["approval"]["resume_flag"], "--approval");
		assert_eq!(op["flags"]["approval"], "--approval2");
		assert!(op["warning"].as_str().unwrap().contains("browser approval"));
	}

	let mut args = vec![
		"--json",
		"notes",
		"publish",
		"--approval2",
		SECRET,
		"--idempotency-key",
		KEY,
	];
	for invalid in [
		"yes",
		"A123456789abcdef0123456789abcdef",
		"0123456789abcdef0123456789abcdeg",
	] {
		let out = rpc
			.command_for(&args)
			.args(["--approval", invalid])
			.output()
			.unwrap();
		assert_eq!(failure(&out, 2)["code"], "invalid_input");
	}
	let path = format!("/custom/rpc/-/approvals/{ID}");
	let challenge = json!({"code":"approval_required","approval_id":ID,"approval_path":path,"expires_in":300,"message":SECRET});
	let human = rpc.call(&args[1..], 428, &challenge, false);
	assert_eq!(human.status.code(), Some(7));
	assert!(human.stdout.is_empty());
	let text = String::from_utf8(human.stderr).unwrap();

	assert!(text.contains(&format!("{origin}{path}")));
	assert!(text.contains("300 seconds"));
	assert!(text.contains(&format!("--approval {ID}")));
	let error = failure(&rpc.call(&args, 428, &challenge, false), 7);
	assert_eq!(error["code"], "approval_required");
	assert_eq!(error["approval_id"], ID);
	assert_eq!(error["review_url"], format!("{origin}{path}"));
	assert_eq!(error["expires_in"], 300);
	reject_invalid_challenges(&rpc, &args, &challenge, &path);
	args.extend(["--approval", ID]);
	assert_eq!(
		failure(&rpc.call(&args, 403, &json!(TOKEN), true), 4)["code"],
		"forbidden"
	);
	let success = rpc.call(&args, 200, &json!("done"), true);
	assert!(success.status.success());
	assert_eq!(
		serde_json::from_slice::<Value>(&success.stdout).unwrap(),
		json!({"ok":true, "result":"done"})
	);
	let save = [
		"--json",
		"--transport",
		"json",
		"notes",
		"save",
		"--approval",
		SECRET,
		"--idempotency-key",
		KEY,
	];
	assert!(
		rpc.call(&save, 200, &json!("saved"), false)
			.status
			.success()
	);
	assert_eq!(
		failure(&rpc.call(&save, 428, &challenge, false), 5)["code"],
		"rpc_failed"
	);
}

fn reject_invalid_challenges(rpc: &Rpc, args: &[&str], challenge: &Value, path: &str) {
	let mut bad_id = challenge.clone();
	bad_id["approval_id"] = json!(ID.to_uppercase());
	bad_id["approval_path"] = json!(format!("/custom/rpc/-/approvals/{}", ID.to_uppercase()));

	for bad in [json!("not a challenge"), bad_id] {
		assert_eq!(
			failure(&rpc.call(args, 428, &bad, false), 5)["code"],
			"rpc_failed"
		);
	}
	for (field, invalid) in [
		(
			"approval_path",
			json!(format!("https://evil.invalid{path}")),
		),
		("approval_path", json!(format!("//evil.invalid{path}"))),
		("approval_path", json!(format!("/rpc/-/approvals/{ID}"))),
		("approval_path", json!(format!("{path}?token={TOKEN}"))),
		("approval_path", json!(format!("{path}0"))),
		("approval_id", json!(ID.to_uppercase())),
		("expires_in", json!(0)),
		("expires_in", Value::Null),
		("code", json!("other")),
	] {
		let mut bad = challenge.clone();
		bad[field] = invalid;
		assert_eq!(
			failure(&rpc.call(args, 428, &bad, false), 5)["code"],
			"rpc_failed"
		);
	}
}
