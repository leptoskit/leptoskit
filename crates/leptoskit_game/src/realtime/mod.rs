//! Real-time hosts: a running [`GameApp`] presented straight to a surface.
//!
//! Everything a frame does is the same on every platform and lives here:
//! [`Running::frame`] steps the simulation, brings the retained scene up to
//! date, and asks the [`Presenter`] to draw it into the surface's next
//! picture. No pixel is read back. The platform modules own what differs:
//! where the surface comes from, when a frame is due, and when to pause.
//!
//! - `window` opens a desktop window (feature `window`).
//! - `web` draws into a `<canvas>` (feature `web`).

#[cfg(not(target_arch = "wasm32"))]
mod hud;
#[cfg(not(target_arch = "wasm32"))]
mod lettering;
mod presenter;
#[cfg(not(target_arch = "wasm32"))]
mod upscale;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod window;

use std::time::Duration;

use leptoskit_3d::GpuFrameTime;
pub(crate) use presenter::Outcome;
pub(crate) use presenter::Picture;
pub(crate) use presenter::Presenter;

use crate::Error;
use crate::character::pose_characters;
use crate::ecs::GameApp;
use crate::hierarchy::propagate_transforms;
use crate::inbox::GameSender;
use crate::interpolate::Interpolation;
use crate::picture_clock::PictureClock;
use crate::pointer::Pointer;
use crate::raster;
use crate::raster::DrawList;
use crate::render_stats::RenderStats;
use crate::render3d::Render3dSettings;
use crate::scene_sync::SceneSync;
use crate::sim::Input;
use crate::water;
use crate::world::World;

/// Reads a monotonic clock that only ever measures how long something took.
type Clock = fn() -> Duration;

/// A game between frames: the app, the scene it is synced to, and when it last
/// ran.
pub(crate) struct Running {
	app: GameApp,
	sync: SceneSync,
	pictures: PictureClock,
	clock: Clock,
	/// When the last frame was due. `None` before the first and after a pause,
	/// so the time away is not simulated.
	last: Option<Duration>,
}

impl Running {
	pub(crate) fn new(mut app: GameApp, clock: Clock) -> Self {
		let world = app.world_mut();
		GameSender::open(world);
		world.get_or_insert_default::<Input>();
		world.get_or_insert_default::<Interpolation>();
		world.get_or_insert_default::<Pointer>();
		world.insert(RenderStats::default());
		world.insert(crate::TextureStats::default());

		Self {
			app,
			sync: SceneSync::default(),
			pictures: PictureClock::default(),
			clock,
			last: None,
		}
	}

	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) fn world(&self) -> &World {
		self.app.world()
	}

	pub(crate) fn world_mut(&mut self) -> &mut World {
		self.app.world_mut()
	}

	/// Stops the clock. The next frame carries on from here however long the
	/// pause was.
	pub(crate) fn pause(&mut self) {
		self.last = None;
	}

	/// How long after the frame before this one is due. Nothing after a pause.
	pub(super) fn since_last(&mut self, now: Duration) -> Duration {
		self.last
			.replace(now)
			.map_or(Duration::ZERO, |last| now.saturating_sub(last))
	}

	/// Runs and presents the frame due at `now`, drawing `over` on top of the
	/// 3D picture.
	pub(crate) fn frame(
		&mut self,
		now: Duration,
		presenter: &mut Presenter,
		over: impl FnOnce(&World, &Picture<'_>) -> Result<(), Error>,
	) -> Result<Outcome, Error> {
		let started = (self.clock)();
		let interval = self.since_last(now);

		self.app.update(interval.as_secs_f32());

		let world = self.app.world_mut();
		propagate_transforms(world);
		let simulated = (self.clock)();

		self.sync
			.sync(world, presenter.scene_mut(), &mut paint_panel)?;
		pose_characters(world, &self.sync, presenter.scene_mut());
		let passed = self
			.pictures
			.go_on(world, &self.sync, presenter.scene_mut());
		presenter.catch_up(passed);
		water::advance(world);
		presenter.set_resolution(
			world
				.get::<Render3dSettings>()
				.map_or(1.0, |settings| settings.resolution),
		);
		presenter.check_tier(world);

		let (outcome, waited) = presenter.present(self.clock, world, over)?;

		if let Outcome::Presented(drawn) = outcome {
			let finished = (self.clock)();
			let stats = world.get_or_insert_default::<RenderStats>();
			let frames = stats.frames + 1;
			*stats = RenderStats {
				frames,
				interval,
				simulation: simulated.saturating_sub(started),
				cpu: finished.saturating_sub(started).saturating_sub(waited),
				// Every presenter counts its own frames, from its first.
				gpu: presenter.gpu_time().map(|(age, duration)| GpuFrameTime {
					frame: frames - age,
					duration,
				}),
				draws: drawn.draws,
				instances: drawn.instances,
				triangles: drawn.triangles,
				culled: drawn.culled,
				waiting: drawn.waiting,
				surface: presenter.surface_size(),
				picture: presenter.picture_size(),
			};
		}

		Ok(outcome)
	}
}

/// Paints a world-space panel on the CPU. The canvas renderer draws nicer
/// text, but its pixels would have to be read back from the GPU, and a panel
/// can change on any frame.
fn paint_panel(list: &DrawList, width: u32, height: u32) -> Vec<u8> {
	let mut pixels = Vec::new();
	raster::paint_into(&mut pixels, list, width, height);
	pixels
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_time_a_game_is_paused_for_is_not_simulated() {
		let mut game = Running::new(GameApp::new(), || Duration::ZERO);
		let mut frame = |milliseconds| game.since_last(Duration::from_millis(milliseconds));
		assert_eq!(frame(5_000), Duration::ZERO);
		assert_eq!(frame(5_016), Duration::from_millis(16));

		game.pause();
		let mut frame = |milliseconds| game.since_last(Duration::from_millis(milliseconds));
		assert_eq!(frame(65_000), Duration::ZERO);
		assert_eq!(frame(65_016), Duration::from_millis(16));
	}

	#[test]
	fn a_clock_that_steps_back_simulates_nothing() {
		let mut game = Running::new(GameApp::new(), || Duration::ZERO);
		let _ = game.since_last(Duration::from_millis(20));
		assert_eq!(game.since_last(Duration::from_millis(10)), Duration::ZERO);
	}
}
