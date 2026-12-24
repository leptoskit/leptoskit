//! `lk cloud test`: configure an environment's Test & Seeding MCP, mint
//! short-lived environment-bound test tokens, and print MCP client snippets.
//!
//! All environments default to disabled. Non-production environments
//! (`staging`, `preview`) can be enabled directly by developers, admins, or
//! owners; production environments require an owner or admin with a fresh
//! 5-minute sign-in / MFA step-up to open either a time-boxed break-glass
//! window (`--window 60m`, max `4h`) or bounded Canary Mode (`--canary`), both
//! with a mandatory `--reason`.

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anyhow::Result;
use anyhow::ensure;
use clap::Subcommand;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::test_mcp;
use leptoskit_cloud::test_mcp::TestMcpConfigInput;
use leptoskit_cloud::test_mcp::TestMcpMode;
use serde_json::Value;
use serde_json::json;

use super::CloudArgs;
use super::Context;
use super::client::Rejected;
use super::printable;
use super::value;

/// Manages an environment's Test & Seeding MCP policy and environment-bound
/// test tokens.
#[derive(Debug, Subcommand)]
pub enum TestCommand {
	/// Shows the environment's Test & Seeding MCP mode, limits, expiry, and
	/// Streamable HTTP endpoint URL.
	Status,
	/// Enables Test & Seeding MCP on a non-production environment, or opens a
	/// time-boxed break-glass window (`--window`) or bounded Canary Mode
	/// (`--canary`) on production.
	Enable {
		/// Open a time-boxed break-glass window (e.g. `30m`, `2h`, `4h`; max `4h`).
		#[arg(long, value_parser = parse_window_minutes, conflicts_with = "canary")]
		window: Option<u32>,
		/// Enable bounded Canary Mode (`canary = true` fixtures only, strict caps).
		#[arg(long, conflicts_with = "window")]
		canary: bool,
		/// Audit reason (mandatory for break-glass windows and production Canary Mode).
		#[arg(long)]
		reason: Option<String>,
		/// Allowed synthetic email domain (repeatable; must be `*.invalid` or `*.example`).
		#[arg(long = "domain")]
		domains: Vec<String>,
		/// Maximum active synthetic test accounts permitted by Cloud.
		#[arg(long)]
		max_users: Option<u32>,
		/// Maximum synthetic test account TTL in minutes permitted by Cloud.
		#[arg(long)]
		max_ttl_minutes: Option<u32>,
		/// Whether to expose `test_call_rpc` (`true` or `false`; refused in production Canary Mode).
		#[arg(long)]
		allow_rpc_bridge: Option<bool>,
	},
	/// Immediately disables Test & Seeding MCP on the environment (kill switch).
	/// Pass `--cleanup` to also sweep active synthetic test accounts.
	Disable {
		/// Sweep all active synthetic test accounts in the running app after disabling.
		#[arg(long)]
		cleanup: bool,
		/// Optional audit reason recorded alongside the disable event.
		#[arg(long)]
		reason: Option<String>,
	},
	/// Mints a short-lived, environment-bound test token (`test_data` on
	/// non-prod, `test_canary` on production).
	Token {
		#[command(subcommand)]
		command: TestTokenCommand,
	},
	/// Prints a ready-to-paste MCP client configuration JSON snippet using an
	/// environment variable placeholder (`${LEPTOSKIT_CLOUD_TEST_TOKEN}`).
	McpConfig,
}

/// Subcommands under `lk cloud test token`.
#[derive(Debug, Subcommand)]
pub enum TestTokenCommand {
	/// Creates a new environment-bound `test_data` or `test_canary` token.
	Create {
		/// Human-readable token name (e.g. `staging-uat-agent`).
		name: String,
		/// Token lifetime in hours (1..=720; defaults to 168h non-prod, 24h production).
		#[arg(long)]
		expires_hours: Option<u32>,
	},
}

/// Minimum permission needed by `command`. Production policies enforce
/// `ManageProductionTestMcp` and fresh MFA on the server.
pub(super) const fn permission(command: &TestCommand) -> Permission {
	match command {
		TestCommand::Status | TestCommand::McpConfig => Permission::ViewProjects,
		TestCommand::Enable { .. } | TestCommand::Disable { .. } | TestCommand::Token { .. } => {
			Permission::ManageTestMcp
		}
	}
}

/// Parses a duration such as `30m`, `90m`, `2h`, `4h`, or bare minutes (`60`)
/// into minutes within `1..=MAX_WINDOW_MINUTES`.
fn parse_window_minutes(raw: &str) -> Result<u32, String> {
	let trimmed = raw.trim().to_ascii_lowercase();
	let minutes: u32 = if let Some(hours) = trimmed.strip_suffix('h') {
		let h: u32 = hours
			.parse()
			.map_err(|_| format!("invalid window duration `{raw}`; use e.g. `60m` or `2h`"))?;
		h.checked_mul(60)
			.ok_or_else(|| format!("window duration `{raw}` is too large"))?
	} else if let Some(mins) = trimmed.strip_suffix('m') {
		mins.parse()
			.map_err(|_| format!("invalid window duration `{raw}`; use e.g. `60m` or `2h`"))?
	} else {
		trimmed
			.parse()
			.map_err(|_| format!("invalid window duration `{raw}`; use e.g. `60m` or `2h`"))?
	};
	if minutes == 0 || minutes > test_mcp::MAX_WINDOW_MINUTES {
		return Err(format!(
			"window duration must be between 1m and {}m (4h); got `{raw}`",
			test_mcp::MAX_WINDOW_MINUTES
		));
	}
	Ok(minutes)
}

pub(super) fn run(command: &TestCommand, args: &CloudArgs, context: &Context) -> Result<Value> {
	let organization = context.organization(args)?;
	let project = context.project(args)?;
	let environment = super::ship::environment(args);
	let client = &context.client;

	match command {
		TestCommand::Status => value(client.test_mcp_policy(test_mcp::TestMcpPolicy {
			organization,
			project,
			environment,
		})?),
		TestCommand::Enable {
			window,
			canary,
			reason,
			domains,
			max_users,
			max_ttl_minutes,
			allow_rpc_bridge,
		} => {
			let mode = if *canary {
				TestMcpMode::Canary
			} else if window.is_some() {
				TestMcpMode::Window
			} else {
				TestMcpMode::Enabled
			};
			let input = TestMcpConfigInput {
				mode,
				window_minutes: *window,
				allowed_domains: (!domains.is_empty()).then(|| domains.clone()),
				max_active_users: *max_users,
				max_ttl_minutes: *max_ttl_minutes,
				allow_rpc_bridge: *allow_rpc_bridge,
				reason: reason.clone(),
				cleanup: false,
			};
			let call = || {
				client.configure_test_mcp(test_mcp::ConfigureTestMcp {
					organization: organization.clone(),
					project: project.clone(),
					environment: environment.clone(),
					input: input.clone(),
				})
			};
			let policy = with_step_up_retry(
				args,
				context,
				"Changing Test & Seeding MCP on production needs a fresh sign-in from the last \
				 five minutes. Confirm it's you in your browser.",
				call,
			)?;
			value(policy)
		}
		TestCommand::Disable { cleanup, reason } => {
			let input = TestMcpConfigInput {
				mode: TestMcpMode::Disabled,
				reason: reason.clone(),
				cleanup: *cleanup,
				..TestMcpConfigInput::default()
			};
			let call = || {
				client.configure_test_mcp(test_mcp::ConfigureTestMcp {
					organization: organization.clone(),
					project: project.clone(),
					environment: environment.clone(),
					input: input.clone(),
				})
			};
			let policy = with_step_up_retry(
				args,
				context,
				"Disabling Test & Seeding MCP on production needs a fresh sign-in from the last \
				 five minutes. Confirm it's you in your browser.",
				call,
			)?;
			value(policy)
		}
		TestCommand::Token {
			command: TestTokenCommand::Create {
				name,
				expires_hours,
			},
		} => {
			ensure!(!name.trim().is_empty(), "Token name cannot be empty.");
			let call = || {
				client.create_test_mcp_token(test_mcp::CreateTestMcpToken {
					organization: organization.clone(),
					project: project.clone(),
					environment: environment.clone(),
					name: name.clone(),
					expires_in_hours: *expires_hours,
				})
			};
			let created = with_step_up_retry(
				args,
				context,
				"Minting a production `test_canary` token needs a fresh sign-in from the last \
				 five minutes. Confirm it's you in your browser.",
				call,
			)?;
			value(created)
		}
		TestCommand::McpConfig => {
			let policy = client.test_mcp_policy(test_mcp::TestMcpPolicy {
				organization,
				project,
				environment,
			})?;
			let server_key = format!("leptoskit-{}-test", policy.environment);
			let config = json!({
				"mcpServers": {
					server_key: {
						"type": "http",
						"url": policy.endpoint_url,
						"headers": {
							"Authorization": "Bearer ${LEPTOSKIT_CLOUD_TEST_TOKEN}"
						}
					}
				}
			});
			Ok(json!({
				"environment": policy.environment,
				"environment_kind": policy.environment_kind,
				"active": policy.active,
				"endpoint_url": policy.endpoint_url,
				"env_var": "LEPTOSKIT_CLOUD_TEST_TOKEN",
				"mcp_config": config,
			}))
		}
	}
}

fn with_step_up_retry<T>(
	args: &CloudArgs,
	context: &Context,
	prompt: &str,
	mut call: impl FnMut() -> Result<T>,
) -> Result<T> {
	match call() {
		Err(error) if asks_for_proof(&error) && interactive(args) => {
			crate::ui::warning(prompt);
			super::sign_in(args, &context.client, true, false)?;
			call()
		}
		other => other,
	}
}

fn asks_for_proof(error: &anyhow::Error) -> bool {
	error.downcast_ref::<Rejected>().is_some_and(|rejected| {
		matches!(
			rejected.code.as_str(),
			"step_up_required" | "reauthenticate"
		)
	})
}

fn interactive(args: &CloudArgs) -> bool {
	!args.json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub(super) fn text(command: &TestCommand, result: &Value) -> String {
	match command {
		TestCommand::Status | TestCommand::Enable { .. } | TestCommand::Disable { .. } => {
			policy_text(result)
		}
		TestCommand::Token {
			command: TestTokenCommand::Create { .. },
		} => token_text(result),
		TestCommand::McpConfig => mcp_config_text(result),
	}
}

fn policy_text(result: &Value) -> String {
	let env = result["environment"].as_str().unwrap_or("?");
	let kind = result["environment_kind"].as_str().unwrap_or("?");
	let mode = result["mode"].as_str().unwrap_or("disabled");
	let active = result["active"].as_bool().unwrap_or(false);
	let url = result["endpoint_url"].as_str().unwrap_or("?");
	let max_users = result["max_active_users"].as_u64().unwrap_or(0);
	let max_ttl = result["max_ttl_minutes"].as_u64().unwrap_or(0);
	let rpc_bridge = result["allow_rpc_bridge"].as_bool().unwrap_or(false);
	let domains: Vec<&str> = result["allowed_domains"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.collect();

	let state = if active { "active" } else { "inactive" };
	let mut out = format!(
		"Test & Seeding MCP on {} ({kind}): {mode} ({state})\n  Endpoint:   {url}\n  Domains:    {}\n  Limits:     up to {max_users} synthetic users, TTL <= {max_ttl}m\n  RPC bridge: {}",
		printable(env),
		if domains.is_empty() {
			"(none)".to_owned()
		} else {
			domains.join(", ")
		},
		if rpc_bridge { "allowed" } else { "disabled" }
	);
	if let Some(expires) = result["window_expires_at"].as_str() {
		let _ = write!(out, "\n  Expires:    {expires}");
	}
	if let Some(reason) = result["reason"].as_str()
		&& !reason.is_empty()
	{
		let _ = write!(out, "\n  Reason:     {}", printable(reason));
	}
	if let Some(swept) = result["swept_accounts"].as_u64() {
		let _ = write!(out, "\n  Swept:      {swept} synthetic account(s) removed");
	}
	out
}

fn token_text(result: &Value) -> String {
	let name = result["token"]["name"].as_str().unwrap_or("?");
	let env = result["token"]["environment"].as_str().unwrap_or("?");
	let expires = result["token"]["expires_at"].as_str().unwrap_or("?");
	let value = result["value"].as_str().unwrap_or("");
	let scopes: Vec<&str> = result["token"]["scopes"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(Value::as_str)
		.collect();

	format!(
		"Created environment-bound Test MCP token `{}` for `{}` (scopes: {}, expires: {expires}).\n\n\
		 Save this secret now — it will not be shown again:\n  export LEPTOSKIT_CLOUD_TEST_TOKEN='{value}'",
		printable(name),
		printable(env),
		scopes.join(", "),
	)
}

fn mcp_config_text(result: &Value) -> String {
	let pretty = serde_json::to_string_pretty(&result["mcp_config"]).unwrap_or_default();
	let active = result["active"].as_bool().unwrap_or(false);
	let env = result["environment"].as_str().unwrap_or("?");
	let mut out = String::new();
	if !active {
		let _ = writeln!(
			out,
			"Note: Test & Seeding MCP is currently disabled on `{}`. Enable it first with `lk cloud test enable -e {}`.\n",
			printable(env),
			printable(env)
		);
	}
	let _ = writeln!(
		out,
		"Add this to your MCP client configuration and export `LEPTOSKIT_CLOUD_TEST_TOKEN` from `lk cloud test token create <name>`:\n"
	);
	out.push_str(&pretty);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_window_durations_and_rejects_out_of_range() {
		assert_eq!(parse_window_minutes("30m").unwrap(), 30);
		assert_eq!(parse_window_minutes("2h").unwrap(), 120);
		assert_eq!(parse_window_minutes("4h").unwrap(), 240);
		assert_eq!(parse_window_minutes("45").unwrap(), 45);
		assert!(parse_window_minutes("0m").is_err());
		assert!(parse_window_minutes("5h").is_err());
		assert!(parse_window_minutes("241m").is_err());
		assert!(parse_window_minutes("forever").is_err());
	}
}
