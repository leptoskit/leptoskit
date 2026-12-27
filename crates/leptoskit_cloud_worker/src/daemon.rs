//! Building apart from the worker (`leptoskit-cloud-worker serve-builds`).
//!
//! A build runs an organisation's own code, so where it runs should hold
//! nothing worth taking. This process runs in a container of its own beside
//! the build worker: the worker keeps its key and the registry's and the
//! storage's credentials, and this one has `BuildKit` and the projects'
//! caches. They share one directory, for sockets.
//!
//! `build-app --daemon <socket>` connects, and names the project whose
//! cache it builds on. It is told where that project's `BuildKit` listens,
//! and holds the connection open for as long as it needs it. However the
//! build ends, the connection closes with it: the daemon and every process
//! under it are then ended, before the next build gets one of its own.

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use serde::Deserialize;
use serde::Serialize;
use tokio::io::AsyncBufReadExt as _;
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::sync::watch;

use crate::run::note;

/// The most either side reads of the other's one line.
const MAX_LINE: u64 = 4 * 1024;

/// How long a connection has to say what it wants.
const ASK_WITHIN: Duration = Duration::from_secs(10);

/// How long a build waits for this process to listen, when both containers
/// have only just started.
const LISTENS_WITHIN: Duration = Duration::from_secs(60);

/// How long a build waits for its daemon: old caches may be deleted first.
const ANSWERED_WITHIN: Duration = Duration::from_mins(10);

/// How long `BuildKit` has to answer once started.
const STARTS_WITHIN: Duration = Duration::from_secs(30);

/// How long `BuildKit` has to write its state down once told to stop.
const STOPS_WITHIN: Duration = Duration::from_secs(20);

/// How often a wait looks again.
const PAUSE: Duration = Duration::from_millis(100);

/// The file name of a daemon's own socket.
const SOCKET: &str = "buildkitd.sock";

/// Arguments for `leptoskit-cloud-worker serve-builds`.
#[derive(Clone, Debug, clap::Args)]
pub struct ServeBuilds {
	/// Where to listen for builds. Its directory is shared with the build
	/// worker, and holds each build's own socket too.
	#[arg(long)]
	pub socket: PathBuf,
	/// Where each project's `BuildKit` state is kept between its builds.
	#[arg(long, env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_DIR")]
	pub cache_dir: PathBuf,
	/// How long another project's cache may go unused before a build removes
	/// it, in days.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_IDLE_DAYS",
		default_value_t = crate::command::DEFAULT_CACHE_IDLE_DAYS
	)]
	pub cache_idle_days: u64,
	/// The most of the cache directory's volume that may be taken when a
	/// build starts, in percent.
	#[arg(
		long,
		env = "LEPTOSKIT_CLOUD_WORKER_BUILD_CACHE_MAX_USED_PERCENT",
		default_value_t = crate::command::DEFAULT_CACHE_MAX_USED_PERCENT
	)]
	pub cache_max_used_percent: u64,
}

/// What a build asks for.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
	/// The organisation's and the project's directories in the cache.
	cache: [String; 2],
	/// The most of the project's cache that is kept, in MiB.
	max_mib: u64,
}

/// What a build is told.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
	/// Its daemon listens in this directory, beside the socket it asked at.
	Ready(String),
	/// It gets none, for this reason.
	Refused(String),
}

/// A daemon a build may use until this is dropped.
#[derive(Debug)]
pub(crate) struct Lease {
	/// `BUILDKIT_HOST` for `buildctl`.
	pub(crate) host: String,
	_connection: UnixStream,
}

impl Lease {
	/// Asks at `socket` for a daemon on the cache `cache` names.
	pub(crate) async fn take(
		socket: &Path,
		cache: [String; 2],
		max_mib: u64,
	) -> Result<Self, String> {
		let mut connection = connect(socket).await?;
		write_line(&mut connection, &Ask { cache, max_mib })
			.await
			.map_err(|error| format!("couldn't ask for a build daemon: {error}"))?;
		let answer = tokio::time::timeout(ANSWERED_WITHIN, read_line(&mut connection))
			.await
			.map_err(|_| "the build daemon didn't start in time".to_owned())?
			.map_err(|error| format!("the build daemon didn't answer: {error}"))?;

		match answer {
			// It runs beside builds, so it isn't believed about where to
			// send a project's source.
			Answer::Ready(name) if is_name(&name) => {
				let listens = socket
					.parent()
					.unwrap_or(Path::new("/"))
					.join(name)
					.join(SOCKET);

				Ok(Self {
					host: format!("unix://{}", listens.display()),
					_connection: connection,
				})
			}

			Answer::Ready(_) => Err("the build daemon's answer makes no sense".to_owned()),
			Answer::Refused(reason) => Err(reason),
		}
	}
}

/// Whether `name` is one plain directory name.
fn is_name(name: &str) -> bool {
	(1..=80).contains(&name.len())
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

async fn connect(socket: &Path) -> Result<UnixStream, String> {
	let started = Instant::now();

	loop {
		match UnixStream::connect(socket).await {
			Ok(connection) => return Ok(connection),

			Err(error) if started.elapsed() >= LISTENS_WITHIN => {
				return Err(format!(
					"no build daemon listens at {}: {error}",
					socket.display()
				));
			}

			Err(_) => tokio::time::sleep(PAUSE).await,
		}
	}
}

async fn write_line(connection: &mut UnixStream, line: &impl Serialize) -> std::io::Result<()> {
	let mut line = serde_json::to_vec(line)?;
	line.push(b'\n');
	connection.write_all(&line).await
}

async fn read_line<T: serde::de::DeserializeOwned>(
	connection: &mut UnixStream,
) -> std::io::Result<T> {
	let mut line = Vec::new();
	tokio::io::BufReader::new(connection.take(MAX_LINE))
		.read_until(b'\n', &mut line)
		.await?;

	Ok(serde_json::from_slice(&line)?)
}

/// Gives each build that connects a `BuildKit` daemon of its own, one build
/// at a time, until `shutdown`: a build that has one keeps it to its end.
///
/// # Errors
///
/// When it can't listen, or can't end what a build left running. It is then
/// to be started again, in a new container, with none of it.
pub(crate) async fn serve(
	arguments: ServeBuilds,
	mut shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
	crate::leftovers::adopt()
		.map_err(|error| format!("couldn't adopt what builds leave running: {error}"))?;
	crate::state::private_directory(&arguments.cache_dir.join("tenants"))
		.map_err(|error| format!("couldn't prepare the build cache: {error}"))?;

	let directory = arguments
		.socket
		.parent()
		.ok_or("--socket needs a directory")?;
	let _ = std::fs::remove_file(&arguments.socket);
	let listener = UnixListener::bind(&arguments.socket)
		.map_err(|error| format!("couldn't listen at {}: {error}", arguments.socket.display()))?;
	std::fs::set_permissions(
		&arguments.socket,
		std::os::unix::fs::PermissionsExt::from_mode(0o600),
	)
	.map_err(|error| format!("couldn't close the socket to other users: {error}"))?;
	note(&format!("serving builds at {}", arguments.socket.display()));

	loop {
		let connection = tokio::select! {
			accepted = listener.accept() => match accepted {
				Ok((connection, _)) => connection,
				Err(error) => {
					note(&format!("a build couldn't connect: {error}"));
					tokio::time::sleep(PAUSE).await;
					continue;
				}
			},

			_ = shutdown.wait_for(|asked| *asked) => return Ok(()),
		};

		lend(&arguments, directory, connection).await;

		match crate::leftovers::end().await {
			(0, _) => {}
			(ended, false) => note(&format!("ended {ended} processes a build left")),
			(_, true) => return Err("a build's processes couldn't be ended".to_owned()),
		}
	}
}

/// One build's daemon, from its connection to the end of it.
async fn lend(arguments: &ServeBuilds, directory: &Path, mut connection: UnixStream) {
	let ask = match tokio::time::timeout(ASK_WITHIN, read_line::<Ask>(&mut connection)).await {
		Ok(Ok(ask)) if ask.cache.iter().all(|name| is_name(name)) => ask,
		_ => {
			let refusal = Answer::Refused("the build daemon wasn't asked for a cache".to_owned());
			let _ = write_line(&mut connection, &refusal).await;
			return;
		}
	};

	let kept = arguments
		.cache_dir
		.join("tenants")
		.join(&ask.cache[0])
		.join(&ask.cache[1]);
	crate::command::sweep_caches(
		&arguments.cache_dir,
		&kept,
		crate::command::days(arguments.cache_idle_days),
		arguments.cache_max_used_percent,
	)
	.await;

	let mut running = match Running::start_on(directory, &kept, ask.max_mib).await {
		Ok(running) => running,
		Err(reason) => {
			note(&reason);
			let refusal = Answer::Refused("the build daemon didn't start".to_owned());
			let _ = write_line(&mut connection, &refusal).await;
			return;
		}
	};

	if write_line(&mut connection, &Answer::Ready(running.name.clone()))
		.await
		.is_ok()
	{
		// Nothing more is said: a build that ends, or is killed, hangs up.
		let mut more = [0; 1];
		tokio::select! {
			_ = connection.read(&mut more) => {}
			ended = running.child.wait() => {
				note(&format!("BuildKit ended during a build: {ended:?}"));
			}
		}
	}

	running.stop().await;
}

/// A `BuildKit` daemon that runs.
struct Running {
	child: tokio::process::Child,
	/// Its directory, beside the socket builds connect to.
	name: String,
	_directory: tempfile::TempDir,
}

impl Running {
	/// Starts one on the state under `kept`, or on none when that doesn't
	/// open any more, as when a build was killed while it was written: it
	/// would otherwise fail every later build of its project.
	async fn start_on(directory: &Path, kept: &Path, max_mib: u64) -> Result<Self, String> {
		let state = crate::builder::prepare_daemon_state(kept)?;
		crate::command::mark_used(kept);

		match Self::start(directory, &state, max_mib).await {
			Ok(running) => Ok(running),
			Err(reason) => {
				note(&format!(
					"a project's build cache doesn't open, so it is deleted: {reason}"
				));
				let unread = state.clone();
				tokio::task::spawn_blocking(move || crate::run::remove_all(&unread))
					.await
					.map_err(|error| error.to_string())?
					.map_err(|error| format!("couldn't delete a stale build cache: {error}"))?;
				crate::builder::prepare_daemon_state(kept)?;
				Self::start(directory, &state, max_mib).await
			}
		}
	}

	async fn start(directory: &Path, state: &Path, max_mib: u64) -> Result<Self, String> {
		let own = tempfile::Builder::new()
			.prefix("build-")
			.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
			.tempdir_in(directory)
			.map_err(|error| format!("couldn't make BuildKit's directory: {error}"))?;
		let name = own
			.path()
			.file_name()
			.and_then(|name| name.to_str())
			.ok_or("BuildKit's directory has no name")?
			.to_owned();
		let config = crate::builder::write_daemon_config(own.path(), Some(state), max_mib)?;
		let host = format!("unix://{}", own.path().join(SOCKET).display());
		let child = tokio::process::Command::new("rootlesskit")
			.arg("buildkitd")
			.arg("--config")
			.arg(&config)
			.arg("--addr")
			.arg(&host)
			.env("XDG_RUNTIME_DIR", own.path())
			.env("USER", "buildkit")
			.stdin(std::process::Stdio::null())
			.kill_on_drop(true)
			.spawn()
			.map_err(|error| format!("couldn't start rootlesskit: {error}"))?;
		let mut running = Self {
			child,
			name,
			_directory: own,
		};
		let started = Instant::now();

		while !answers(&host).await {
			if let Ok(Some(status)) = running.child.try_wait() {
				return Err(format!("BuildKit ended as it started: {status}"));
			}

			if started.elapsed() >= STARTS_WITHIN {
				running.stop().await;

				return Err("BuildKit didn't answer in time".to_owned());
			}

			tokio::time::sleep(PAUSE).await;
		}

		Ok(running)
	}

	/// Lets the daemon write its state down, and ends it.
	async fn stop(mut self) {
		if let Some(id) = self
			.child
			.id()
			.and_then(|id| i32::try_from(id).ok())
			.and_then(rustix::process::Pid::from_raw)
		{
			let _ = rustix::process::kill_process(id, rustix::process::Signal::TERM);
		}

		if tokio::time::timeout(STOPS_WITHIN, self.child.wait())
			.await
			.is_err()
		{
			let _ = self.child.kill().await;
		}
	}
}

async fn answers(host: &str) -> bool {
	tokio::process::Command::new("buildctl")
		.args(["--addr", host, "debug", "workers"])
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.kill_on_drop(true)
		.status()
		.await
		.is_ok_and(|status| status.success())
}
