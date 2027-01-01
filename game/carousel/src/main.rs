//! The carousel in a desktop window.
//!
//! `--measure <frames>` times that many frames as fast as they can be drawn,
//! prints what they cost, and closes. `--sweep <frames>` does that while the 3D
//! picture changes size on every frame.

/// The browser runs the library instead, and a phone has no such window.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn main() {}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn main() -> std::process::ExitCode {
	match run() {
		Ok(()) => std::process::ExitCode::SUCCESS,
		Err(error) => {
			eprintln!("carousel: {error}");
			std::process::ExitCode::FAILURE
		}
	}
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
	use leptoskit::game::CloseWindow;
	use leptoskit::game::GameWindow;

	let mut app = carousel::app()?;
	let measured = to_measure()?;

	if let Some(run) = measured {
		if run.sweep {
			carousel::sweep_resolution(&mut app);
		}

		carousel::measure(&mut app, run.frames, |world, table| {
			println!("{table}");
			world.insert(CloseWindow);
		});
	}

	let game = app.sender();

	GameWindow::new(app)
		.title("Carousel")
		.vsync(measured.is_none())
		.hud(move |world| carousel::hud(world.get().copied().unwrap_or_default(), &game))
		.run()?;
	Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[derive(Clone, Copy)]
struct Measured {
	frames: usize,
	/// Whether the picture changes size on every frame.
	sweep: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn to_measure() -> Result<Option<Measured>, Box<dyn std::error::Error>> {
	let mut args = std::env::args().skip(1);

	match (args.next().as_deref(), args.next()) {
		(None, _) => Ok(None),
		(Some(option @ ("--measure" | "--sweep")), Some(frames)) => Ok(Some(Measured {
			frames: frames.parse()?,
			sweep: option == "--sweep",
		})),
		_ => Err("usage: carousel [--measure <frames> | --sweep <frames>]".into()),
	}
}
