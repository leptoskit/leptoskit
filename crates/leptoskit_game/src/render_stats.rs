//! What a frame cost.

use std::time::Duration;

use leptoskit_3d::GpuFrameTime;

/// What the last frame cost and drew.
///
/// `GameWindow` and `GameCanvas` keep one in the [`World`](crate::World) as a
/// resource, so a system or an interface reads it like any other:
///
/// ```
/// use leptoskit_game::GameApp;
/// use leptoskit_game::RenderStats;
/// use leptoskit_game::Stage;
///
/// let mut app = GameApp::new();
/// app.add_fn(Stage::Update, "watch_the_budget", |world| {
/// 	let slow = world
/// 		.get::<RenderStats>()
/// 		.is_some_and(|stats| stats.cpu.as_millis() > 8);
/// 	world.publish("slow", slow);
/// });
/// ```
///
/// Systems run before the frame they are in is drawn, so they read the frame
/// before it. [`TextureStats`](crate::TextureStats) reports image and texture
/// memory alongside these timings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderStats {
	/// Frames presented so far.
	pub frames: u64,
	/// From the start of the frame before to the start of this one. The display
	/// sets it whenever the game keeps up, so it says whether frames are late,
	/// not what one costs. Zero for the first frame after a pause.
	pub interval: Duration,
	/// Running the game's systems and placing its entities: part of
	/// [`Self::cpu`].
	pub simulation: Duration,
	/// All the work the frame did on the CPU, from its first system to handing
	/// the picture over. Waiting for the display to free a picture to draw into
	/// is not counted.
	pub cpu: Duration,
	/// How long the GPU took over the 3D picture, from its first pass to its
	/// last, and which of [`Self::frames`] that was. It is a few frames old,
	/// because the CPU does not wait for it, and it stays until a newer one
	/// arrives: to average it, count only a frame number you have not seen. A
	/// GPU with another frame in hand divides its time, and this counts the
	/// whole stretch, so it reads high when frames queue up. `None` where the
	/// GPU does not say: WebGL2, some browsers, and the first few frames.
	pub gpu: Option<GpuFrameTime>,
	/// Draw calls for the 3D picture.
	pub draws: u32,
	/// Mesh parts drawn, across those calls.
	pub instances: u32,
	/// Triangles in the 3D picture, not counting shadow maps.
	pub triangles: u64,
	/// Mesh parts left out because the camera could not see them.
	pub culled: u32,
	/// Mesh parts in view that this frame left out, or drew more simply,
	/// because their shaders are still being compiled. At 0 the picture has all
	/// that it should, so a loading screen can go. It rises again when something
	/// comes into view that the GPU has not drawn before.
	pub waiting: u32,
	/// The width and height of the window or canvas in the display's pixels.
	pub surface: (u32, u32),
	/// The width and height the 3D picture was drawn at. It is smaller than
	/// [`Self::surface`] when
	/// [`Render3dSettings::resolution`](crate::Render3dSettings::resolution) is
	/// below 1.
	pub picture: (u32, u32),
}

/// Headless frames and frames presented to a window or canvas report
/// the same memory totals.
#[cfg(any(not(target_arch = "wasm32"), feature = "web"))]
pub(crate) fn record_textures(world: &mut crate::World, renderer: &leptoskit_3d::Renderer) {
	*world.get_or_insert_default::<crate::TextureStats>() = renderer.texture_stats();
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn a_game_can_read_its_texture_budget_after_drawing() {
	use std::sync::Arc;

	use leptoskit_3d::Asset;
	use leptoskit_canvas::leptoskit_gpu::GpuHub;

	if GpuHub::global().device(None).is_err() {
		return eprintln!("skipping: no GPU");
	}

	let mut world = crate::World::new();
	let quad = Asset::textured_quad(1.0, 1.0, 2, 2, vec![255; 16], true);
	world.spawn((
		crate::Transform3d::default(),
		crate::Mesh3d::new(Arc::new(quad)),
	));
	let mut renderer = crate::GameRenderer3d::new().unwrap();
	renderer.render_frame(&mut world, None, 16, 16).unwrap();
	let stats = world.get::<crate::TextureStats>().unwrap();
	assert_eq!(stats.image_bytes, 16);
	assert_eq!(stats.texture_bytes, 16 + 4);
}
