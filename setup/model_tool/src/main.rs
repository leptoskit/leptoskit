use anyhow::Result;
use std::process::ExitCode;

fn main() -> Result<ExitCode> {
	leptoskit_model_tool::run_cli()
}
