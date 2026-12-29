//! What frames cost, read from [`RenderStats`].

use std::time::Duration;

use leptoskit::game::GameApp;
use leptoskit::game::RenderStats;
use leptoskit::game::Stage;
use leptoskit::game::World;
use leptoskit::game::leptoskit_3d::GpuFrameTime;

/// How often the interface's numbers change. Every frame would be unreadable,
/// and the interface is only laid out again when they do.
const PERIOD: Duration = Duration::from_millis(500);

/// The middle frame of the last half second.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Meter {
	/// Milliseconds of work on the CPU.
	pub cpu: f64,
	/// Milliseconds on the GPU, where it says.
	pub gpu: Option<f64>,
	/// Frames shown each second. The display caps it.
	pub rate: f64,
	/// Triangles in the picture.
	pub triangles: u64,
	/// Draw calls for them.
	pub draws: u32,
}

/// What the GPU spent on frames, each counted once. It answers some frames
/// late and not for all of them, and [`RenderStats`] repeats its last answer
/// until the next.
#[derive(Default)]
struct GpuTimes {
	/// The frame it last answered for.
	last: u64,
	spent: Vec<Duration>,
}

impl GpuTimes {
	fn note(&mut self, time: Option<GpuFrameTime>) {
		if let Some(time) = time
			&& time.frame > self.last
		{
			self.last = time.frame;
			self.spent.push(time.duration);
		}
	}
}

/// The frames since the meter last changed.
#[derive(Default)]
struct Recent {
	frames: u64,
	spent: Duration,
	cpu: Vec<Duration>,
	gpu: GpuTimes,
}

pub(crate) fn install(app: &mut GameApp) {
	app.insert_resource(Meter::default());
	app.insert_resource(Recent::default());
	app.add_fn(Stage::Update, "meter", update);
}

fn update(world: &mut World) {
	let Some(stats) = world.get::<RenderStats>().copied() else {
		return;
	};
	let Some(recent) = world.get_mut::<Recent>() else {
		return;
	};

	if stats.frames == recent.frames {
		return;
	}

	recent.frames = stats.frames;
	recent.spent += stats.interval;
	recent.cpu.push(stats.cpu);
	recent.gpu.note(stats.gpu);

	if recent.spent < PERIOD {
		return;
	}

	let meter = Meter {
		cpu: percentile(&mut recent.cpu, 50).unwrap_or_default(),
		gpu: percentile(&mut recent.gpu.spent, 50),
		rate: recent.cpu.len() as f64 / recent.spent.as_secs_f64(),
		triangles: stats.triangles,
		draws: stats.draws,
	};
	recent.spent = Duration::ZERO;
	recent.cpu.clear();
	recent.gpu.spent.clear();
	world.insert(meter);
}

/// Every frame of a measured run.
struct Run {
	skip: usize,
	frames: usize,
	seen: u64,
	interval: Vec<Duration>,
	simulation: Vec<Duration>,
	cpu: Vec<Duration>,
	gpu: GpuTimes,
}

/// Times `frames` frames, after as many again up to 120 to let the first ones'
/// uploads and shader compiles pass, and gives `done` a table of them. The GPU
/// may not say for every frame, so its row counts the frames it did.
pub fn measure(app: &mut GameApp, frames: usize, mut done: impl FnMut(&mut World, &str) + 'static) {
	app.insert_resource(Run {
		skip: frames.min(120),
		frames,
		seen: 0,
		interval: Vec::with_capacity(frames),
		simulation: Vec::with_capacity(frames),
		cpu: Vec::with_capacity(frames),
		gpu: GpuTimes::default(),
	});
	app.add_fn(Stage::Update, "measure", move |world| {
		let Some(stats) = world.get::<RenderStats>().copied() else {
			return;
		};
		let Some(run) = world.get_mut::<Run>() else {
			return;
		};

		if stats.frames == run.seen || run.cpu.len() == run.frames {
			return;
		}

		run.seen = stats.frames;

		if run.skip > 0 {
			run.skip -= 1;
			// What the GPU says later about a frame up to here is not counted.
			run.gpu.last = stats.frames;
			return;
		}

		run.interval.push(stats.interval);
		run.simulation.push(stats.simulation);
		run.cpu.push(stats.cpu);
		run.gpu.note(stats.gpu);

		if run.cpu.len() == run.frames {
			let table = [
				row("cpu", &mut run.cpu),
				row("  simulation", &mut run.simulation),
				row("gpu", &mut run.gpu.spent),
				row("interval", &mut run.interval),
				format!(
					"{} draws, {} triangles, {} x {} pixels",
					stats.draws, stats.triangles, stats.picture.0, stats.picture.1
				),
			]
			.join("\n");
			done(world, &table);
		}
	});
}

fn row(name: &str, samples: &mut [Duration]) -> String {
	let count = samples.len();
	match (percentile(samples, 50), percentile(samples, 95)) {
		(Some(median), Some(late)) => {
			format!("{name:<13} median {median:.2} ms, p95 {late:.2} ms, {count} frames")
		}
		_ => format!("{name:<13} not reported"),
	}
}

/// The sample `percent` of the way up, in milliseconds.
fn percentile(samples: &mut [Duration], percent: usize) -> Option<f64> {
	samples.sort_unstable();
	let last = samples.len().checked_sub(1)?;
	Some(samples[last * percent / 100].as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
	use std::cell::RefCell;
	use std::rc::Rc;

	use super::*;

	#[test]
	fn a_percentile_is_one_of_the_samples() {
		let mut samples: Vec<_> = (1..=100).rev().map(Duration::from_millis).collect();
		assert_eq!(percentile(&mut samples, 50), Some(50.0));
		assert_eq!(percentile(&mut samples, 95), Some(95.0));
		assert_eq!(percentile(&mut [], 50), None);
	}

	/// Runs a measured app for `frames` frames, whose GPU says what `gpu` gives
	/// for each, and returns its table and meter.
	fn measured(frames: u64, gpu: impl Fn(u64) -> GpuFrameTime) -> (String, Meter) {
		let mut app = GameApp::new();
		install(&mut app);
		let table = Rc::new(RefCell::new(String::new()));
		let written = Rc::clone(&table);
		// As many again go by first, to warm up.
		measure(&mut app, frames as usize, move |_, table| {
			*written.borrow_mut() = table.to_owned();
		});

		for frame in 1..=frames * 2 {
			app.insert_resource(RenderStats {
				frames: frame,
				interval: Duration::from_millis(16),
				gpu: Some(gpu(frame)),
				..RenderStats::default()
			});
			app.update(0.016);
		}

		let table = table.borrow().clone();
		(table, app.world().get::<Meter>().copied().unwrap())
	}

	#[test]
	fn a_gpu_measurement_is_counted_once_however_long_it_stands() {
		// The GPU answers for every fourth frame, two frames later.
		let (table, meter) = measured(60, |frame| {
			let answered = frame.saturating_sub(2) / 4 * 4;
			GpuFrameTime {
				frame: answered,
				duration: Duration::from_millis(answered),
			}
		});
		assert!(
			table.contains("gpu           median 88.00 ms, p95 112.00 ms, 14 "),
			"{table}"
		);
		// The last half second that filled up: frames 65 to 96.
		assert_eq!(meter.gpu, Some(76.0));
	}

	#[test]
	fn a_gpu_that_stops_answering_is_not_reported() {
		let (table, meter) = measured(60, |_| GpuFrameTime {
			frame: 3,
			duration: Duration::from_millis(5),
		});
		assert!(table.contains("gpu           not reported"), "{table}");
		assert_eq!(meter.gpu, None);
	}
}
