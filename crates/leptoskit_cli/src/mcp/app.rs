//! App-facing `leptoskit mcp` subcommands (`enable`, `spec`, `list`, `doctor`,
//! `plugin`, `install`, and `call`).

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use camino::Utf8PathBuf;
use clap::Subcommand;
use clap::ValueEnum;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpConfig;
use leptoskit_config::McpExpose;
use leptoskit_mcp::PROTOCOL_VERSION_LATEST;
use leptoskit_mcp_codegen::GenerateContext;
use leptoskit_mcp_codegen::InstallTarget;
use leptoskit_mcp_codegen::ProviderRegistry;
use leptoskit_mcp_codegen::check_generated;
use leptoskit_mcp_codegen::merge_json_mcp_config;
use leptoskit_mcp_codegen::write_generated;
use serde_json::Value;
use serde_json::json;

use crate::mcp::doctor::resolved_endpoint_url;
use crate::mcp::doctor::run_doctor;
use crate::mcp::enable::run_enable;
use crate::mcp::export::acquire_manifest;
use crate::ui;

/// CLI choices for `[mcp].expose`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExposeArg {
	/// Only operations marked `#[mcp::tool]` (recommended default).
	Annotated,
	/// Every `#[api(scope = ...)]` operation unless marked `#[mcp::hidden]`.
	Scoped,
	/// Every non-internal `#[api]` operation unless marked `#[mcp::hidden]`.
	Public,
}

impl From<ExposeArg> for McpExpose {
	fn from(value: ExposeArg) -> Self {
		match value {
			ExposeArg::Annotated => Self::Annotated,
			ExposeArg::Scoped => Self::Scoped,
			ExposeArg::Public => Self::Public,
		}
	}
}

/// CLI choices for `[mcp].auth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AuthArg {
	/// Use `leptoskit_idp` when `[auth.idp]` is configured, otherwise none.
	Auto,
	/// Require OAuth 2.1 access tokens from `leptoskit_idp`.
	Idp,
	/// Require scoped Personal Access Tokens (`pat_...`).
	Pat,
	/// Accept either OAuth 2.1 tokens or scoped PATs.
	IdpAndPat,
	/// Application-provided bearer token verifier.
	Bearer,
	/// Unauthenticated MCP server.
	None,
}

impl From<AuthArg> for McpAuthMode {
	fn from(value: AuthArg) -> Self {
		match value {
			AuthArg::Auto => Self::Auto,
			AuthArg::Idp => Self::Idp,
			AuthArg::Pat => Self::Pat,
			AuthArg::IdpAndPat => Self::IdpAndPat,
			AuthArg::Bearer => Self::Bearer,
			AuthArg::None => Self::None,
		}
	}
}

/// Subcommands under `leptoskit mcp plugin`.
#[derive(Debug, Subcommand)]
pub enum McpPluginCommand {
	/// Generates AI provider plugin bundles, `.mcpb` archives, `TOOLS.md`,
	/// `server.json`, and repository marketplace indexes.
	Generate {
		/// Provider ID(s) to generate (`all`, `claude`, `claude-desktop`,
		/// `chatgpt`, `gemini`, `grok`, `muse`, `cursor`, `vscode`, `registry`,
		/// `generic`, or custom IDs from `[mcp.plugins.custom.*]`).
		#[arg(long)]
		provider: Vec<String>,
		/// Override `[mcp.plugins].out` (relative to project root).
		#[arg(long)]
		out: Option<String>,
		/// Override the MCP endpoint URL written into generated manifests.
		#[arg(long)]
		url: Option<String>,
		/// Read the MCP manifest from a JSON file or URL instead of running
		/// the server binary.
		#[arg(long)]
		from: Option<String>,
		/// Skip emitting repository-root marketplace index files.
		#[arg(long)]
		no_marketplace: bool,
		/// CI drift check: verify generated files match disk without writing.
		#[arg(long)]
		check: bool,
	},
	/// Lists every available built-in and custom MCP provider plugin.
	List,
}

/// Arguments for `leptoskit mcp plugin generate`.
pub(crate) struct PluginGenerateArgs {
	pub provider: Vec<String>,
	pub out: Option<String>,
	pub url: Option<String>,
	pub from: Option<String>,
	pub no_marketplace: bool,
	pub check: bool,
}

/// Runs `leptoskit mcp enable`.
pub(crate) fn enable(expose: ExposeArg, auth: AuthArg, dry_run: bool) -> Result<()> {
	let (_config, root) = LeptoskitConfig::load()?;
	run_enable(&root, expose.into(), auth.into(), dry_run)
}

/// Runs `leptoskit mcp spec`.
pub(crate) fn spec(out: Option<String>, from: Option<&str>) -> Result<()> {
	let (config, root) = load_project()?;
	let manifest = acquire_manifest(&config, &root, from)?;
	let mut text = manifest
		.to_json_pretty()
		.context("serializing MCP manifest JSON")?;
	text.push('\n');

	match out {
		Some(rel) => {
			let path = root.join(rel);
			if let Some(parent) = path.parent() {
				std::fs::create_dir_all(parent)
					.with_context(|| format!("could not create {parent}"))?;
			}

			std::fs::write(&path, text).with_context(|| format!("could not write {path}"))?;
			ui::success(format!(
				"wrote MCP manifest ({} tool(s)) to {path}",
				manifest.tools.len()
			));
		}
		None => print!("{text}"),
	}

	Ok(())
}

/// Runs `leptoskit mcp list`.
pub(crate) fn list(from: Option<&str>) -> Result<()> {
	let (config, root) = load_project()?;
	let manifest = acquire_manifest(&config, &root, from)?;
	ui::heading("mcp list", &manifest.title);

	if !manifest.levels.is_empty() {
		println!("Access levels:");

		for level in &manifest.levels {
			let cap = if level.default_cap {
				" [default cap]"
			} else {
				""
			};

			println!(
				"  {:<18} {:<16} {}{cap}",
				level.title, level.scope, level.description
			);
		}

		println!();
	}

	if manifest.tools.is_empty() {
		println!("No MCP tools published; mark operations with `#[leptoskit::mcp::tool]`.");
	} else {
		let name_w = manifest
			.tools
			.iter()
			.map(|tool| tool.name.len())
			.max()
			.unwrap_or(4);
		println!(
			"{:<name_w$}  {:<15}  {:<20}  DESCRIPTION",
			"TOOL", "REVIEW CLASS", "SCOPES"
		);

		for tool in &manifest.tools {
			let scopes = if tool.scopes.is_empty() {
				"public".to_owned()
			} else {
				tool.scopes.join(",")
			};

			let desc = tool.description.lines().next().unwrap_or_default().trim();
			println!(
				"{:<name_w$}  {:<15}  {:<20}  {desc}",
				tool.name,
				tool.review_class.display_label(),
				scopes
			);
		}
	}

	print_extras(&manifest);
	Ok(())
}

/// Runs `leptoskit mcp doctor`.
pub(crate) fn doctor(release: bool, from: Option<&str>) -> Result<()> {
	let (config, root) = load_project()?;

	let manifest = match from {
		Some(source) => Some(acquire_manifest(&config, &root, Some(source))?),
		None => None,
	};

	run_doctor(&config, root.as_std_path(), release, manifest.as_ref())
}

/// Runs `leptoskit mcp plugin <subcommand>`.
pub(crate) fn plugin(command: McpPluginCommand) -> Result<()> {
	match command {
		McpPluginCommand::Generate {
			provider,
			out,
			url,
			from,
			no_marketplace,
			check,
		} => plugin_generate(PluginGenerateArgs {
			provider,
			out,
			url,
			from,
			no_marketplace,
			check,
		}),
		McpPluginCommand::List => {
			plugin_list();
			Ok(())
		}
	}
}

fn plugin_list() {
	let config = LeptoskitConfig::load().ok().map(|(cfg, _)| cfg);
	let mut registry = ProviderRegistry::with_builtins();

	if let Some(mcp) = config.as_ref().and_then(|cfg| cfg.mcp.as_ref()) {
		registry.register_from_config(&mcp.plugins);
	}

	let id_w = registry
		.providers()
		.map(|provider| provider.id().len())
		.max()
		.unwrap_or(8);

	for provider in registry.providers() {
		println!(
			"{:<id_w$}  {:<26}  {}",
			provider.id(),
			provider.display_name(),
			provider.description()
		);
	}
}

fn plugin_generate(args: PluginGenerateArgs) -> Result<()> {
	let (config, root) = load_project()?;
	let mcp = config.mcp.clone().unwrap_or_default();
	let manifest = acquire_manifest(&config, &root, args.from.as_deref())?;
	let endpoint = resolved_endpoint_url(&config, &mcp, args.url.as_deref());

	let mut plugins_cfg = mcp.plugins.clone();

	if let Some(out) = args.out {
		plugins_cfg.out = PathBuf::from(out);
	}

	let ctx = GenerateContext::new(&manifest, &plugins_cfg, endpoint)
		.with_project_root(root.as_std_path())
		.with_marketplace(plugins_cfg.marketplace && !args.no_marketplace);

	let mut registry = ProviderRegistry::with_builtins();
	registry.register_from_config(&plugins_cfg);
	let files = registry
		.generate(&ctx, &args.provider)
		.context("generating MCP provider plugins")?;

	let bundle_dir = root.as_std_path().join(&plugins_cfg.out).join(ctx.slug());

	if args.check {
		let drift = check_generated(root.as_std_path(), &bundle_dir, &files)?;

		if drift.is_clean() {
			ui::success(format!(
				"{} generated MCP plugin file(s) are up to date",
				drift.in_sync.len()
			));

			return Ok(());
		}

		for path in &drift.missing {
			eprintln!("missing: {}", path.display());
		}

		for path in &drift.drifted {
			eprintln!("drifted: {}", path.display());
		}

		anyhow::bail!(
			"MCP plugin drift detected ({} missing, {} drifted); run `leptoskit mcp plugin \
			 generate`",
			drift.missing.len(),
			drift.drifted.len()
		);
	}

	let report = write_generated(root.as_std_path(), &bundle_dir, &files)?;
	ui::success(format!(
		"generated MCP plugins in {} ({} written, {} unchanged)",
		bundle_dir.display(),
		report.written.len(),
		report.unchanged.len()
	));
	Ok(())
}

/// Runs `leptoskit mcp install <provider>`.
pub(crate) fn install(
	provider_id: &str,
	url: Option<&str>,
	from: Option<&str>,
	local: bool,
	dry_run: bool,
) -> Result<()> {
	let (config, root) = load_project()?;
	let mcp = config.mcp.clone().unwrap_or_default();

	let manifest = match from {
		Some(source) => acquire_manifest(&config, &root, Some(source))?,
		None => minimal_manifest(&config, &mcp),
	};

	let endpoint = resolved_endpoint_url(&config, &mcp, url);
	let ctx = GenerateContext::new(&manifest, &mcp.plugins, endpoint)
		.with_project_root(root.as_std_path());

	let mut registry = ProviderRegistry::with_builtins();
	registry.register_from_config(&mcp.plugins);
	let normalized = provider_id.trim().to_ascii_lowercase();
	let Some(provider) = registry.provider(&normalized) else {
		anyhow::bail!(
			"unknown MCP provider `{provider_id}`; available: {}",
			registry.provider_ids().join(", ")
		);
	};

	let home_dir = user_home_dir();
	let Some(target) =
		provider.install_target(&ctx, home_dir.as_deref(), Some(root.as_std_path()), local)
	else {
		anyhow::bail!(
			"provider `{}` does not declare an interactive installer; run `leptoskit mcp plugin \
			 generate --provider {}` instead",
			provider.id(),
			provider.id()
		);
	};

	execute_install_target(provider.display_name(), &target, dry_run)
}

fn execute_install_target(display_name: &str, target: &InstallTarget, dry_run: bool) -> Result<()> {
	match target {
		InstallTarget::JsonConfigMerge {
			config_path,
			root_key,
			server_key,
			entry,
			note,
		} => {
			let outcome = merge_json_mcp_config(config_path, root_key, server_key, entry, dry_run)?;
			if dry_run {
				println!(
					"# Would write {}:\n{}",
					outcome.path.display(),
					outcome.rendered
				);
			} else if outcome.changed {
				ui::success(format!(
					"configured {display_name} in {}",
					outcome.path.display()
				));
			} else {
				ui::skipped(format!(
					"{display_name} already configured in {}",
					outcome.path.display()
				));
			}
			if let Some(note) = note {
				println!("{note}");
			}

			Ok(())
		}
		InstallTarget::Deeplink { url, instructions } => {
			println!("{display_name} install link:\n  {url}\n\n{instructions}");
			Ok(())
		}
		InstallTarget::Instructions { steps } => {
			println!("{steps}");
			Ok(())
		}
		_ => anyhow::bail!("unsupported install target for {display_name}"),
	}
}

/// Runs `leptoskit mcp call <tool>` against a live Streamable HTTP MCP server.
pub(crate) fn call_tool(
	tool: &str,
	url: Option<String>,
	token: Option<String>,
	args_json: &str,
	protocol_version: &str,
) -> Result<()> {
	let endpoint = if let Some(explicit) = url {
		explicit
	} else {
		let (config, _root) = load_project()?;
		let mcp = config.mcp.clone().unwrap_or_default();
		resolved_endpoint_url(&config, &mcp, None)
	};

	let arguments: Value =
		serde_json::from_str(args_json).context("parsing `--args` as a JSON object")?;
	anyhow::ensure!(
		arguments.is_object(),
		"`--args` must be a JSON object (e.g. '{{\"limit\": 5}}')"
	);

	let body = json!({
		"jsonrpc": "2.0",
		"id": 1,
		"method": "tools/call",
		"params": {
			"name": tool,
			"arguments": arguments,
		}
	});

	let bearer = token.or_else(|| std::env::var("LEPTOSKIT_MCP_TOKEN").ok());
	let mut request = ureq::post(&endpoint)
		.header("Content-Type", "application/json")
		.header("Accept", "application/json")
		.header("MCP-Protocol-Version", protocol_version);

	if let Some(tok) = bearer.as_deref().filter(|t| !t.trim().is_empty()) {
		request = request.header("Authorization", &format!("Bearer {}", tok.trim()));
	}

	let mut response = request
		.send_json(&body)
		.with_context(|| format!("calling MCP tool `{tool}` at {endpoint}"))?;
	let reply: Value = response
		.body_mut()
		.read_json()
		.context("parsing JSON-RPC response from MCP server")?;

	println!("{}", serde_json::to_string_pretty(&reply)?);

	if let Some(error) = reply.get("error") {
		let message = error
			.get("message")
			.and_then(Value::as_str)
			.unwrap_or("MCP tool call failed");
		anyhow::bail!("MCP error: {message}");
	}

	if reply
		.get("result")
		.and_then(|res| res.get("isError"))
		.and_then(Value::as_bool)
		== Some(true)
	{
		anyhow::bail!("MCP tool `{tool}` returned an error result");
	}
	Ok(())
}

fn load_project() -> Result<(LeptoskitConfig, Utf8PathBuf)> {
	let (config, root) = LeptoskitConfig::load()?;
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;
	Ok((config, root))
}

fn minimal_manifest(config: &LeptoskitConfig, mcp: &McpConfig) -> leptoskit_mcp::McpManifest {
	let name = mcp.name.clone().unwrap_or_else(|| config.app.name.clone());
	let title = mcp.title.clone().unwrap_or_else(|| name.clone());
	let value = json!({
		"manifestVersion": leptoskit_mcp::MANIFEST_VERSION,
		"name": name,
		"title": title,
		"version": config.app.version.to_string(),
		"description": mcp.description,
		"path": mcp.path,
		"protocolVersion": PROTOCOL_VERSION_LATEST,
		"supportedVersions": [PROTOCOL_VERSION_LATEST],
		"authMode": "auto",
		"expose": mcp.expose.as_str(),
		"tools": [],
		"resources": [],
		"resourceTemplates": [],
		"prompts": [],
	});
	serde_json::from_value(value).expect("minimal manifest is valid")
}

fn user_home_dir() -> Option<PathBuf> {
	std::env::var_os("HOME")
		.or_else(|| std::env::var_os("USERPROFILE"))
		.map(PathBuf::from)
		.filter(|dir| !dir.as_os_str().is_empty())
}

fn print_extras(manifest: &leptoskit_mcp::McpManifest) {
	if !manifest.resources.is_empty() || !manifest.resource_templates.is_empty() {
		println!("\nResources:");

		for res in &manifest.resources {
			println!("  {}  ({})", res.uri, res.name);
		}

		for tpl in &manifest.resource_templates {
			println!("  {}  ({})", tpl.uri_template, tpl.name);
		}
	}

	if !manifest.prompts.is_empty() {
		println!("\nPrompts:");

		for prompt in &manifest.prompts {
			println!("  {}  {}", prompt.name, prompt.description);
		}
	}
}

/// Ensures `Path` import is used across platforms.
const _: Option<&Path> = None;
