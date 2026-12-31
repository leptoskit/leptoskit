//! Build and distribute the app's standalone command-line client.

mod build;
mod commands;
pub(crate) mod downloads;
mod publish;
pub mod release;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use camino::Utf8PathBuf;
use clap::Args;
use clap::Subcommand;
use leptoskit_config::CONFIG_FILE;
use leptoskit_config::CliConfig;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::cli::Provider;
use leptoskit_config::cli::TARGETS;
use leptoskit_rpc_codegen::ApiSpec;
use leptoskit_rpc_codegen::AppCliParts;
use leptoskit_rpc_codegen::CliUpdates;
use leptoskit_rpc_codegen::GenerateOptions;
use leptoskit_rpc_codegen::Generated;
use leptoskit_rpc_codegen::TargetLanguage;
use sha2::Digest;
use sha2::Sha256;

use crate::rpc;

/// `lk cli` subcommands.
#[derive(Debug, Subcommand)]
pub enum AppCliCommand {
	/// Enable the app CLI in `leptoskit.toml`. Only annotated commands are eligible.
	Enable {
		/// Print the edited configuration without writing it.
		#[arg(long)]
		dry_run: bool,
		/// Also install a GitHub Actions workflow for native release builds.
		#[arg(long)]
		workflow: bool,
	},
	/// Export only the app CLI operations and their schemas for native builders.
	Spec {
		/// Write the spec to this file relative to the project root.
		#[arg(long)]
		out: PathBuf,
	},
	/// Generate the client and compile an optimized executable.
	Generate {
		#[command(flatten)]
		input: Input,
		/// Rust target triple, defaulting to `cli.target` or the host.
		#[arg(long)]
		target: Option<String>,
	},
	/// Build, package, sign and publish one release for all selected targets.
	Publish {
		#[command(flatten)]
		input: Input,
		/// Rust target triple. Repeat to override `cli.publish.targets`.
		#[arg(long)]
		target: Vec<String>,
		/// Package trusted native builds from this directory instead of compiling locally.
		#[arg(long, value_name = "DIR")]
		artifacts: Option<PathBuf>,
		/// Build and package locally without credentials or uploads.
		#[arg(long)]
		dry_run: bool,
	},
}

/// Options common to generation and release.
#[derive(Debug, Args)]
pub struct Input {
	/// Read an RPC specification file or URL instead of running the server.
	#[arg(long)]
	from: Option<String>,
	/// Override the embedded RPC server origin.
	#[arg(long)]
	server_url: Option<String>,
}

fn workflow_template() -> String {
	include_str!("release.yml").replace("__VERSION__", env!("CARGO_PKG_VERSION"))
}

fn enable(root: &Path, dry_run: bool, workflow: bool) -> Result<()> {
	let path = root.join(CONFIG_FILE);
	let raw = fs::read_to_string(&path)?;
	let mut doc = raw.parse::<toml_edit::DocumentMut>()?;

	if !doc.contains_key("cli") {
		doc.insert("cli", toml_edit::Item::Table(toml_edit::Table::new()));
	}

	let enabled = &mut doc["cli"]["enabled"];

	if enabled.as_bool() != Some(true) {
		let mut value = toml_edit::Value::from(true);

		if let Some(old) = enabled.as_value() {
			*value.decor_mut() = old.decor().clone();
		}
		*enabled = toml_edit::Item::Value(value);
	}

	let rendered = doc.to_string();
	LeptoskitConfig::from_toml(&rendered, root)?;

	if dry_run {
		print!("{rendered}");

		if workflow {
			print!("{}", workflow_template());
		}

		return Ok(());
	}

	if workflow {
		let github = directory(root, ".github")?;
		let workflows = directory(&github, "workflows")?;
		write_once(
			&workflows.join("app-cli.yml"),
			workflow_template().as_bytes(),
		)?;
	}

	if raw != rendered {
		fs::write(&path, rendered)?;
	}

	println!(
		"App CLI enabled. Annotate scoped RPCs with #[api(agent, ...)], then run lk cli generate."
	);
	Ok(())
}

fn directory(parent: &Path, name: &str) -> Result<PathBuf> {
	let path = parent.join(name);

	if !path.try_exists()? {
		fs::create_dir(&path)?;
	}

	ensure!(
		path.symlink_metadata()?.is_dir(),
		"expected a directory, not a link or file at {}",
		path.display()
	);
	Ok(path)
}

fn write_once(path: &Path, bytes: &[u8]) -> Result<()> {
	use std::io::Write;

	if path.try_exists()? {
		ensure!(
			path.symlink_metadata()?.is_file() && fs::read(path)? == bytes,
			"refusing to overwrite {}",
			path.display()
		);
	} else {
		fs::File::create_new(path)?.write_all(bytes)?;
	}

	Ok(())
}

fn workspace(root: &Path) -> Result<PathBuf> {
	let dir = directory(&directory(root, ".leptoskit")?, "cli")?;
	let marker = dir.join(".gitignore");
	ensure!(
		marker.try_exists()? || dir.read_dir()?.next().is_none(),
		"refusing to manage nonempty output directory {}",
		dir.display()
	);
	write_once(&marker, b"*\n")?;
	Ok(dir)
}

/// The exposure boundary shared by every build and release, including CI imports.
fn approved_spec(config: &LeptoskitConfig, spec: &ApiSpec) -> Result<ApiSpec> {
	// Validate identities against the original spec. Filtering first could
	// hide a second function with the same name or route.
	let allowed = &config.cli.operations;
	let eligible: std::collections::BTreeSet<_> = spec
		.app_cli_operations()?
		.into_iter()
		.map(|op| op.function.name.as_str())
		.collect();
	let selected = spec.published(false, &config.rpc.exclude).filtered_by(
		|f| eligible.contains(f.name.as_str()) && (allowed.is_empty() || allowed.contains(&f.name)),
		|_| false,
	);

	for name in allowed {
		ensure!(
			selected.functions.iter().any(|f| &f.name == name),
			"cli.operations entry `{name}` must name a public, non-excluded RPC opted into the CLI"
		);
	}

	ensure!(
		!selected.functions.is_empty(),
		"no eligible CLI operations. Annotate a public RPC with #[api(agent, scope = \"...\")]"
	);
	Ok(selected)
}

fn generate(
	config: &LeptoskitConfig,
	spec: &ApiSpec,
	url: Option<String>,
	commands: Option<&commands::Crate>,
) -> Result<Generated> {
	let spec = approved_spec(config, spec)?;
	let (wire, default_wire) = rpc::resolve_transports(config, &[], None)?;
	let server_url = url
		.or_else(|| config.cli.server_url.clone())
		.or_else(|| config.rpc.servers.first().cloned())
		.or_else(|| spec.servers.first().cloned());

	if let Some(origin) = &server_url {
		CliConfig::validate_server(origin)?;
	}

	let options = GenerateOptions {
		language: TargetLanguage::Cli,
		out_dir: PathBuf::new(),
		package_name: name(config).to_owned(),
		version: Some(config.app.version.to_string()),
		server_url,
		include_internal: false,
		exclude: Vec::new(),
		wire,
		default_wire,
	};
	let diagnostics = spec.diagnostics(&options);
	ensure!(
		diagnostics.is_empty(),
		"cannot build the CLI without losing RPC structure:\n{}",
		diagnostics
			.iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.join("\n")
	);

	let updates = if let Some(key) = config.cli.publish.public_key.as_deref() {
		ensure!(
			key.len() == 64
				&& key
					.bytes()
					.all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
			"cli.publish.public_key must be 64 lowercase hex characters"
		);
		Some(CliUpdates {
			app: &config.app.name,
			public_key: key,
			default_manifest: options
				.server_url
				.as_deref()
				.filter(|_| config.cli.publish.provider == Provider::Cloud)
				.map(|origin| format!("{}/assets/cli/manifest.json", origin.trim_end_matches('/'))),
		})
	} else {
		None
	};

	Ok(spec.generate_app_cli_with(
		&options,
		AppCliParts {
			updates,
			commands: commands.map(commands::Crate::dependency),
		},
	)?)
}

fn name(config: &LeptoskitConfig) -> &str {
	config.cli.name.as_deref().unwrap_or(&config.app.name)
}

fn targets(config: &CliConfig, mut requested: Vec<String>, publish: bool) -> Result<Vec<String>> {
	if requested.is_empty() && publish {
		requested.clone_from(&config.publish.targets);
	}

	if requested.is_empty() {
		let target = match config.target.as_deref() {
			Some(target) => target,
			None => crate::wasm::host_target_triple()
				.context("cannot determine rustc host, pass --target <triple>")?,
		};

		requested.push(target.to_owned());
	}

	for (i, target) in requested.iter().enumerate() {
		ensure!(
			TARGETS.contains(&target.as_str()),
			"unsupported CLI target `{target}`. Choose from {}",
			TARGETS.join(", ")
		);
		ensure!(
			!requested[..i].contains(target),
			"duplicate target `{target}`"
		);
	}

	requested.sort();
	Ok(requested)
}

fn sha256(bytes: &[u8]) -> String {
	hex::encode(Sha256::digest(bytes))
}

/// Run the selected app CLI action from the project root.
pub fn run(command: AppCliCommand) -> Result<()> {
	let (config, root) = LeptoskitConfig::load()?;
	let root = Utf8PathBuf::from_path_buf(root)
		.map_err(|_| anyhow::anyhow!("project path is not UTF-8"))?;

	if !matches!(command, AppCliCommand::Enable { .. }) {
		ensure!(config.cli.enabled, "run lk cli enable first");
	}

	let (input, requested, publish) = match command {
		AppCliCommand::Enable { dry_run, workflow } => {
			return enable(root.as_std_path(), dry_run, workflow);
		}
		AppCliCommand::Spec { out } => {
			let spec = approved_spec(&config, &rpc::acquire_spec(&config, &root, None)?)?;
			return write_once(&root.as_std_path().join(out), spec.to_json()?.as_bytes());
		}
		AppCliCommand::Generate { input, target } => (input, target.into_iter().collect(), None),
		AppCliCommand::Publish {
			input,
			target,
			artifacts,
			dry_run,
		} => {
			let signer = publish::Signer::load(&config, dry_run)?;
			(input, target, Some((artifacts, signer)))
		}
	};

	let targets = targets(&config.cli, requested, publish.is_some())?;
	let spec = rpc::acquire_spec(&config, &root, input.from.as_deref())?;
	let commands = commands::Crate::load(root.as_std_path(), &config.cli)?;
	let generated = generate(&config, &spec, input.server_url, commands.as_ref())?;

	let dir = workspace(root.as_std_path())?;
	let lock = fs::OpenOptions::new()
		.read(true)
		.write(true)
		.open(dir.join(".gitignore"))?;
	lock.try_lock()
		.context("another CLI build is using this project")?;
	let mut project = build::Project::new(name(&config), &generated, &dir)?;
	project.commands = commands;

	if let Some((artifacts, signer)) = publish {
		let artifacts = artifacts.map(|path| root.as_std_path().join(path));
		publish::run(signer, &dir, &project, &targets, artifacts.as_deref())
	} else {
		project.compile(&targets[0])?;
		Ok(())
	}
}
