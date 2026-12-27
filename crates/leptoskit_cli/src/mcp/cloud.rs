//! `LeptosKit` Cloud and database MCP tools: gives AI agents end-to-end
//! visibility and safe deployment, invite, wake, and billing controls.
//!
//! Security invariants enforced by schema and dispatch:
//! - No cloud tool accepts a `url` or `rpc_url` argument (cloud origin comes
//!   only from `LEPTOSKIT_CLOUD_URL`, `[cloud].url`, or the hosted default).
//! - `cloud_secrets_list` returns secret names and version metadata only —
//!   secret values are never exposed over MCP.
//! - Solana billing tools never accept private keys, keypair file paths, or
//!   direct `submit` flags; agents prepare unsigned instructions, sign
//!   externally, and confirm via `cloud_billing_solana_verify`.

use serde_json::Value;
use serde_json::json;

use crate::cloud::CloudArgs;
use crate::cloud::CloudCommand;
use crate::cloud::EnvCommand;
use crate::cloud::InviteCommand;
use crate::cloud::billing::BillingCommand;
use crate::cloud::billing::SolanaBillingCommand;
use crate::cloud::ship::SecretCommand;
use crate::cloud::test_mcp::TestCommand;

/// Tool names routed to this module by the MCP dispatcher.
pub(super) const NAMES: &[&str] = &[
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
];

/// Tool schemas advertised in `tools/list`.
pub(super) fn tools() -> Vec<Value> {
	let mut all = deploy_tools();
	all.extend(lifecycle_and_billing_tools());
	all.push(db_check_tool());
	all
}

fn deploy_tools() -> Vec<Value> {
	vec![
		json!({
			"name": "cloud_estimate",
			"description": "Validates `[cloud]`, `[db]`, and `[services]` in `leptoskit.toml` and \
				returns the resolved release plan and (when signed in and linked) live monthly \
				cost estimate from LeptosKit Cloud without deploying.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string", "description": "Environment name (defaults to production)."},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_deploy",
			"description": "Packs, uploads, and deploys the current LeptosKit project to LeptosKit \
				Cloud. Pass `detach: true` to return immediately once queued instead of blocking \
				until rollout completes.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string", "description": "Environment name (defaults to production)."},
					"detach": {"type": "boolean", "description": "Return once queued without waiting for rollout."},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_status",
			"description": "Returns the latest observed process readiness, replica counts, \
				restarts, and live HTTPS hostname for a LeptosKit Cloud environment.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string", "description": "Environment name (defaults to production)."},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_logs",
			"description": "Fetches recent runtime log lines from a LeptosKit Cloud environment.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string"},
					"process": {"type": "string", "description": "Filter to one process (e.g. `app`)."},
					"since_minutes": {"type": "integer", "minimum": 1},
					"contains": {"type": "string"},
					"limit": {"type": "integer", "minimum": 1, "maximum": 1000},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_secrets_list",
			"description": "Lists the names and version metadata of secrets configured in a \
				LeptosKit Cloud environment. Never returns secret values.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string"},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_test_status",
			"description": "Reads an environment's Test & Seeding MCP policy, active mode, \
				limits, window expiry, and Streamable HTTP endpoint URL. Read-only: never enables \
				policies or mints test tokens.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string", "description": "Environment name (defaults to production)."},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
	]
}

fn lifecycle_and_billing_tools() -> Vec<Value> {
	vec![
		json!({
			"name": "cloud_invite_redeem",
			"description": "Redeems an invite code on an invite-only LeptosKit Cloud instance to \
				admit the signed-in account and create its personal organization. Requires a \
				person signed in via `lk cloud login`.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"code": {"type": "string", "description": "Invite code (for example `lki_...`) issued by a cloud operator."},
					"org": {"type": "string"},
				},
				"required": ["code"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_env_wake",
			"description": "Wakes an idle-hibernated LeptosKit Cloud environment by queueing a \
				resume release while preserving its database, secrets, and domains. Succeeds \
				idempotently if already awake.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"environment": {"type": "string", "description": "Environment name (defaults to production)."},
					"org": {"type": "string"},
					"project": {"type": "string"},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_billing_status",
			"description": "Inspects the organization's current plan, billing provider (Stripe \
				or Solana), renewal status, and active Solana subscription details.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"org": {"type": "string", "description": "Organization slug (defaults to [cloud].organization or your personal organization)."},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_billing_solana_prepare",
			"description": "Prepares unsigned on-chain Solana Subscriptions (`pina-rs/solana_kit`) \
				instructions for a plan and subscriber wallet public key. Never accepts keypair \
				file paths or private keys; sign externally and confirm with \
				`cloud_billing_solana_verify`.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"plan": {"type": "string", "description": "Paid cloud plan slug (for example `pro`)."},
					"wallet": {"type": "string", "description": "Base58 subscriber Solana wallet public key."},
					"payer": {"type": "string", "description": "Optional base58 fee-payer Solana wallet public key (defaults to `wallet`)."},
					"org": {"type": "string", "description": "Organization slug (defaults to [cloud].organization or your personal organization)."},
				},
				"required": ["plan", "wallet"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_billing_solana_verify",
			"description": "Verifies a signed and submitted on-chain Solana Subscriptions \
				delegation for a plan and subscriber wallet public key, activating or syncing \
				the organization's plan.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"plan": {"type": "string", "description": "Paid cloud plan slug (for example `pro`)."},
					"wallet": {"type": "string", "description": "Base58 subscriber Solana wallet public key."},
					"tx_signature": {"type": "string", "description": "Optional base58 transaction signature for audit records."},
					"org": {"type": "string", "description": "Organization slug (defaults to [cloud].organization or your personal organization)."},
				},
				"required": ["plan", "wallet"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_billing_solana_cancel_prepare",
			"description": "Prepares an unsigned on-chain Solana `CancelSubscription` transaction \
				so the organization's subscription stops renewing at period end. Sign externally; \
				never accepts keypairs.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"org": {"type": "string", "description": "Organization slug (defaults to [cloud].organization or your personal organization)."},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "cloud_billing_solana_resume_prepare",
			"description": "Prepares an unsigned on-chain Solana `ResumeSubscription` transaction \
				for a cancelled-at-period-end subscription. Sign externally; never accepts \
				keypairs.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"org": {"type": "string", "description": "Organization slug (defaults to [cloud].organization or your personal organization)."},
				},
				"additionalProperties": false,
			},
		}),
	]
}

fn db_check_tool() -> Value {
	json!({
		"name": "db_check",
		"description": "Checks that `#[db::table]` schema definitions match committed \
			migrations and database invariants (equivalent to `lk db check`). Read-only.",
		"inputSchema": {
			"type": "object",
			"properties": {
				"service": {"type": "string", "description": "Optional `[services.<name>]` database to check."},
			},
			"additionalProperties": false,
		},
	})
}

fn str_arg(arguments: &Value, key: &str) -> Option<String> {
	arguments
		.get(key)
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
}

fn u32_arg(arguments: &Value, key: &str) -> Option<u32> {
	arguments
		.get(key)
		.and_then(Value::as_u64)
		.and_then(|v| u32::try_from(v).ok())
}

/// The arguments of one cloud command for a tool call. There is no `url`: an
/// argument comes from the model or the client, and `Context::load` treats
/// `CloudArgs.url` as a cloud the person named, which `LEPTOSKIT_CLOUD_TOKEN`
/// is then sent to. A person names a cloud with `--url` or
/// `LEPTOSKIT_CLOUD_URL`.
fn cloud_args(arguments: &Value, command: CloudCommand) -> CloudArgs {
	CloudArgs {
		url: None,
		json: true,
		org: str_arg(arguments, "org"),
		project: str_arg(arguments, "project"),
		environment: str_arg(arguments, "environment"),
		command,
	}
}

fn ok_json(value: &Value) -> Value {
	let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
	json!({
		"content": [{"type": "text", "text": text}],
		"isError": false,
	})
}

fn err_text(message: &str) -> Value {
	json!({
		"content": [{"type": "text", "text": message}],
		"isError": true,
	})
}

/// An error as the model reads it. The guard on `LEPTOSKIT_CLOUD_TOKEN` tells
/// a person to pass `--url` or set `LEPTOSKIT_CLOUD_URL`; a tool call has no
/// `--url`, so only the variable is named.
fn tool_error(error: &anyhow::Error) -> String {
	error.to_string().replace(
		"Pass --url or set LEPTOSKIT_CLOUD_URL",
		"Set LEPTOSKIT_CLOUD_URL",
	)
}

fn run_cloud(arguments: &Value, command: CloudCommand) -> Value {
	let args = cloud_args(arguments, command);

	match crate::cloud::execute_json(&args) {
		Ok(value) => ok_json(&value),
		Err(error) => err_text(&tool_error(&error)),
	}
}

fn call_solana_billing(name: &str, arguments: &Value) -> Value {
	let command = match name {
		"cloud_billing_solana_prepare" => {
			let Some(plan) = str_arg(arguments, "plan") else {
				return err_text(
					"cloud_billing_solana_prepare requires a non-empty `plan` argument.",
				);
			};
			let Some(wallet) = str_arg(arguments, "wallet") else {
				return err_text(
					"cloud_billing_solana_prepare requires a non-empty `wallet` argument.",
				);
			};
			SolanaBillingCommand::Prepare {
				plan,
				wallet: Some(wallet),
				payer: str_arg(arguments, "payer"),
				keypair: None,
				submit: false,
				rpc_url: None,
			}
		}
		"cloud_billing_solana_verify" => {
			let Some(plan) = str_arg(arguments, "plan") else {
				return err_text(
					"cloud_billing_solana_verify requires a non-empty `plan` argument.",
				);
			};
			let Some(wallet) = str_arg(arguments, "wallet") else {
				return err_text(
					"cloud_billing_solana_verify requires a non-empty `wallet` argument.",
				);
			};
			SolanaBillingCommand::Verify {
				plan,
				wallet: Some(wallet),
				keypair: None,
				tx: str_arg(arguments, "tx_signature"),
			}
		}
		"cloud_billing_solana_cancel_prepare" => SolanaBillingCommand::Cancel {
			keypair: None,
			submit: false,
			rpc_url: None,
		},
		"cloud_billing_solana_resume_prepare" => SolanaBillingCommand::Resume {
			keypair: None,
			submit: false,
			rpc_url: None,
		},
		other => return err_text(&format!("unknown cloud MCP tool: {other}")),
	};

	run_cloud(
		arguments,
		CloudCommand::Billing {
			command: BillingCommand::Solana { command },
		},
	)
}

/// Executes one cloud or database MCP tool call.
pub(super) fn call(name: &str, arguments: &Value) -> Value {
	if let Some(schema) = lifecycle_and_billing_tools()
		.into_iter()
		.find(|tool| tool["name"] == name)
	{
		let Some(arguments) = arguments.as_object() else {
			return err_text("Expected a JSON object for the tool arguments.");
		};

		if arguments
			.keys()
			.any(|key| schema["inputSchema"]["properties"].get(key).is_none())
		{
			return err_text("Unsupported tool argument.");
		}
	}

	match name {
		"cloud_estimate" => run_cloud(arguments, CloudCommand::Estimate),
		"cloud_deploy" => {
			let detach = arguments
				.get("detach")
				.and_then(Value::as_bool)
				.unwrap_or(false);
			run_cloud(arguments, CloudCommand::Deploy { detach })
		}
		"cloud_status" => run_cloud(arguments, CloudCommand::Status),
		"cloud_logs" => run_cloud(
			arguments,
			CloudCommand::Logs {
				follow: false,
				process: str_arg(arguments, "process"),
				since_minutes: u32_arg(arguments, "since_minutes"),
				contains: str_arg(arguments, "contains"),
				limit: u32_arg(arguments, "limit"),
			},
		),
		"cloud_secrets_list" => run_cloud(
			arguments,
			CloudCommand::Secret {
				command: SecretCommand::List,
			},
		),
		"cloud_test_status" => run_cloud(
			arguments,
			CloudCommand::Test {
				command: TestCommand::Status,
			},
		),
		"cloud_invite_redeem" => {
			let Some(code) = str_arg(arguments, "code") else {
				return err_text("cloud_invite_redeem requires a non-empty `code` argument.");
			};
			run_cloud(
				arguments,
				CloudCommand::Invite {
					command: InviteCommand::Redeem { code },
				},
			)
		}
		"cloud_env_wake" => {
			let name = str_arg(arguments, "environment");
			run_cloud(
				arguments,
				CloudCommand::Env {
					command: EnvCommand::Wake { name },
				},
			)
		}
		"cloud_billing_status" => run_cloud(
			arguments,
			CloudCommand::Billing {
				command: BillingCommand::Status,
			},
		),
		"cloud_billing_solana_prepare"
		| "cloud_billing_solana_verify"
		| "cloud_billing_solana_cancel_prepare"
		| "cloud_billing_solana_resume_prepare" => call_solana_billing(name, arguments),
		"db_check" => {
			let service = str_arg(arguments, "service");
			match crate::db::run(
				crate::db::DbCommand::Check {
					live: false,
					url: None,
				},
				service.as_deref(),
			) {
				Ok(()) => ok_json(&json!({ "ok": true })),
				Err(error) => err_text(&error.to_string()),
			}
		}
		other => err_text(&format!("unknown cloud MCP tool: {other}")),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tool_schemas_match_routed_names_and_never_expose_secret_values() {
		let schemas = tools();
		let names: Vec<&str> = schemas
			.iter()
			.map(|tool| tool["name"].as_str().unwrap())
			.collect();
		assert_eq!(names, NAMES);
		assert_eq!(NAMES.len(), 14);

		let secrets_tool = schemas
			.iter()
			.find(|tool| tool["name"] == "cloud_secrets_list")
			.expect("cloud_secrets_list schema");
		assert!(
			secrets_tool["description"]
				.as_str()
				.unwrap()
				.contains("Never returns secret values")
		);

		for (tool_name, required) in [
			("cloud_invite_redeem", vec!["code"]),
			("cloud_billing_solana_prepare", vec!["plan", "wallet"]),
			("cloud_billing_solana_verify", vec!["plan", "wallet"]),
		] {
			let schema = schemas
				.iter()
				.find(|tool| tool["name"] == tool_name)
				.unwrap_or_else(|| panic!("missing schema for {tool_name}"));
			let actual: Vec<&str> = schema["inputSchema"]["required"]
				.as_array()
				.expect("required array")
				.iter()
				.map(|v| v.as_str().unwrap())
				.collect();
			assert_eq!(actual, required, "{tool_name}");
		}
	}

	#[test]
	fn cloud_tools_offer_no_url_argument() {
		for tool in tools() {
			let name = tool["name"].as_str().unwrap();
			assert_eq!(
				tool["inputSchema"]["additionalProperties"], false,
				"{name} must disallow additionalProperties"
			);

			if name != "db_check" {
				let props = &tool["inputSchema"]["properties"];
				assert!(props.get("url").is_none(), "{name} must not offer `url`");
				assert!(
					props.get("rpc_url").is_none(),
					"{name} must not offer `rpc_url`"
				);
			}
		}
	}

	#[test]
	fn cloud_tools_never_accept_keypair_or_private_key_arguments() {
		let forbidden = [
			"keypair",
			"private_key",
			"secret_key",
			"seed",
			"mnemonic",
			"submit",
		];

		for tool in tools() {
			let name = tool["name"].as_str().unwrap();
			let props = &tool["inputSchema"]["properties"];

			for key in forbidden {
				assert!(
					props.get(key).is_none(),
					"{name} must never expose `{key}` over MCP"
				);
			}
		}
	}

	#[test]
	fn required_arguments_are_validated_before_contacting_cloud() {
		for (tool, args, expected) in [
			("cloud_invite_redeem", json!({}), "`code`"),
			("cloud_invite_redeem", json!({ "code": "   " }), "`code`"),
			("cloud_billing_solana_prepare", json!({}), "`plan`"),
			(
				"cloud_billing_solana_prepare",
				json!({ "plan": "pro" }),
				"`wallet`",
			),
			("cloud_billing_solana_verify", json!({}), "`plan`"),
			(
				"cloud_billing_solana_verify",
				json!({ "plan": "pro", "wallet": "" }),
				"`wallet`",
			),
		] {
			let answer = call(tool, &args);
			assert_eq!(answer["isError"], true, "{tool}: {answer}");
			let text = answer["content"][0]["text"].as_str().unwrap();
			assert!(text.contains(expected), "{tool}: {text}");
		}
	}

	/// The tool call itself, in the child process `cloud::tests` starts for
	/// its `cloud_tools_…` tests: `call` is this module's, and
	/// `LEPTOSKIT_CLOUD_TOKEN` belongs to the environment of a whole process.
	#[test]
	fn subprocess_helper() {
		let (Ok(request), Ok(written)) = (
			std::env::var("LEPTOSKIT_TEST_TOOL_CALL"),
			std::env::var("LEPTOSKIT_TEST_TOOL_ANSWER"),
		) else {
			return;
		};
		let request: Value = serde_json::from_str(&request).unwrap();
		let answer = call(request["name"].as_str().unwrap(), &request["arguments"]);
		std::fs::write(written, answer.to_string()).unwrap();
	}
}
