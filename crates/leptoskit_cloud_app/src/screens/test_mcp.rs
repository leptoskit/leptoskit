//! The environment overview's Test & Seeding MCP card.
//!
//! Shows whether the environment's per-environment Streamable HTTP MCP endpoint
//! is disabled, enabled (non-production), running a time-boxed break-glass
//! window, or in bounded Canary Mode, along with its limits, endpoint URL,
//! interactive enable / kill-switch controls, and copyable `lk cloud test`
//! commands.

use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::projects::EnvironmentKind;
use leptoskit_cloud::projects::EnvironmentSummary;
use leptoskit_cloud::test_mcp::ConfigureTestMcp;
use leptoskit_cloud::test_mcp::DEFAULT_WINDOW_MINUTES;
use leptoskit_cloud::test_mcp::TestMcpConfigInput;
use leptoskit_cloud::test_mcp::TestMcpMode;
use leptoskit_cloud::test_mcp::TestMcpPolicyView;

use crate::components::CommandBlock;
use crate::components::Kind;
use crate::components::Tone;
use crate::components::TurnCard;
use crate::components::fact;
use crate::components::fact_code;
use crate::components::field;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::prose;
use crate::components::status_said;
use crate::components::text_input;
use crate::console::Console;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::style;

/// Renders the Test & Seeding MCP card on `/<org>/<project>/<env>`.
#[must_use]
pub fn card(
	console: &Console,
	organization: &str,
	project: &str,
	environment: &EnvironmentSummary,
	role: ProjectRole,
	policy: &Load<TestMcpPolicyView>,
) -> Element {
	let console = *console;
	let policy = match policy {
		Load::Loading => {
			return super::loading("Loading Test & Seeding MCP", &["h-36 w-full"]);
		}
		Load::Failed(error) => {
			let query = console.test_mcp.policy;
			return super::load_failed(
				"Test & Seeding MCP",
				error.trim_end_matches('.'),
				move || {
					drop(query.refetch());
				},
			);
		}
		Load::Ready(policy) => policy,
	};

	let is_prod = policy.environment_kind == EnvironmentKind::Production;
	let can_manage = if is_prod {
		role.allows(Permission::ManageProductionTestMcp)
	} else {
		role.allows(Permission::ManageTestMcp)
	};

	let (state_tone, state_lead, state_detail) = status_summary(policy);
	let busy = console.test_mcp.configure.is_pending();
	let mut front = vec![
		status_said(state_tone, state_lead, &state_detail),
		prose(
			&format!(
				"Endpoint: `{}` · up to {} synthetic users · TTL ≤ {}m · RPC bridge {}.",
				policy.endpoint_url,
				policy.max_active_users,
				policy.max_ttl_minutes,
				if policy.allow_rpc_bridge {
					"allowed"
				} else {
					"disabled"
				}
			),
			style::SECONDARY,
		),
	];

	if let Some(reason) = policy.reason.as_deref().filter(|r| !r.is_empty()) {
		front.push(Text(format!("Last reason: {reason}")).class(style::MUTED));
	}

	if can_manage {
		front.push(controls(
			&console,
			organization,
			project,
			&environment.name,
			policy,
			busy,
		));
	} else {
		let who = if is_prod {
			"Project admins and organisation owners manage production Test & Seeding MCP."
		} else {
			"Developers, admins, and owners manage non-production Test & Seeding MCP."
		};
		front.push(Text(who).class(style::MUTED));
	}

	if let Some(message) = console.test_mcp.problem.get() {
		front.push(problem(message));
	}
	front.push(notice(console.test_mcp.notice.get().unwrap_or_default()));

	let env_flag =
		super::named(environment).map_or_else(String::new, |name| format!(" --environment {name}"));
	let mut back = vec![
		fact_code("Mode", mode_slug(policy.mode)),
		fact("Active", if policy.active { "yes" } else { "no" }),
		fact_code("Environment kind", env_kind_slug(policy.environment_kind)),
		fact_code("Endpoint", &policy.endpoint_url),
		fact_code(
			"Allowed domains",
			&if policy.allowed_domains.is_empty() {
				"none".to_owned()
			} else {
				policy.allowed_domains.join(", ")
			},
		),
		fact_code("Max synthetic users", &policy.max_active_users.to_string()),
		fact_code("Max TTL (minutes)", &policy.max_ttl_minutes.to_string()),
		fact(
			"RPC bridge",
			if policy.allow_rpc_bridge {
				"allowed"
			} else {
				"disabled"
			},
		),
		CommandBlock {
			commands: vec![
				format!("lk cloud test status{env_flag}"),
				format!("lk cloud test token create agent{env_flag}"),
				format!("lk cloud test mcp-config{env_flag}"),
			],
		}
		.build(console.copied),
	];
	if let Some(expires) = policy.window_expires_at {
		back.insert(2, fact_code("Window expires", &expires.to_rfc3339()));
	}

	TurnCard {
		id: "environment-test-mcp".to_owned(),
		mark: None,
		title: "Test & Seeding MCP".to_owned(),
		about: None,
		state: Some(state_tone),
		level: 2,
		href: None,
		source: super::command_here(&console, Some(environment), "lk cloud test status"),
		index: 3,
		front,
		lead: false,
		back,
	}
	.build(console.turned)
}

#[expect(
	clippy::too_many_lines,
	reason = "builds both non-production and production break-glass/canary control bars for the Test MCP card"
)]
fn controls(
	console: &Console,
	organization: &str,
	project: &str,
	environment: &str,
	policy: &TestMcpPolicyView,
	busy: bool,
) -> Element {
	let state = console.test_mcp;
	let is_prod = policy.environment_kind == EnvironmentKind::Production;
	let org_owned = organization.to_owned();
	let project_owned = project.to_owned();
	let env_owned = environment.to_owned();

	let submit = move |input: TestMcpConfigInput, done_message: &'static str| {
		state.problem.set(None);
		state.notice.set(None);
		state.configure.mutate_with(
			ConfigureTestMcp {
				organization: org_owned.clone(),
				project: project_owned.clone(),
				environment: env_owned.clone(),
				input,
			},
			MutateCallbacks::new()
				.on_success(
					move |res: leptoskit::query::SuccessArgs<
						TestMcpPolicyView,
						ConfigureTestMcp,
						(),
					>| {
						let swept = res.data.swept_accounts;
						let msg = match swept {
							Some(n) if n > 0 => format!(
								"{done_message} Swept {n} synthetic account{}.",
								if n == 1 { "" } else { "s" }
							),
							_ => done_message.to_owned(),
						};
						state.notice.set(Some(msg));
					},
				)
				.on_error(move |err| {
					state.problem.set(Some(rpc_problem(&err.error)));
				}),
		);
	};

	if !is_prod {
		let enable_submit = submit.clone();
		let disable_submit = submit.clone();
		let kill_submit = submit;
		let mut actions = View().class("flex-row flex-wrap items-center gap-2");
		if policy.active {
			actions = actions
				.child(plain_button(
					Kind::Danger,
					"Disable & clean up",
					busy.then_some("Disabling…"),
					move || {
						kill_submit(
							TestMcpConfigInput {
								mode: TestMcpMode::Disabled,
								cleanup: true,
								..TestMcpConfigInput::default()
							},
							"Test & Seeding MCP disabled.",
						);
					},
				))
				.child(plain_button(
					Kind::Secondary,
					"Disable",
					busy.then_some("Disabling…"),
					move || {
						disable_submit(
							TestMcpConfigInput {
								mode: TestMcpMode::Disabled,
								cleanup: false,
								..TestMcpConfigInput::default()
							},
							"Test & Seeding MCP disabled.",
						);
					},
				));
		} else {
			actions = actions.child(plain_button(
				Kind::Primary,
				"Enable Test MCP",
				busy.then_some("Enabling…"),
				move || {
					enable_submit(
						TestMcpConfigInput {
							mode: TestMcpMode::Enabled,
							..TestMcpConfigInput::default()
						},
						"Test & Seeding MCP enabled.",
					);
				},
			));
		}
		return actions;
	}

	// Production controls: require audit reason and fresh sign-in / MFA (enforced server-side).
	let reason_value = state.reason.get();
	let reason_signal = state.reason;
	let reason_input = text_input(
		console,
		&reason_value,
		Keyboard::Text,
		!busy,
		move |text| reason_signal.set(text.to_owned()),
		Arc::new(|| {}),
		None,
	);

	let window_submit = submit.clone();
	let canary_submit = submit.clone();
	let kill_submit = submit;

	let mut row = View().class("flex-row flex-wrap items-center gap-2");
	row = row
		.child(plain_button(
			Kind::Secondary,
			"Open 1h break-glass window",
			busy.then_some("Opening…"),
			move || {
				let reason = state.reason.get().trim().to_owned();
				if reason.is_empty() {
					state.problem.set(Some(
						"Enter an audit reason before opening a production break-glass window."
							.to_owned(),
					));
					return;
				}
				window_submit(
					TestMcpConfigInput {
						mode: TestMcpMode::Window,
						window_minutes: Some(DEFAULT_WINDOW_MINUTES),
						reason: Some(reason),
						..TestMcpConfigInput::default()
					},
					"Opened 1-hour production break-glass window.",
				);
			},
		))
		.child(plain_button(
			Kind::Secondary,
			"Enable canary mode",
			busy.then_some("Enabling…"),
			move || {
				let reason = state.reason.get().trim().to_owned();
				if reason.is_empty() {
					state.problem.set(Some(
						"Enter an audit reason before enabling production canary mode.".to_owned(),
					));
					return;
				}
				canary_submit(
					TestMcpConfigInput {
						mode: TestMcpMode::Canary,
						reason: Some(reason),
						..TestMcpConfigInput::default()
					},
					"Production canary mode enabled.",
				);
			},
		));

	if policy.active {
		row = row.child(plain_button(
			Kind::Danger,
			"Disable & clean up",
			busy.then_some("Disabling…"),
			move || {
				let reason = state.reason.get().trim().to_owned();
				kill_submit(
					TestMcpConfigInput {
						mode: TestMcpMode::Disabled,
						reason: (!reason.is_empty()).then_some(reason),
						cleanup: true,
						..TestMcpConfigInput::default()
					},
					"Production Test & Seeding MCP disabled.",
				);
			},
		));
	}

	View()
		.class("flex-col gap-3 w-full")
		.child(
			Text(
				"Production changes require a fresh sign-in (last 5 minutes) and an audit reason. \
				 Only fixtures marked `canary = true` run when the app opts in.",
			)
			.class(style::MUTED),
		)
		.child(field(
			"test-mcp-prod-reason",
			"Audit reason",
			reason_input,
			None,
		))
		.child(row)
}

fn status_summary(policy: &TestMcpPolicyView) -> (Tone, &'static str, String) {
	match (policy.mode, policy.active) {
		(TestMcpMode::Disabled, _) => (
			Tone::Info,
			"Disabled:",
			"Test & Seeding MCP requests are refused with 403 until enabled.".to_owned(),
		),
		(TestMcpMode::Enabled, true) => (
			Tone::Good,
			"Enabled:",
			"Accepting environment-bound `test_data` tokens for synthetic users and fixtures."
				.to_owned(),
		),
		(TestMcpMode::Window, true) => {
			let until = policy
				.window_expires_at
				.map_or_else(|| "expiry".to_owned(), |ts| ts.to_rfc3339());
			(
				Tone::Warn,
				"Break-glass window active:",
				format!("Auto-closes at `{until}`. Synthetic accounts only."),
			)
		}
		(TestMcpMode::Window, false) => (
			Tone::Info,
			"Window expired:",
			"The last break-glass window closed automatically; requests are refused.".to_owned(),
		),
		(TestMcpMode::Canary, true) => (
			Tone::Warn,
			"Canary mode active:",
			"Accepting `test_canary` tokens for `canary = true` fixtures within strict production caps."
				.to_owned(),
		),
		(_, false) => (
			Tone::Info,
			"Inactive:",
			"Test & Seeding MCP is currently closed.".to_owned(),
		),
	}
}

const fn mode_slug(mode: TestMcpMode) -> &'static str {
	match mode {
		TestMcpMode::Disabled => "disabled",
		TestMcpMode::Enabled => "enabled",
		TestMcpMode::Window => "window",
		TestMcpMode::Canary => "canary",
	}
}

const fn env_kind_slug(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => "production",
		EnvironmentKind::Staging => "staging",
		EnvironmentKind::Preview => "preview",
	}
}
