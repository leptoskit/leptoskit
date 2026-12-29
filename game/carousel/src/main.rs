//! The carousel in a desktop window.
//!
//! `--measure <frames>` times that many frames as fast as they can be drawn,
//! prints what they cost, and closes.

/// The browser runs the library instead.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
	match run() {
		Ok(()) => std::process::ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("carousel: {error}");
			std::process::ExitCode::FAILURE
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
	use leptoskit::game::CloseWindow;
	use leptoskit::game::GameWindow;

	let mut app = carousel::app()?;
	let frames = frames_to_measure()?;

	if let Some(frames) = frames {
		carousel::measure(&mut app, frames, |world, table| {
			println!("{table}");
			world.insert(CloseWindow);
		});
	}

	GameWindow::new(app)
		.title("Carousel")
		.vsync(frames.is_none())
		.hud(|world| carousel::hud(world.get().copied().unwrap_or_default()))
		.run()?;
	Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn frames_to_measure() -> Result<Option<usize>, Box<dyn std::error::Error>> {
	let mut args = std::env::args().skip(1);

	match (args.next().as_deref(), args.next()) {
		(None, _) => Ok(None),
		(Some("--measure"), Some(frames)) => Ok(Some(frames.parse()?)),
		_ => Err("usage: carousel [--measure <frames>]".into()),
	}
}
