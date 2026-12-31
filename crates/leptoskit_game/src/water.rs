//! The water a game keeps in its world: `leptoskit_3d`'s own [`Water`], as a
//! resource. A world without one pays for looking it up, once in a frame.

use std::sync::Once;

use leptoskit_3d::Renderer;
use leptoskit_3d::water::Water;

use crate::ecs::Time;
use crate::picture_clock::Follower;
use crate::world::World;

/// How much of the game's clock the world's water has gone by. A resource beside
/// it.
#[derive(Clone, Copy, Debug, Default)]
struct WaterClock(Follower);

/// Moves the world's water on to where the game's clock has it. The clock began
/// before the water was there, and the waves are where they would be had they
/// come and gone ever since.
pub(crate) fn advance(world: &mut World) {
	if world.get::<Water>().is_none() {
		// The next one starts over.
		world.remove_resource::<WaterClock>();

		return;
	}

	let time = world.get::<Time>().copied().unwrap_or_default();
	let WaterClock(follower) = world.get_or_insert_default();
	let passed = follower.look(&time);

	if let Some(water) = world.get_mut::<Water>() {
		// It takes a second at a time at most.
		(0..passed as u64).for_each(|_| water.advance(1.0));
		water.advance(passed.fract() as f32);
	}
}

/// The world's water, if it can be drawn from where the camera is now. A game
/// whose camera dips under the surface goes on, and says so once.
pub(crate) fn in_view<'a>(world: &'a mut World, renderer: &Renderer) -> Option<&'a mut Water> {
	static WARNED: Once = Once::new();

	let water = world.get_mut::<Water>()?;

	if renderer.can_draw_water(water) {
		return Some(water);
	}

	WARNED.call_once(|| {
		log::warn!(
			target: leptoskit_log::target::GPU,
			"water is only drawn by a perspective camera above it; the scene is drawn without it"
		);
	});
	None
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use std::sync::Arc;

	use glam::Vec2;
	use glam::Vec3;
	use leptoskit_3d::Asset;
	use leptoskit_3d::ProceduralMaterial;
	use leptoskit_3d::Sky;
	use leptoskit_3d::Surroundings;
	use leptoskit_3d::water::Disturbance;
	use leptoskit_canvas::leptoskit_gpu::GpuHub;

	use super::*;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
	use crate::hierarchy::Transform3d;
	use crate::hierarchy::propagate_transforms;
	use crate::render3d::Camera3d;
	use crate::render3d::GameRenderer3d;
	use crate::render3d::Mesh3d;
	use crate::render3d::Render3dSettings;

	/// Someone who wades along the creek.
	struct Wader;

	/// A camera that goes with them.
	struct Follows;

	fn wade(world: &mut World) {
		let step = world.get::<Time>().unwrap().fixed_dt;
		let mut at = Vec3::ZERO;
		world.for_each::<(&mut Transform3d, &Wader)>(|(place, _)| {
			place.translation.x += step * 0.8;
			at = place.translation;
		});
		world.for_each::<(&mut Transform3d, &Follows)>(|(place, _)| {
			place.translation.x = at.x - 1.5;
		});
		world.get_mut::<Water>().unwrap().disturb(&[Disturbance {
			position: Vec2::new(at.x, at.z),
			radius: 0.15,
			speed: -0.6,
			velocity: Vec2::X * 0.8,
		}]);
	}

	/// A game of wading along a creek with stones on its banks, in the sun.
	fn game() -> GameApp {
		let mut app = GameApp::new();
		let world = app.world_mut();
		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.sky = Some(Sky::default());
		settings.shadows.enabled = true;
		settings.post_process.hdr = true;
		world.insert(Water::default().interactions(Vec2::X * 2.0, 8.0, |_| -1.0));

		let solid = |size| Arc::new(Asset::box_mesh(size, ProceduralMaterial::new()));
		let (bed, stone) = (solid([40.0, 0.2, 40.0]), solid([0.4, 0.8, 0.5]));
		world.spawn((Transform3d::from_xyz(0.0, -1.1, 0.0), Mesh3d::new(bed)));

		for index in 0..120_u8 {
			let along = f32::from(index / 2) * 0.5 - 12.0;
			let side = if index % 2 == 0 { -2.0 } else { 1.6 };
			let place = Transform3d::from_xyz(along, 0.1, side);
			world.spawn((place, Mesh3d::new(Arc::clone(&stone))));
		}

		world.spawn((
			Transform3d::default(),
			Mesh3d::new(solid([0.3, 1.8, 0.3])),
			Wader,
		));
		world.spawn((
			Transform3d::from_xyz(-1.5, 1.6, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
			Camera3d::default(),
			Follows,
		));
		app.add_fn(Stage::FixedUpdate, "wade", wade);
		app
	}

	#[test]
	fn a_creek_looks_the_same_to_a_renderer_that_keeps_nothing() {
		if GpuHub::global().device(None).is_err() {
			eprintln!("skipping: no GPU");

			return;
		}

		let [mut keeps, mut forgets] = [(); 2].map(|()| (game(), GameRenderer3d::new().unwrap()));
		let around = Surroundings::new(Vec3::ZERO, 5.0);
		let mut pictures = std::collections::HashSet::new();

		for frame in 0..300 {
			// Whatever was drawn for something else is no use to the next frame.
			let renderer = forgets.1.renderer_mut();
			renderer
				.capture_surroundings(&around, |_, _| false)
				.unwrap();
			// Steps fall between frames, and the window changes size twice.
			let seconds = [1.0 / 60.0, 1.0 / 90.0, 1.0 / 45.0][frame % 3];
			let (width, height) = [(96, 64), (128, 72), (96, 64)][frame / 100];
			let [ours, theirs] = [&mut keeps, &mut forgets].map(|(app, renderer)| {
				app.update(seconds);
				let world = app.world_mut();
				propagate_transforms(world);
				renderer.render_frame(world, None, width, height).unwrap()
			});
			assert!(ours == theirs, "frame {frame}: the pictures differ");
			pictures.insert(ours);
		}

		assert_eq!(pictures.len(), 300, "something moves in every frame");
	}
}
