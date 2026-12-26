//! `leptoskit-cloud-worker`.

#[cfg(unix)]
use std::path::Path;
use std::process::ExitCode;

#[cfg(unix)]
use clap::Parser as _;
#[cfg(unix)]
use leptoskit_cloud_worker::cli::Command;
#[cfg(unix)]
use leptoskit_cloud_worker::cli::TERMINATION_LOG;
#[cfg(unix)]
use leptoskit_cloud_worker::cli::leave_last_words;

/// Turns the first interrupt or termination signal into a request to stop
/// after the job in hand, and ends the process at the second.
#[cfg(unix)]
async fn signals(shutdown: tokio::sync::watch::Sender<bool>) {
	let mut asked = false;

	loop {
		let Ok(mut terminate) =
			tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
		else {
			return;
		};
		tokio::select! {
			_ = tokio::signal::ctrl_c() => {}
			_ = terminate.recv() => {}
		}

		if asked {
			eprintln!("leptoskit-cloud-worker: stopping now");
			leptoskit_cloud_worker::kill_running_build();
			std::process::exit(130);
		}

		asked = true;
		eprintln!(
			"leptoskit-cloud-worker: stopping after the job in hand; signal again to stop now"
		);
		let _ = shutdown.send(true);
	}
}

#[cfg(unix)]
#[tokio::main]
async fn main() -> ExitCode {
	let command = Command::parse();
	let (sender, shutdown) = tokio::sync::watch::channel(false);
	tokio::spawn(signals(sender));

	match leptoskit_cloud_worker::cli::execute(command, shutdown).await {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("leptoskit-cloud-worker: {error}");
			leave_last_words(Path::new(TERMINATION_LOG), &error);
			ExitCode::FAILURE
		}
	}
}

/// The worker locks its state directory and ends a build by its process
/// group, which it does on Linux and macOS only.
#[cfg(not(unix))]
fn main() -> ExitCode {
	eprintln!("leptoskit-cloud-worker: the worker runs on Linux and macOS");
	ExitCode::FAILURE
}
