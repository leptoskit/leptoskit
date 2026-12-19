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
pub fn parse<T: clap::Parser>(
	name: &'static str,
	decorate: impl FnOnce(Command) -> Command,
) -> Option<T> {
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
	let matches = root.get_matches_from(args);
	let Some(request) = matches.subcommand_matches(name) else {
		return Some(T::from_arg_matches(&matches).unwrap_or_else(|error| error.exit()));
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
	if name != "snapshot" {
		// MonoChange omits the metadata command by name. Temporarily give
		// the real RPC its unused alternate name so it survives extraction.
		surface = surface.mut_subcommand("snapshot", |rpc| rpc.name(name));
	}
	let mut snapshot = snapshot_from_clap(&surface);
	if name != "snapshot" {
		snapshot.standard_entrypoints.snapshot.commands = vec![vec![name.to_owned()]];
		for node in &mut snapshot.commands {
			if node.path == [name] {
				"snapshot".clone_into(&mut node.path[0]);
			}
		}
	}
	let Some(subtree) = snapshot.subtree(&path) else {
		surface
			.error(
				ErrorKind::InvalidSubcommand,
				format!("snapshot command path not found: {}", path.join(" ")),
			)
			.exit();
	};
	let json = subtree
		.view(view)
		.to_json()
		.unwrap_or_else(|error| clap::Error::raw(ErrorKind::Io, error).exit());
	print!("{json}");
	None
}
