//! How a game says that the picture cuts to another place.

/// Says that the next picture has nothing to do with the last one: the game cut
/// to another place, or to another time of day.
///
/// A resource. Insert it in the frame that moves the camera. The next picture
/// takes it out again, and is right by itself:
/// [`AntiAliasing::OverTime`](leptoskit_3d::AntiAliasing::OverTime) mixes no
/// earlier one into it, and [`Adaptation`](leptoskit_3d::Adaptation) sees how dark
/// the place is before it shows it.
///
/// A camera that jumps 2 metres or turns by 20° within a 60th of a second needs
/// none. Insert it for a shorter jump, or where the place changes and the camera
/// stays.
///
/// ```
/// use leptoskit_game::CameraCut;
/// use leptoskit_game::World;
///
/// let mut world = World::new();
/// world.insert(CameraCut);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraCut;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use std::sync::Arc;

	use glam::Vec3;
	use leptoskit_3d::Adaptation;
	use leptoskit_3d::Asset;
	use leptoskit_3d::Gpu;
	use leptoskit_3d::ProceduralMaterial;
	use leptoskit_3d::RenderTarget;
	use leptoskit_3d::Renderer;
	use leptoskit_3d::wgpu;
	use leptoskit_canvas::leptoskit_gpu::GpuHub;

	use super::*;
	use crate::ecs::Entity;
	use crate::hierarchy::Transform3d;
	use crate::hierarchy::propagate_transforms;
	use crate::render3d::Camera3d;
	use crate::render3d::Mesh3d;
	use crate::render3d::Render3dSettings;
	use crate::scene_sync::SceneSync;
	use crate::world::World;

	const SIDE: u32 = 32;
	/// The camera steps this far from the light into the dark, which is too short
	/// to look like a cut.
	const STEP: Vec3 = Vec3::new(1.5, 0.0, 0.0);

	/// A board that glows, `stops` above middle grey, half a metre in front of `at`.
	fn board(world: &mut World, at: Vec3, stops: f32) {
		let paint = ProceduralMaterial::new()
			.base_color([0.0, 0.0, 0.0, 1.0])
			.unlit(true)
			.emissive([0.18 * stops.exp2(); 3], 1.0);
		let board = Asset::box_mesh([1.4, 1.4, 0.1], paint);
		world.spawn((
			Transform3d::from_translation(at + Vec3::NEG_Z * 0.5),
			Mesh3d::new(Arc::new(board)),
		));
	}

	/// A window's way from the game to the picture.
	struct Stage {
		world: World,
		camera: Entity,
		sync: SceneSync,
		renderer: Renderer,
		target: wgpu::Texture,
	}

	impl Stage {
		fn new() -> Option<Self> {
			let device = GpuHub::global().device(None).ok()?;
			let renderer =
				Renderer::with_world(&Gpu::from_device(device.clone()), SceneSync::scene());
			let target = renderer.offscreen(SIDE, SIDE).unwrap();
			let mut world = World::new();
			board(&mut world, Vec3::ZERO, 0.0);
			board(&mut world, STEP, -5.0);
			let camera = world.spawn((Transform3d::IDENTITY, Camera3d::default()));
			let settings = world.get_or_insert_default::<Render3dSettings>();
			settings.post_process.hdr = true;
			settings.post_process.adaptation = Some(Adaptation::natural());

			Some(Self {
				world,
				camera,
				sync: SceneSync::default(),
				renderer,
				target,
			})
		}

		/// How bright the middle of the next picture is.
		fn frame(&mut self) -> u8 {
			propagate_transforms(&mut self.world);
			let scene = self.renderer.world_mut();
			self.sync
				.sync(&mut self.world, scene, &mut |_, _, _| Vec::new())
				.unwrap();
			self.renderer.advance(1.0 / 60.0);
			let view = self
				.target
				.create_view(&wgpu::TextureViewDescriptor::default());
			let target = RenderTarget::new(&view, self.target.format(), SIDE, SIDE);
			self.renderer.render(&target).unwrap();
			let pixels = self.renderer.read_back(&self.target).unwrap();
			pixels[(SIDE * SIDE * 2 + SIDE * 2) as usize]
		}

		fn frames(&mut self, count: u32) -> u8 {
			(0..count).map(|_| self.frame()).last().unwrap()
		}

		fn step(&mut self) {
			self.world
				.get_component_mut::<Transform3d>(self.camera)
				.unwrap()
				.translation = STEP;
		}
	}

	#[test]
	fn the_first_picture_after_a_cut_is_right() {
		let Some(mut stage) = Stage::new() else {
			eprintln!("skipping: no GPU");
			return;
		};
		stage.frames(5);
		stage.step();
		let walked = stage.frame();
		let settled = stage.frames(300);
		assert!(walked + 15 < settled, "{walked} opens to {settled}");

		let mut stage = Stage::new().unwrap();
		stage.frames(5);
		stage.step();
		stage.world.insert(CameraCut);
		let cut = stage.frame();
		assert!(cut.abs_diff(settled) < 2, "{cut} settles to {settled}");
		assert!(stage.world.get::<CameraCut>().is_none(), "it counts once");
	}
}
