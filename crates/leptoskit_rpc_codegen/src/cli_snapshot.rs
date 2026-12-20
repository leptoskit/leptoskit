//! Offline command discovery shared by leptoskit and generated RPC binaries.

use clap::Arg;
use clap::ArgAction;
use clap::Command;
use clap::error::ErrorKind;
use monochange_snapshot::SnapshotView;
use monochange_snapshot::snapshot_from_clap;

fn flag() -> Arg {
	Arg::new("snapshot")
		.long("snapshot")
		.help("Print a normalized JSON snapshot for this command subtree")
		.action(ArgAction::SetTrue)
}

/// Add the discovery entry points to help and completions.
pub fn command(root: Command, name: &'static str) -> Command {
	root.arg(flag().exclusive(true)).subcommand(
		Command::new(name)
			.about("Print a normalized JSON snapshot of the CLI surface")
			.arg(
				Arg::new("view")
					.long("view")
					.default_value("full")
					.value_parser(["full", "light", "index"])
					.help("Snapshot view to render"),
			)
			.arg(
				Arg::new("command")
					.num_args(0..)
					.help("Optional command path to render"),
			),
	)
}

/// Answer discovery before running any project or application code. Only ordinary
/// invocations need the project's extra help text.
#[allow(dead_code)] // Standalone binaries use try_parse to format errors.
pub fn parse<T: clap::Parser>(
	name: &'static str,
	decorate: impl FnOnce(Command) -> Command,
) -> Option<T> {
	try_parse::<T>(name, decorate).unwrap_or_else(|error| error.exit())
}

/// Like [`parse`], allowing callers to report usage errors in their own format.
///
/// # Errors
///
/// Returns clap usage, help and version responses, or a snapshot rendering error.
pub fn try_parse<T: clap::Parser>(
	name: &'static str,
	decorate: impl FnOnce(Command) -> Command,
) -> Result<Option<T>, clap::Error> {
	let mut args: Vec<_> = std::env::args_os().collect();
	// A leading flag selects the root. Only rewrite a subtree flag when
	// bare: --snapshot VALUE and arguments forwarded after -- belong to
	// the original command.
	if args.get(1).is_some_and(|arg| arg == "--snapshot") {
		args.truncate(1);
		args.push(name.into());
	} else if args.last().is_some_and(|arg| arg == "--snapshot")
		&& !args.iter().any(|arg| arg == "--")
	{
		args.pop();
		args.insert(1, name.into());
	}

	let mut root = command(T::command(), name);

	if !args.iter().skip(1).any(|arg| arg == name) {
		root = decorate(root);
	}

	let matches = root.try_get_matches_from(args)?;
	let Some(request) = matches.subcommand_matches(name) else {
		return T::from_arg_matches(&matches).map(Some);
	};

	let mut surface = T::command().arg(flag().global(true));
	let mut path = Vec::new();
	let mut current = &surface;

	for segment in request.get_many::<String>("command").into_iter().flatten() {
		// Resolve clap aliases before selecting the canonical snapshot path.
		if let Some(child) = current.find_subcommand(segment) {
			path.push(child.get_name().to_owned());
			current = child;
		} else {
			path.push(segment.clone());
		}
	}

	let view = match request.get_one::<String>("view").map(String::as_str) {
		Some("light") => SnapshotView::Light,
		Some("index") => SnapshotView::Index,
		_ => SnapshotView::Full,
	};

	// Extract the unbuilt tree so clap doesn't duplicate inherited flags on
	// every child. The flag is global for discovery only, so a local argument
	// named snapshot never inherits a boolean default during RPC dispatch.
	surface = surface.mut_subcommands(preserve);
	let mut snapshot = snapshot_from_clap(&surface);
	snapshot.standard_entrypoints.snapshot.commands = vec![vec![name.to_owned()]];
	restore(&mut snapshot.commands);
	let Some(subtree) = snapshot.subtree(&path) else {
		return Err(surface.error(
			ErrorKind::InvalidSubcommand,
			format!("snapshot command path not found: {}", path.join(" ")),
		));
	};
	let json = subtree
		.view(view)
		.to_json()
		.map_err(|error| clap::Error::raw(ErrorKind::Io, error))?;
	print!("{json}");
	Ok(None)
}

// MonoChange skips any command named snapshot, including nested verbs.
// A name outside the kebab-case command alphabet preserves RPCs during
// extraction. Restore their paths before selecting a subtree.
fn preserve(command: Command) -> Command {
	let command = if command.get_name() == "snapshot" {
		command.name("__rpc_snapshot")
	} else {
		command
	};

	command.mut_subcommands(preserve)
}

fn restore(nodes: &mut [monochange_snapshot::CommandNode]) {
	for node in nodes {
		for word in &mut node.path {
			if word == "__rpc_snapshot" {
				"snapshot".clone_into(word);
			}
		}

		restore(&mut node.commands);
	}
}
