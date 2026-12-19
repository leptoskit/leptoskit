//! Opt-in operations shared by app commands and MCP tools.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

use crate::ApiFunction;
use crate::ApiKind;
use crate::ApiSpec;
use crate::CodegenError;
use crate::HttpInput;
use crate::HttpOutput;

/// How a client should present the effects of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEffect {
	/// A query.
	Read,
	/// A mutation or action.
	Write,
	/// A write requiring explicit approval.
	Destructive,
}

/// Agent metadata. Descriptors borrow static strings and exported specs own them.
/// The function supplies its description, argument schemas and required scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOperation<S = String> {
	/// Include this command in the app CLI.
	pub cli: bool,
	/// Offer this operation to the MCP registry, subject to server policy.
	pub mcp: bool,
	/// Optional command group.
	pub group: Option<S>,
	/// Command name within the group or at the root.
	pub verb: S,
	/// The effect shared by both surfaces.
	pub effect: AgentEffect,
	/// Approval prompt for sensitive operations.
	pub confirm: Option<S>,
}

impl AgentOperation<&str> {
	/// Copy a static descriptor into an exported specification.
	#[must_use]
	pub fn into_owned(self) -> AgentOperation {
		AgentOperation {
			cli: self.cli,
			mcp: self.mcp,
			group: self.group.map(str::to_owned),
			verb: self.verb.to_owned(),
			effect: self.effect,
			confirm: self.confirm.map(str::to_owned),
		}
	}
}

/// A selected command and the RPC operation it calls.
#[derive(Debug, Clone, Copy)]
pub struct AppCliOperation<'a> {
	/// Transport, schemas, docs and scopes.
	pub function: &'a ApiFunction,
	/// Command and effect metadata.
	pub agent: &'a AgentOperation,
}

impl ApiSpec {
	/// Select only explicitly enabled app commands in spec order. Legacy RPC
	/// client generation continues to use the full function list.
	///
	/// # Errors
	///
	/// Rejects ambiguous commands and exports without a safe one-shot RPC
	/// route, scope policy or supported approval mechanism.
	pub fn app_cli_operations(&self) -> Result<Vec<AppCliOperation<'_>>, CodegenError> {
		let mut names = BTreeMap::new();
		let mut routes = BTreeMap::new();

		for function in &self.functions {
			*names.entry(&function.name).or_insert(0usize) += 1;
			*routes
				.entry((&function.method, &function.path))
				.or_insert(0usize) += 1;
		}

		let mut selected = Vec::new();
		let mut commands = BTreeMap::new();
		let mut groups = BTreeSet::new();
		let mut roots = BTreeSet::new();

		for function in &self.functions {
			let Some(agent) = function.agent.as_ref().filter(|agent| agent.cli) else {
				continue;
			};
			let error = |reason: &str| CodegenError::AppCli {
				operation: function.name.clone(),
				reason: reason.to_owned(),
			};

			if function.internal || function.docs.trim().is_empty() {
				return Err(error("expected a documented public operation"));
			}

			if agent
				.confirm
				.as_ref()
				.is_some_and(|prompt| prompt.trim().is_empty() || agent.effect == AgentEffect::Read)
				|| (agent.effect == AgentEffect::Destructive && agent.confirm.is_none())
			{
				return Err(error("expected a nonempty confirmation prompt on a write"));
			}
			if !matches!(
				(function.kind, agent.effect),
				(ApiKind::Query, AgentEffect::Read)
					| (
						ApiKind::Mutation | ApiKind::Action,
						AgentEffect::Write | AgentEffect::Destructive
					)
			) || function.method != "POST"
				|| function.input != HttpInput::Json
				|| function.output != HttpOutput::Json
				|| !safe_route(&self.rpc_path, function)
			{
				return Err(error(
					"expected a matching JSON POST query, mutation or action",
				));
			}

			if function.scopes.is_empty()
				|| function.scopes.iter().any(|scope| {
					scope.is_empty()
						|| !scope
							.bytes()
							.all(|b| matches!(b, 0x21 | 0x23..=0x5b | 0x5d..=0x7e))
				}) {
				return Err(error("expected explicit, valid OAuth scopes"));
			}

			if names[&function.name] != 1 || routes[&(&function.method, &function.path)] != 1 {
				return Err(error("duplicate RPC name or route"));
			}

			let mut arguments = BTreeSet::new();

			if function
				.params
				.iter()
				.any(|param| param.name.trim().is_empty() || !arguments.insert(&param.name))
			{
				return Err(error("empty or duplicate RPC argument name"));
			}
			let group = agent.group.as_deref();
			let verb = agent.verb.as_str();

			if !command_word(verb) || group.is_some_and(|g| !command_word(g)) {
				return Err(error(
					"expected lowercase kebab-case command names other than help",
				));
			}

			let root = group.unwrap_or(verb);

			if matches!(root, "snapshot" | "discover" | "describe" | "completions") {
				return Err(error(&format!(
					"`{root}` is reserved for an offline app command"
				)));
			}
			let conflict = if let Some(group) = group {
				groups.insert(group);
				roots.contains(group)
			} else {
				roots.insert(verb);
				groups.contains(verb)
			};

			if conflict {
				return Err(error("a root command and a group have the same name"));
			}

			if let Some(first) = commands.insert((group, verb), &function.name) {
				return Err(error(&format!("duplicate command with `{first}`")));
			}

			selected.push(AppCliOperation { function, agent });
		}

		Ok(selected)
	}
}

fn command_word(word: &str) -> bool {
	word != "help"
		&& word.split('-').all(|part| {
			!part.is_empty()
				&& part
					.bytes()
					.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
		})
}

pub(crate) fn safe_route(prefix: &str, function: &ApiFunction) -> bool {
	let Some(path) = function.path.strip_prefix('/') else {
		return false;
	};
	function.path == format!("{}/{}", prefix.trim_end_matches('/'), function.name)
		&& !function.name.contains('/')
		&& path.split('/').all(|part| {
			!matches!(part, "" | "." | "..")
				&& part
					.bytes()
					.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
		})
}
