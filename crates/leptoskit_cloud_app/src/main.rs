//! `leptoskit-cloud-control`: see the crate's readme.

use std::process::ExitCode;

use clap::Parser as _;
use leptoskit_cloud_app::server::Command;

#[tokio::main]
async fn main() -> ExitCode {
	let command = Command::parse();
	let extra_env: Vec<(String, String)> = std::env::vars()
		.filter(|(name, _)| name.starts_with("LEPTOSKIT_CLOUD_"))
		.collect();

	match leptoskit_cloud_app::server::run_with_extra_env(
		command,
		&|name| std::env::var(name).ok(),
		&extra_env,
	)
	.await
	{
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("leptoskit-cloud-control: {error}");
			ExitCode::FAILURE
		}
	}
}
