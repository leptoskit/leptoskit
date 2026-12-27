//! `leptoskit review`: a person uses the app before and after a change, while
//! whoever made the change shows them around.
//!
//! The command runs both versions with `leptoskit dev`, and one server in
//! front of them: a page with the tour, and an address for each version. The
//! versions report what they show, so the review knows where the person is,
//! says what is different there, and outlines it in the app. An agent leads
//! the tour and hears what the person thinks with the other subcommands, or
//! the MCP tools. See `docs/agents/guided-reviews.md`.

mod address;
mod app;
mod checkout;
pub(crate) mod client;
mod comment;
mod follow;
mod page;
mod panel;
mod phone;
mod report;
mod server;
mod share;
mod side;
#[cfg(test)]
mod tests;
mod tour;

use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use clap::Args;
use clap::Subcommand;
use leptoskit_config::LeptoskitConfig;
use leptoskit_devtools_protocol::Platform;
use leptoskit_review::Action;
use leptoskit_review::By;
use leptoskit_review::Entry;
use leptoskit_review::Frames;
use leptoskit_review::Links;
use leptoskit_review::Review;
use leptoskit_review::Room;
use leptoskit_review::Side;

use self::address::Addresses;
use self::checkout::Versions;
use self::client::Client;
use crate::github::PullRequest;
use crate::ui::BOLD;
use crate::ui::DIM;

/// The port the review's page takes when it is free. The versions take the
/// two after it.
const PORT: u16 = 7350;

/// `leptoskit review`.
#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct ReviewArgs {
	#[command(subcommand)]
	command: Option<ReviewCommand>,
	#[command(flatten)]
	start: StartArgs,
}

/// What a review starts with.
#[derive(Debug, Args)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "each bool is an independent `review` flag"
)]
struct StartArgs {
	/// The branch or commit to compare with. Without it, where this branch
	/// left the main one.
	#[arg(long, value_name = "COMMIT")]
	base: Option<String>,
	/// Review a pull request instead of the working directory.
	#[arg(long, value_name = "NUMBER")]
	pr: Option<u64>,
	/// The tour to follow, as TOML or JSON. Without it, one is made from the
	/// files that changed.
	#[arg(long, value_name = "FILE")]
	tour: Option<PathBuf>,
	/// Let other devices on this network open the review, such as your phone.
	/// They need the link, which carries a token.
	#[arg(long)]
	expose: bool,
	/// The name or address other devices reach this computer by, such as its
	/// Tailscale name. Includes `--expose`.
	#[arg(long, value_name = "HOST", value_parser = host)]
	host: Option<String>,
	/// Also build the native app for the LeptosKit app on your phone. It shows
	/// the version the review is on, and switches with it. Includes `--expose`,
	/// unless the review is shared.
	#[arg(long)]
	phone: bool,
	/// Give the review a link that opens anywhere, through LeptosKit Cloud
	/// (`leptoskit cloud login`), or the relay `LEPTOSKIT_RELAY` names. Whoever
	/// has the link can use both versions and comment while this runs.
	#[arg(long)]
	share: bool,

	/// Put the review's address and a code to scan on the pull request, in one
	/// comment that is kept up to date. Includes `--share`.
	#[arg(long)]
	comment: bool,
	/// Open the review in the browser.
	#[arg(long)]
	open: bool,
	/// The port of the review's page; defaults to 7350, or a free one.
	#[arg(long, value_name = "PORT")]
	port: Option<u16>,
	/// Use the existing environment instead of resolving monosecret.toml.
	#[arg(long)]
	no_secrets: bool,
}

/// What an agent does in a review that is running.
#[derive(Debug, Subcommand)]
pub enum ReviewCommand {
	/// Shows where the review stands: the builds, where the reviewer is, what
	/// is different there, and what they asked for.
	Status,
	/// Waits until the reviewer does something, and says what.
	Wait {
		/// The last entry you know about.
		#[arg(long, default_value_t = 0, value_name = "ENTRY")]
		after: u64,
		/// How long to wait.
		#[arg(long, default_value_t = 300, value_name = "SECONDS")]
		seconds: u64,
		/// Also return when the reviewer goes to another stop or version.
		#[arg(long)]
		every_step: bool,
	},
	/// Says something to the reviewer.
	Say {
		/// The words.
		text: String,
	},
	/// Takes the reviewer to a stop.
	Go {
		/// The stop's id, as `status` lists it.
		stop: String,
	},
	/// Switches the reviewer to one version.
	Show {
		/// `before` or `after`.
		#[arg(value_parser = parse_side)]
		side: Side,
	},
	/// Answers something the reviewer asked for.
	Answer {
		/// The note's number, as `status` lists it.
		note: u64,
		/// The words.
		text: String,
		/// What they asked for is done.
		#[arg(long)]
		done: bool,
	},
	/// Replaces the tour with the one in a file.
	Plan {
		/// The tour, as TOML or JSON.
		file: PathBuf,
	},
	/// Runs a relay of your own, which gives reviews that are started with
	/// `--share` their public addresses.
	Relay {
		/// The address people use, such as `https://reviews.example.com`. Each
		/// review gets names right under it.
		base: url::Url,
		/// Where to listen, behind the server that ends TLS.
		#[arg(long, default_value = "127.0.0.1:7360", value_name = "ADDRESS")]
		listen: std::net::SocketAddr,
	},
}

fn parse_side(name: &str) -> Result<Side, String> {
	Side::ALL
		.into_iter()
		.find(|side| side.name() == name)
		.ok_or_else(|| "say `before` or `after`".to_owned())
}

/// Runs `leptoskit review`.
///
/// # Errors
///
/// When there is nothing to review, a port is taken, or no review is running
/// for a subcommand to talk to.
pub fn run(arguments: &ReviewArgs) -> Result<()> {
	let Some(command) = &arguments.command else {
		return start(&arguments.start);
	};

	if let ReviewCommand::Relay { base, listen } = command {
		return share::relay(base.clone(), *listen);
	}

	let answer = tell(command).map_err(anyhow::Error::msg)?;
	println!("{}", answer.trim_end());
	Ok(())
}

fn tell(command: &ReviewCommand) -> Result<String, String> {
	let directory = std::env::current_dir().map_err(|error| error.to_string())?;
	let review = Client::find(&directory)?;

	match command {
		ReviewCommand::Status => review.status(),
		ReviewCommand::Wait {
			after,
			seconds,
			every_step,
		} => review.wait(*after, *seconds, *every_step),
		ReviewCommand::Say { text } => review.act(&Action::Say { text: text.clone() }),
		ReviewCommand::Go { stop } => review.act(&Action::Go { stop: stop.clone() }),
		ReviewCommand::Show { side } => review.act(&Action::Show { side: *side }),
		ReviewCommand::Answer { note, text, done } => review.act(&Action::Answer {
			note: *note,
			text: text.clone(),
			done: *done,
		}),
		ReviewCommand::Plan { file } => {
			let text = std::fs::read_to_string(file)
				.map_err(|error| format!("couldn't read {}: {error}", file.display()))?;
			review.plan(&text, Some(&directory_of(file)))
		}
		ReviewCommand::Relay { .. } => Err("a relay isn't part of a review".to_owned()),
	}
}

/// The directory a file is in, as a full path.
fn directory_of(file: &Path) -> PathBuf {
	let parent = file
		.parent()
		.filter(|parent| !parent.as_os_str().is_empty())
		.unwrap_or(Path::new("."));
	parent
		.canonicalize()
		.unwrap_or_else(|_| parent.to_path_buf())
}

/// Starts a review and runs it until it is stopped.
fn start(arguments: &StartArgs) -> Result<()> {
	let share = arguments.share || arguments.comment;
	let (config, root) = LeptoskitConfig::load()?;
	config.ensure_application_root()?;
	config.ensure_platform_enabled(leptoskit_config::Platform::Web)?;
	anyhow::ensure!(
		!arguments.phone
			|| config
				.app
				.platforms
				.iter()
				.any(|platform| phone::runs(*platform)),
		"this app isn't built for phones; add \"ios\" or \"android\" to `app.platforms`"
	);
	// A phone reaches the review over the network, unless it has a public
	// address.
	let expose = arguments.expose || arguments.host.is_some() || (arguments.phone && !share);
	let mut versions = checkout::prepare(&root, arguments.base.as_deref(), arguments.pr)?;
	let thread = arguments
		.comment
		.then(|| comment::find(&versions.change))
		.transpose()?;
	let kept = root.join(".leptoskit/review");
	let written = match &arguments.tour {
		Some(file) => Some(tour::read(file)?),
		None if arguments.pr.is_some() => described(&mut versions),
		None => None,
	}
	.map(|review| tour::about(review, &versions.change));
	let log = log_file(&kept, &versions);
	let kept_room = resume(&log);

	let runtime = tokio::runtime::Runtime::new().context("couldn't start the async runtime")?;
	let doors = Doors::open(arguments.port, expose, arguments.host.clone())?;
	let mut addresses = doors.addresses()?;
	let (token, tunnel) = if share {
		let link = share::Link::kept(&link_file(&kept, &versions))?;
		let tunnel = runtime.block_on(share::open(&link, &mut addresses))?;

		if let (Some(thread), Some(public)) = (&thread, &addresses.public) {
			comment::check(thread, public)?;
		}

		(link.token, Some(tunnel))
	} else {
		let token =
			leptoskit_codepush::dev::fresh_token().context("couldn't make the link's token")?;
		(token, None)
	};
	let agent_key =
		leptoskit_codepush::dev::fresh_token().context("couldn't make the agent's key")?;
	let links = doors.links(&token, &addresses, arguments.phone);
	let interface = crate::devtools::ui::Sources::from_env();
	crate::devtools::fetch::on_first_use(&interface);
	// A tour from before a restart stays, unless there is a new one.
	let review = match (written, kept_room.review()) {
		(Some(written), had) => (had != Some(&written)).then_some(written),
		(None, Some(_)) => None,
		(None, None) => Some(tour::from_change(&config, &versions)),
	};
	let (shared, asks) = server::Shared::new(server::Start {
		token,
		agent_key: agent_key.clone(),
		addresses: addresses.clone(),
		links: links.clone(),
		room: kept_room,
		log,
		media: arguments
			.tour
			.as_deref()
			.map_or_else(|| root.clone(), directory_of),
		interface,
	});

	if let Some(review) = review {
		shared
			.act(
				By::System,
				Action::Plan {
					review: Box::new(review),
				},
			)
			.context("the tour can't be used")?;
	}

	app::forget(&shared);

	for side in Side::ALL {
		shared.served(side).sessions.spawn_expiry(&runtime);
	}

	let url = format!("http://127.0.0.1:{}", addresses.page.port());
	doors.serve(&runtime, &shared)?;

	if let Some(tunnel) = tunnel {
		runtime.spawn(share::serve(tunnel));
	}

	runtime.spawn(follow::follow(std::sync::Arc::clone(&shared), asks));
	let found = root.join(client::FILE);
	write_found(&found, url.clone(), &agent_key)?;
	let stop = runtime.spawn(leptoskit_axum::shutdown_signal());
	print_start(&versions, &links, &shared.addresses, expose);
	let posted = thread.and_then(|thread| post(&thread, &addresses, &links));

	if arguments.open
		&& let Err(error) = crate::dev::open_browser(&format!("{url}/r/{}", shared.token))
	{
		crate::ui::warning(format_args!("couldn't open the browser: {error:#}"));
	}

	let options = app::Options {
		phones: arguments.phone,
		no_secrets: arguments.no_secrets,
	};
	let result = run_versions(&shared, &versions, &kept, options, &runtime, stop);
	forget_found(&found);

	if let Some(Err(error)) = posted.map(|posted| posted.stop()) {
		crate::ui::warning(format_args!(
			"couldn't say on the pull request that the review stopped: {error:#}"
		));
	}

	result
}

/// Puts the review on its pull request. Without that, it still runs.
fn post(
	pull_request: &PullRequest,
	addresses: &Addresses,
	links: &Links,
) -> Option<comment::Posted> {
	let posted = comment::write(pull_request, addresses.public.as_ref()?, links)
		.inspect_err(|error| {
			crate::ui::warning(format_args!(
				"couldn't comment on the pull request: {error:#}"
			));
		})
		.ok()?;
	anstream::println!(
		"{DIM}It is on the pull request:{DIM:#} {}",
		posted.comment.url
	);
	Some(posted)
}

/// The tour in a pull request's description. Without one, the review is still
/// named after the pull request.
fn described(versions: &mut Versions) -> Option<Review> {
	let told = tour::PullRequest::read(&versions.change).and_then(|pull_request| {
		versions.subject.clone_from(&pull_request.title);
		pull_request.tour()
	});
	told.unwrap_or_else(|error| {
		crate::ui::warning(format_args!(
			"couldn't read a tour from the pull request, so one is made from the files that \
			 changed: {error:#}"
		));
		None
	})
}

/// Runs both versions until the review is stopped. The one with the change
/// goes first, since it is the one people come to see, and two first builds
/// at once would each take twice as long.
fn run_versions(
	shared: &std::sync::Arc<server::Shared>,
	versions: &Versions,
	kept: &Path,
	options: app::Options,
	runtime: &tokio::runtime::Runtime,
	stop: tokio::task::JoinHandle<()>,
) -> Result<()> {
	let (mut after, built) = app::start(
		shared,
		Side::After,
		&versions.after,
		&kept.join("after.log"),
		options,
	)?;

	while !stop.is_finished() {
		match built.recv_timeout(std::time::Duration::from_millis(200)) {
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
			Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
		}
	}

	if stop.is_finished() {
		return Ok(());
	}

	let (mut before, _built) = app::start(
		shared,
		Side::Before,
		&versions.before,
		&kept.join("before.log"),
		options,
	)?;
	let stopped = runtime
		.block_on(stop)
		.context("couldn't wait for the review to stop");
	before.ask_to_stop();
	after.ask_to_stop();
	stopped
}

/// Where a review's messages are kept: one file for each change, so that
/// coming back to it finds what was said.
fn log_file(kept: &Path, versions: &Versions) -> PathBuf {
	kept.join("rooms").join(format!(
		"{}-{}.jsonl",
		name(versions),
		checkout::short(&versions.change.base)
	))
}

/// Where the public link of a change is kept.
fn link_file(kept: &Path, versions: &Versions) -> PathBuf {
	kept.join("links").join(format!("{}.json", name(versions)))
}

/// A change's name in files.
fn name(versions: &Versions) -> String {
	let change = &versions.change;

	match (change.pull_request, &change.branch) {
		(Some(number), _) => format!("pull-request-{number}"),
		(None, Some(branch)) => branch
			.chars()
			.map(|character| {
				if character.is_ascii_alphanumeric() {
					character
				} else {
					'-'
				}
			})
			.take(80)
			.collect(),
		(None, None) => "detached".to_owned(),
	}
}

/// The room a file holds. Without one, or with one this version can't read,
/// the review starts over.
fn resume(log: &Path) -> Room {
	if let Some(parent) = log.parent() {
		let _ = std::fs::create_dir_all(parent);
	}

	let Ok(text) = std::fs::read_to_string(log) else {
		return Room::default();
	};
	let entries: Result<Vec<Entry>, _> = text.lines().map(serde_json::from_str).collect();
	let room = entries
		.ok()
		.and_then(|entries| Room::try_from(entries).ok());

	room.unwrap_or_else(|| {
		crate::ui::warning(format_args!(
			"couldn't read what was said before in {}, so this review starts over",
			log.display()
		));
		let _ = std::fs::rename(log, log.with_extension("jsonl.old"));
		Room::default()
	})
}

/// A host as it is in an address, without a scheme or a port.
fn host(text: &str) -> Result<String, String> {
	let is_host = url::Url::parse(&format!("http://{text}/"))
		.is_ok_and(|url| url.host_str() == Some(text) && url.port().is_none());
	is_host
		.then(|| text.to_owned())
		.ok_or_else(|| "give only a name or an address, such as mac.example.ts.net".to_owned())
}

/// The three listeners: the review's page, and each version.
struct Doors {
	host: String,
	guide: std::net::TcpListener,
	before: std::net::TcpListener,
	after: std::net::TcpListener,
}

impl Doors {
	fn open(port: Option<u16>, expose: bool, host: Option<String>) -> Result<Self> {
		let ip = if expose {
			Ipv4Addr::UNSPECIFIED
		} else {
			Ipv4Addr::LOCALHOST
		};
		let bind = |port: u16| std::net::TcpListener::bind((ip, port));
		let guide = match port {
			Some(port) => bind(port).with_context(|| format!("couldn't use port {port}"))?,
			None => bind(PORT)
				.or_else(|_| bind(0))
				.context("couldn't find a free port")?,
		};
		let port = guide.local_addr()?.port();
		// Next to the page's when they are free, so an address is easy to
		// recognize.
		let near = |offset: u16| {
			port.checked_add(offset)
				.and_then(|port| bind(port).ok())
				.map_or_else(|| bind(0), Ok)
				.context("couldn't find a free port")
		};
		let before = near(1)?;
		let after = near(2)?;
		let host = host.unwrap_or_else(|| {
			expose
				.then(crate::dev::lan_address)
				.flatten()
				.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
				.to_string()
		});
		Ok(Self {
			host,
			guide,
			before,
			after,
		})
	}

	fn addresses(&self) -> Result<Addresses> {
		Ok(Addresses {
			page: self.guide.local_addr()?,
			before: self.before.local_addr()?,
			after: self.after.local_addr()?,
			public: None,
		})
	}

	/// The links to hand out: the public ones when there are any.
	fn links(&self, token: &str, addresses: &Addresses, phone: bool) -> Links {
		let page = addresses.public.as_ref().map_or_else(
			|| format!("http://{}:{}", self.host, addresses.page.port()),
			|public| public.page.clone(),
		);
		let guide = format!("{page}/r/{token}");
		let phone = phone.then(|| format!("{page}{}", phone::address(token)));
		Links {
			before: format!("{guide}/before"),
			after: format!("{guide}/after"),
			guide,
			app: phone.as_deref().map(phone::link),
			phone,
			shared: addresses.public.is_some() || self.host != Ipv4Addr::LOCALHOST.to_string(),
			frames: Frames::default(),
		}
	}

	fn serve(
		self,
		runtime: &tokio::runtime::Runtime,
		shared: &std::sync::Arc<server::Shared>,
	) -> Result<()> {
		let routers = [
			(
				self.guide,
				server::router(std::sync::Arc::clone(shared))
					.merge(phone::router(std::sync::Arc::clone(shared), None)),
			),
			(
				self.before,
				phone::router(std::sync::Arc::clone(shared), Some(Side::Before))
					.merge(side::router(std::sync::Arc::clone(shared), Side::Before)),
			),
			(
				self.after,
				phone::router(std::sync::Arc::clone(shared), Some(Side::After))
					.merge(side::router(std::sync::Arc::clone(shared), Side::After)),
			),
		];

		for (listener, router) in routers {
			listener.set_nonblocking(true)?;
			let listener = {
				let _guard = runtime.enter();
				tokio::net::TcpListener::from_std(listener)?
			};
			runtime.spawn(async move {
				if let Err(error) = axum::serve(listener, router).await {
					crate::ui::warning(format_args!("the review's server stopped: {error}"));
				}
			});
		}

		Ok(())
	}
}

/// Writes how the agent's commands find this review. Only this user can read
/// it, since it has the agent's key.
fn write_found(file: &Path, url: String, key: &str) -> Result<()> {
	let found = client::Found {
		url,
		key: key.to_owned(),
		pid: std::process::id(),
	};
	write_private(file, &serde_json::to_vec_pretty(&found)?)
}

/// Writes a file that only this user can read.
fn write_private(file: &Path, text: &[u8]) -> Result<()> {
	let _ = std::fs::remove_file(file);
	let mut options = std::fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	options
		.open(file)
		.and_then(|mut file| std::io::Write::write_all(&mut file, text))
		.with_context(|| format!("couldn't write {}", file.display()))
}

/// Removes the file again, unless a review that started since wrote its own.
fn forget_found(file: &Path) {
	let is_ours = std::fs::read(file)
		.ok()
		.and_then(|text| serde_json::from_slice::<client::Found>(&text).ok())
		.is_some_and(|found| found.pid == std::process::id());

	if is_ours {
		let _ = std::fs::remove_file(file);
	}
}

fn print_start(versions: &Versions, links: &Links, addresses: &Addresses, expose: bool) {
	let change = &versions.change;
	crate::ui::heading(
		"review",
		format_args!(
			"{} → {}",
			checkout::short(&change.base),
			change
				.pull_request
				.map(|number| format!("pull request {number}"))
				.or_else(|| change.branch.clone())
				.unwrap_or_else(|| checkout::short(&change.head).to_owned())
		),
	);
	anstream::println!("{BOLD}{}{BOLD:#}", links.guide);

	if links.shared {
		print_code(links, addresses.public.as_ref());
	} else if expose {
		crate::ui::warning(
			"this machine has no address on a private network, so other devices can't reach it. If \
			 they can by another name, give it with --host",
		);
	} else {
		anstream::println!("{DIM}Add --expose to open it on your phone.{DIM:#}");
	}

	anstream::println!(
		"{DIM}The agent follows along with `lk review status` and `lk review wait`.{DIM:#}"
	);
}

/// Prints the code to scan, and who can.
fn print_code(links: &Links, public: Option<&address::Public>) {
	// One code for both: a camera opens the link in the phone's browser, and
	// the LeptosKit app runs the native app from it.
	if let Some(code) = crate::dev::qr_text(links.phone.as_ref().unwrap_or(&links.guide)) {
		anstream::println!("{code}");
	}

	let who = if public.is_some() {
		"This link opens anywhere. Whoever has it can use both versions and comment, until you \
		 stop this command."
	} else {
		"Scan the code with a phone that can reach this computer."
	};
	anstream::println!("{DIM}{who}{DIM:#}");

	if let Some((page, door)) =
		public.and_then(|public| Some((&public.page, public.door.as_ref()?)))
	{
		anstream::println!(
			"{DIM}For a pull request or a chat, use{DIM:#} {page}{DIM}. It has no key in it. It opens \
			 for you{}, after signing in.{DIM:#}",
			door.project()
				.map(|project| format!(" and everyone who may deploy {project}"))
				.unwrap_or_default()
		);
	}

	if links.phone.is_some() {
		anstream::println!(
			"{DIM}The phone's camera opens the review in the browser. The LeptosKit app runs the native \
			 app.{DIM:#}"
		);
	}
}

/// A platform as people write it.
fn platform(platform: Platform) -> &'static str {
	match platform {
		Platform::Web => "A browser",
		Platform::Macos => "A Mac",
		Platform::Ios => "An iPhone",
		Platform::Android => "An Android phone",
		Platform::Windows => "A Windows PC",
		Platform::Linux => "A Linux PC",
		Platform::Harmonyos => "A HarmonyOS phone",
		Platform::Tui => "A terminal",
		Platform::Extension => "A browser extension",
	}
}
