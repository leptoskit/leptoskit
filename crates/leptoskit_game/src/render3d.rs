//! Unified 3D PBR game rendering (`leptoskit_3d` + `leptoskit_canvas` sharing
//! one [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device), interactive
//! [`GameSession`], and diegetic world-space VR/AR UI panels ([`WorldUiQuad`],
//! [`WorldUiStore`], [`raycast_world_ui`]).

use std::sync::Arc;

use glam::Mat4;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::Backdrop;
use leptoskit_3d::LightProbes;
use leptoskit_3d::PostProcessConfig;
use leptoskit_3d::ShadowConfig;
use leptoskit_3d::Sky;
use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;

use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::inbox::GameSender;
use crate::interpolate::Placement;
use crate::overlay;
use crate::scene_sync::PaintPanel;
use crate::world::World;

/// 3D renderable mesh component referencing a shared [`leptoskit_3d::Asset`]
/// (loaded from glTF/GLB or created procedurally with `Asset::sphere`,
/// `Asset::box_mesh`, `Asset::capsule`, etc.).
#[derive(Clone, Debug)]
pub struct Mesh3d {
	/// Shared immutable 3D mesh/material asset.
	pub asset: Arc<Asset>,
	/// Whether this entity is currently drawn.
	pub visible: bool,
	/// Optional linear RGBA tint multiplier (`[1.0; 4]` = untinted).
	pub tint: [f32; 4],
}

impl Mesh3d {
	/// Creates a visible, untinted 3D mesh component.
	#[must_use]
	pub const fn new(asset: Arc<Asset>) -> Self {
		Self {
			asset,
			visible: true,
			tint: [1.0, 1.0, 1.0, 1.0],
		}
	}

	/// Sets a linear RGBA tint multiplier.
	#[must_use]
	pub const fn with_tint(mut self, tint: [f32; 4]) -> Self {
		self.tint = tint;
		self
	}
}

/// Plays one of a model's clips on an entity with a [`Mesh3d`].
///
/// Replacing it crossfades to the new clip, over the new clip's
/// [`fade`](leptoskit_3d::Play::fade); removing it fades back to the model's
/// rest pose. A clip goes by the game's clock from the fixed step in which it is
/// set, also while nothing is drawn, so it slows and stops with
/// [`Time::time_scale`](crate::Time::time_scale). To be somewhere else in it at
/// that step, give it a [`phase`](leptoskit_3d::Play::phase).
///
/// ```
/// use leptoskit_game::Animation3d;
/// use leptoskit_game::leptoskit_3d::Play;
///
/// let walking = Animation3d(Play::new("walk").speed(1.2).fade(0.2));
/// assert_eq!(walking.0.clip, "walk");
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Animation3d(pub leptoskit_3d::Play);

/// Perspective 3D camera component synced from its entity's
/// [`GlobalTransform`](crate::GlobalTransform) (or
/// [`Transform3d`](crate::Transform3d)).
///
/// One camera draws. When several are [`active`](Self::active), it is the one
/// whose [`Entity`] compares lowest, whatever order they are stored in. To
/// change cameras, make one active and the others not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera3d {
	/// Vertical field of view in radians (default `0.85`).
	pub fov_y: f32,
	/// Near clip plane in meters (default `0.1`).
	pub near: f32,
	/// Far clip plane in meters (default `200.0`).
	pub far: f32,
	/// Whether this camera may draw. The lowest active [`Entity`] does.
	pub active: bool,
}

impl Default for Camera3d {
	fn default() -> Self {
		Self {
			fov_y: 0.85,
			near: 0.1,
			far: 200.0,
			active: true,
		}
	}
}

/// Directional sun/key light component synced to `leptoskit_3d` (with CSM shadows).
///
/// One lights the scene. When several entities have one, it is the entity that
/// compares lowest, whatever order they are stored in, as with [`Camera3d`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectionalLight3d {
	/// Linear RGB light color.
	pub color: [f32; 3],
	/// Light intensity (default `2.5`).
	pub intensity: f32,
	/// Direction rays travel (overridden by entity `GlobalTransform::forward()` if present).
	pub direction: [f32; 3],
	/// Ambient hemisphere brightness (`0.0..=2.0`).
	pub ambient: f32,
}

impl Default for DirectionalLight3d {
	fn default() -> Self {
		Self {
			color: [1.0, 0.98, 0.94],
			intensity: 2.5,
			direction: [-0.4, -0.8, -0.45],
			ambient: 0.35,
		}
	}
}

/// Local point light component synced to `leptoskit_3d` Clustered Forward+.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointLight3d {
	/// Linear RGB color.
	pub color: [f32; 3],
	/// Luminous intensity.
	pub intensity: f32,
	/// Effective attenuation range in meters.
	pub range: f32,
}

impl Default for PointLight3d {
	fn default() -> Self {
		Self {
			color: [1.0, 0.9, 0.75],
			intensity: 8.0,
			range: 12.0,
		}
	}
}

/// Local spot light component synced to `leptoskit_3d` Clustered Forward+ (with shadow casting).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotLight3d {
	/// Linear RGB color.
	pub color: [f32; 3],
	/// Luminous intensity.
	pub intensity: f32,
	/// Effective range in meters.
	pub range: f32,
	/// Inner full-intensity half-cone angle in radians.
	pub inner_cone: f32,
	/// Outer falloff half-cone angle in radians.
	pub outer_cone: f32,
	/// Whether this spotlight casts a shadow in the local shadow atlas.
	pub shadows: bool,
}

impl Default for SpotLight3d {
	fn default() -> Self {
		Self {
			color: [1.0, 1.0, 1.0],
			intensity: 16.0,
			range: 20.0,
			inner_cone: 0.25,
			outer_cone: 0.55,
			shadows: true,
		}
	}
}

/// What light reaches each part of a place, which keeps the light of a [`Sky`]
/// from under its roofs and trees, and lets the ground light them from below. Bake it with [`LightProbes::bake`], from the
/// models that stand still there. If there are several, the one with the lowest
/// [`Entity`] counts.
#[derive(Debug, Clone)]
pub struct LightProbes3d(pub Arc<LightProbes>);

/// Global 3D scene rendering configuration resource stored in [`World`].
#[derive(Debug, Clone, PartialEq)]
pub struct Render3dSettings {
	/// Scene backdrop color or transparency.
	pub backdrop: Backdrop,
	/// Cascaded shadow map & local shadow atlas configuration.
	pub shadows: ShadowConfig,
	/// HDR bloom, auto-exposure, and filmic tonemapping configuration.
	pub post_process: PostProcessConfig,
	/// Exposure multiplier (`1.0` default). A scene with a [`Sky`] takes its
	/// exposure from [`Sky::ev100`] instead.
	pub exposure: f32,
	/// An outdoor sky and its sun, which light the scene in place of
	/// [`DirectionalLight3d`] and the built-in studio. `None` by default.
	/// [`Backdrop::Sky`] draws it.
	pub sky: Option<Sky>,
	/// How much of the window's or canvas's resolution to draw the 3D picture
	/// at, each way, from 0.1 to 1 (the default). At 0.5 it has a quarter of
	/// the pixels and is stretched to fit. The interface keeps every pixel.
	///
	/// It can change on any frame, so a game can lower it while frames run
	/// late. For a height in pixels, divide it by the height of
	/// [`RenderStats::surface`](crate::RenderStats::surface).
	///
	/// `GameRenderer3d` draws exactly the size it is asked for instead.
	pub resolution: f32,
}

impl Default for Render3dSettings {
	fn default() -> Self {
		Self {
			backdrop: Backdrop::Color([0.05, 0.08, 0.13, 1.0]),
			shadows: ShadowConfig::default(),
			post_process: PostProcessConfig::default(),
			exposure: 1.0,
			sky: None,
			resolution: 1.0,
		}
	}
}

// =============================================================================
// World-Space 3D / VR / AR UI Panels
// =============================================================================
/// Identifier for a world-space UI surface stored inside [`WorldUiStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldUiPanelId(pub u32);

/// ECS component placing a live, interactive leptoskit UI panel into 3D space
/// (ideal for VR/AR floating interfaces and diegetic game terminals).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldUiQuad {
	/// Surface stored in [`WorldUiStore`].
	pub panel: WorldUiPanelId,
	/// Physical panel width in world meters.
	pub width: f32,
	/// Physical panel height in world meters.
	pub height: f32,
	/// Render UI cleanly unlit (self-illuminated screen) vs PBR-lit.
	pub unlit: bool,
	/// Whether the panel is visible and raycastable.
	pub visible: bool,
}

impl WorldUiQuad {
	/// Creates a visible, unlit world-space UI panel of `(width, height)` meters.
	#[must_use]
	pub const fn new(panel: WorldUiPanelId, width: f32, height: f32) -> Self {
		Self {
			panel,
			width,
			height,
			unlit: true,
			visible: true,
		}
	}
}

/// Result of intersecting a 3D world ray with a [`WorldUiQuad`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldUiHit {
	/// Ray distance from origin to the quad plane.
	pub distance: f32,
	/// World-space intersection point on the panel.
	pub world_point: Vec3,
	/// Normalized panel UV coordinates (`(0, 0)` top-left, `(1, 1)` bottom-right).
	pub uv: [f32; 2],
	/// Mapped 2D UI pixel coordinates on the panel's [`NativeSurface`].
	pub pixel: [f32; 2],
	/// Whether a control inside the panel's leptoskit tree was hit.
	pub hit_control: bool,
}

/// Intersects a 3D world ray `(ray_origin, ray_dir)` against an oriented
/// [`WorldUiQuad`] positioned by `panel_world` (`[-w/2, w/2] × [-h/2, h/2]` in
/// local XY, facing `+Z`), returning normalized UV and pixel coordinates.
#[must_use]
pub fn intersect_world_ui_quad(
	panel_world: Mat4,
	width: f32,
	height: f32,
	pixel_width: u32,
	pixel_height: u32,
	ray_origin: Vec3,
	ray_dir: Vec3,
) -> Option<WorldUiHit> {
	let dir = ray_dir.try_normalize()?;
	let inv = panel_world.inverse();
	let local_o = inv.transform_point3(ray_origin);
	let local_d = inv.transform_vector3(dir);

	if local_d.z.abs() < 1.0e-6 {
		return None;
	}

	let t = -local_o.z / local_d.z;

	if t < 0.0 {
		return None;
	}

	let hit_local = local_o + local_d * t;
	let half_w = width.max(1.0e-4) * 0.5;
	let half_h = height.max(1.0e-4) * 0.5;

	if hit_local.x.abs() > half_w || hit_local.y.abs() > half_h {
		return None;
	}

	let u = (hit_local.x / width.max(1.0e-4) + 0.5).clamp(0.0, 1.0);
	let v = (0.5 - hit_local.y / height.max(1.0e-4)).clamp(0.0, 1.0);
	let world_point = panel_world.transform_point3(hit_local);
	let distance = (world_point - ray_origin).length();
	Some(WorldUiHit {
		distance,
		world_point,
		uv: [u, v],
		pixel: [u * pixel_width as f32, v * pixel_height as f32],
		hit_control: false,
	})
}

/// Retained leptoskit UI surface backing one [`WorldUiPanelId`].
pub struct WorldUiSurface {
	surface: NativeSurface<HeadlessBackend>,
	pixel_width: u32,
	pixel_height: u32,
	/// The interface as last painted, on a quad one metre square: lit, then
	/// unlit.
	painted: [Option<Arc<Asset>>; 2],
	version: u64,
}

impl WorldUiSurface {
	/// Commits a new leptoskit UI element tree to this world-space panel.
	pub fn set_ui(&mut self, element: Element) {
		self.surface.set_owned_root(element);
		// The panel is painted from the tree; nothing replays its mutations.
		self.surface.backend_mut().take_log();
		self.painted = [None, None];
		self.version = self.version.wrapping_add(1);
	}

	/// The painted interface, once [`Self::repaint`] has run since it changed.
	pub(crate) const fn asset(&self, unlit: bool) -> Option<&Arc<Asset>> {
		self.painted[unlit as usize].as_ref()
	}

	/// Paints the interface with `paint` if it changed since it was last
	/// painted.
	pub(crate) fn repaint(&mut self, unlit: bool, paint: PaintPanel<'_>) {
		let painted = &mut self.painted[usize::from(unlit)];

		if painted.is_some() {
			return;
		}

		let list = overlay::read(&self.surface).into_draw_list();
		*painted = Some(Arc::new(Asset::textured_quad(
			1.0,
			1.0,
			self.pixel_width,
			self.pixel_height,
			paint(&list, self.pixel_width, self.pixel_height),
			unlit,
		)));
	}

	/// Borrows the underlying `NativeSurface` for inspection or custom events.
	#[must_use]
	pub const fn surface(&self) -> &NativeSurface<HeadlessBackend> {
		&self.surface
	}

	/// Pixel dimensions `(width, height)`.
	#[must_use]
	pub const fn pixel_size(&self) -> (u32, u32) {
		(self.pixel_width, self.pixel_height)
	}

	/// Monotonic revision bumped whenever the panel UI changes.
	#[must_use]
	pub const fn version(&self) -> u64 {
		self.version
	}

	/// Hit-tests 2D panel coordinates `(px, py)` and optionally dispatches a
	/// `NativeEvent::Press` to the hit leptoskit control.
	pub fn pointer_interact(&self, px: f32, py: f32, press: bool) -> bool {
		let Some(node) = self.surface.hit_test(px, py) else {
			return false;
		};

		if press {
			self.surface.dispatch_event(node, &NativeEvent::Press);
		}

		true
	}
}

/// World resource managing interactive 3D world-space leptoskit UI surfaces.
#[derive(Default)]
pub struct WorldUiStore {
	panels: FastMap<WorldUiPanelId, WorldUiSurface>,
	next_id: u32,
}

impl WorldUiStore {
	/// Creates a new world-space UI surface at `(pixel_width, pixel_height)`
	/// initialized with `root` and returns its [`WorldUiPanelId`].
	pub fn create_panel(
		&mut self,
		pixel_width: u32,
		pixel_height: u32,
		root: Element,
	) -> WorldUiPanelId {
		let w = pixel_width.clamp(16, 2048);
		let h = pixel_height.clamp(16, 2048);
		let mut surface = NativeSurface::new(HeadlessBackend::new());
		surface.set_viewport(w as f32, h as f32);
		surface.set_owned_root(root);
		self.next_id += 1;
		let id = WorldUiPanelId(self.next_id);
		self.panels.insert(
			id,
			WorldUiSurface {
				surface,
				pixel_width: w,
				pixel_height: h,
				painted: [None, None],
				version: 1,
			},
		);
		id
	}

	/// Updates the leptoskit component tree rendered on panel `id`.
	pub fn update_panel(&mut self, id: WorldUiPanelId, root: Element) -> bool {
		let Some(panel) = self.panels.get_mut(&id) else {
			return false;
		};
		panel.set_ui(root);
		true
	}

	/// Borrows a surface immutably.
	#[must_use]
	pub fn get(&self, id: WorldUiPanelId) -> Option<&WorldUiSurface> {
		self.panels.get(&id)
	}

	/// Borrows a surface mutably.
	pub fn get_mut(&mut self, id: WorldUiPanelId) -> Option<&mut WorldUiSurface> {
		self.panels.get_mut(&id)
	}
}

/// Raycasts a 3D world ray against all visible [`WorldUiQuad`] entities in
/// `world`, maps the nearest intersection into the panel's 2D pixel space, and
/// optionally dispatches `NativeEvent::Press` to the hit leptoskit control!
///
/// It finds a panel where the player sees it. With
/// [`Interpolation`](crate::Interpolation), as in `GameWindow` and
/// `GameCanvas`, a moving panel is drawn between two fixed steps, and that is
/// where a ray hits it: between frames and in
/// [`Stage::PreUpdate`](crate::Stage::PreUpdate), the picture on the screen;
/// after a frame's fixed steps, the one that frame is about to draw.
///
/// Rays that gameplay casts, such as [`physics_raycast`](crate::physics_raycast)
/// and [`physics_sphere_cast`](crate::physics_sphere_cast), meet the
/// simulation where its last fixed step left it, so a shot does not depend on
/// the display's refresh rate.
pub fn raycast_world_ui(
	world: &mut World,
	ray_origin: Vec3,
	ray_dir: Vec3,
	press: bool,
) -> Option<(Entity, WorldUiHit)> {
	let mut candidates: Vec<(Entity, WorldUiQuad, Mat4)> = Vec::new();
	let mut placement = Placement::new(world);
	world.for_each_read::<(Entity, &WorldUiQuad)>(|(entity, quad)| {
		if quad.visible {
			candidates.push((entity, *quad, placement.of(entity)));
		}
	});

	// A panel's own controls post to the game it stands in.
	let _speaking = GameSender::speaking(world);
	let store = world.get::<WorldUiStore>()?;
	let mut best: Option<(Entity, WorldUiPanelId, WorldUiHit)> = None;

	for (entity, quad, mat) in candidates {
		let Some(panel) = store.get(quad.panel) else {
			continue;
		};
		let (pw, ph) = panel.pixel_size();

		if let Some(hit) =
			intersect_world_ui_quad(mat, quad.width, quad.height, pw, ph, ray_origin, ray_dir)
			&& best.is_none_or(|(_, _, prev)| hit.distance < prev.distance)
		{
			best = Some((entity, quad.panel, hit));
		}
	}

	let (entity, panel_id, mut hit) = best?;

	if let Some(panel) = store.get(panel_id) {
		hit.hit_control = panel.pointer_interact(hit.pixel[0], hit.pixel[1], press);
	}

	Some((entity, hit))
}

// =============================================================================
// Native Unified 3D PBR + 2D HUD Renderer & Interactive GameSession
// =============================================================================
#[cfg(not(target_arch = "wasm32"))]
mod native_impl {
	use super::*;
	use crate::Error;
	use crate::character::pose_characters;
	use crate::ecs::GameApp;
	use crate::hierarchy::propagate_transforms;
	use crate::picture_clock::PictureClock;
	use crate::raster;
	use crate::scene;
	use crate::scene_sync::SceneSync;
	use crate::sim::Input;
	use crate::water;

	/// Draws frames to pixels in memory, for tests, screenshots, and tools:
	/// `leptoskit_3d` for the world (PBR, cascaded shadows, clustered lights,
	/// HDR post-processing) and `leptoskit_canvas` for the interface over it,
	/// on the shared [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device.
	///
	/// Reading a frame back waits for the GPU. A running game uses
	/// `GameWindow` or `GameCanvas`, which present to a window or a canvas
	/// without doing so.
	pub struct GameRenderer3d {
		renderer: leptoskit_3d::Renderer,
		canvas: leptoskit_canvas::Renderer,
		sync: SceneSync,
		clock: PictureClock,
	}

	impl GameRenderer3d {
		/// Initializes the unified 3D + 2D GPU renderer using the process-wide
		/// shared [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device.
		pub fn new() -> Result<Self, Error> {
			let device = leptoskit_canvas::leptoskit_gpu::GpuHub::global()
				.device(None)
				.map_err(|err| Error::Gpu(err.to_string()))?;
			let gpu = leptoskit_3d::Gpu::from_device(device.clone());

			Ok(Self {
				renderer: leptoskit_3d::Renderer::with_world(&gpu, SceneSync::scene()),
				canvas: leptoskit_canvas::Renderer::from_gpu(
					&device,
					leptoskit_canvas::wgpu::TextureFormat::Rgba8Unorm,
				),
				sync: SceneSync::default(),
				clock: PictureClock::default(),
			})
		}

		/// What draws the scene, for a test that uses it for something else too.
		#[cfg(test)]
		pub(crate) const fn renderer_mut(&mut self) -> &mut leptoskit_3d::Renderer {
			&mut self.renderer
		}

		/// Brings the scene up to date with `world`, draws it, and composites
		/// `hud` (if any) on top, as straight RGBA rows.
		///
		/// Entities keep their scene nodes from one call to the next. Animations
		/// and the world's [`Water`](leptoskit_3d::water::Water), if it has one, are
		/// where the game's clock has them: [`Time`](crate::Time), as
		/// [`GameApp::update`](crate::GameApp::update) moves it on. They are the same
		/// in another picture of the same moment, whatever was drawn before it.
		pub fn render_frame(
			&mut self,
			world: &mut World,
			hud: Option<&NativeSurface<HeadlessBackend>>,
			width: u32,
			height: u32,
		) -> Result<Vec<u8>, Error> {
			if width == 0 || height == 0 {
				return Err(Error::Empty);
			}

			let canvas = &mut self.canvas;
			self.sync.sync(
				world,
				self.renderer.world_mut(),
				&mut |list, width, height| paint_interface(canvas, list, width, height),
			)?;
			pose_characters(world, &self.sync, self.renderer.world_mut());
			let passed = self
				.clock
				.go_on(world, &self.sync, self.renderer.world_mut());
			self.renderer.catch_up(passed);
			water::advance(world);

			let drawn = match water::in_view(world, &self.renderer) {
				Some(water) => self
					.renderer
					.render_to_rgba_with_water(width, height, water),
				None => self.renderer.render_to_rgba(width, height),
			};

			let mut rgba = drawn.map_err(|err| Error::Gpu(err.to_string()))?;

			if let Some(surface) = hud {
				let overlay = overlay::read(surface);

				if !overlay.is_empty() {
					let list = overlay.into_draw_list();
					let interface = paint_interface(&mut self.canvas, &list, width, height);
					alpha_over(&mut rgba, &interface);
				}
			}

			crate::render_stats::record_textures(world, &self.renderer);
			Ok(rgba)
		}
	}

	/// Draws `list` with the GPU, or on the CPU when the GPU refuses.
	fn paint_interface(
		canvas: &mut leptoskit_canvas::Renderer,
		list: &raster::DrawList,
		width: u32,
		height: u32,
	) -> Vec<u8> {
		canvas
			.render_to_rgba(&scene::to_scene(list, width, height), width, height, 1.0)
			.unwrap_or_else(|_| {
				let mut pixels = Vec::new();
				raster::paint_into(&mut pixels, list, width, height);
				pixels
			})
	}

	/// Interactive real-time frame-pump session uniting a modular [`GameApp`],
	/// screen-space `leptoskit_native` HUD, diegetic [`WorldUiQuad`] VR/AR panels,
	/// input actions, and [`GameRenderer3d`].
	pub struct GameSession {
		app: GameApp,
		hud_surface: NativeSurface<HeadlessBackend>,
		renderer: Option<GameRenderer3d>,
		width: u32,
		height: u32,
		input: Input,
	}

	impl GameSession {
		/// Creates an interactive session around `app` at `(width, height)` pixels.
		#[must_use]
		pub fn new(mut app: GameApp, width: u32, height: u32) -> Self {
			GameSender::open(app.world_mut());
			let mut hud_surface = NativeSurface::new(HeadlessBackend::new());
			hud_surface.set_viewport(width as f32, height as f32);
			Self {
				app,
				hud_surface,
				renderer: None,
				width: width.max(1),
				height: height.max(1),
				input: Input::default(),
			}
		}

		/// Resizes the session's viewport and HUD layout.
		pub fn resize(&mut self, width: u32, height: u32) {
			self.width = width.max(1);
			self.height = height.max(1);
			self.hud_surface
				.set_viewport(self.width as f32, self.height as f32);
		}

		/// Borrows the underlying [`GameApp`].
		#[must_use]
		pub const fn app(&self) -> &GameApp {
			&self.app
		}

		/// Mutably borrows the underlying [`GameApp`].
		pub fn app_mut(&mut self) -> &mut GameApp {
			&mut self.app
		}

		/// Updates held input actions exposed to systems via the [`Input`] resource.
		pub fn set_held_actions(&mut self, actions: impl IntoIterator<Item = String>) {
			let list: Vec<String> = actions.into_iter().collect();
			self.input.set_held(&list);
		}

		/// Dispatches a pointer click at HUD screen pixel `(x, y)`, returning
		/// `true` if a HUD control absorbed the press.
		pub fn tap_hud_point(&self, x: f32, y: f32) -> bool {
			let Some(node) = self.hud_surface.hit_test(x, y) else {
				return false;
			};
			let _speaking = GameSender::speaking(self.app.world());
			self.hud_surface.dispatch_event(node, &NativeEvent::Press);
			true
		}

		/// Raycasts a 3D world ray (e.g. camera crosshair or VR laser pointer)
		/// against all [`WorldUiQuad`] panels and dispatches a press if hit.
		pub fn tap_world_ui_ray(
			&mut self,
			ray_origin: Vec3,
			ray_dir: Vec3,
		) -> Option<(Entity, WorldUiHit)> {
			raycast_world_ui(self.app.world_mut(), ray_origin, ray_dir, true)
		}

		/// Steps the ECS [`GameApp`] by `dt` seconds, commits `hud(world)`, and
		/// renders the 3D PBR world + 2D HUD overlay to straight RGBA pixels.
		pub fn step_and_render(
			&mut self,
			dt: f32,
			hud: impl FnOnce(&World) -> Element,
		) -> Result<Vec<u8>, Error> {
			let world = self.app.world_mut();
			let mut input = self.input.clone();
			if let Some(previous) = world.get_mut::<Input>() {
				input.carry_on(previous);
			}
			world.insert(input);
			self.app.update(dt);
			propagate_transforms(self.app.world_mut());

			let root = hud(self.app.world());
			self.hud_surface.set_owned_root(root);
			// The overlay is read from the tree; nothing replays its mutations.
			self.hud_surface.backend_mut().take_log();

			if self.renderer.is_none() {
				self.renderer = Some(GameRenderer3d::new()?);
			}

			let renderer = self
				.renderer
				.as_mut()
				.ok_or_else(|| Error::Gpu("3D renderer not initialized".to_owned()))?;
			renderer.render_frame(
				self.app.world_mut(),
				Some(&self.hud_surface),
				self.width,
				self.height,
			)
		}
	}

	/// Standard Porter-Duff `src-over` straight RGBA alpha composite.
	fn alpha_over(dst: &mut [u8], src: &[u8]) {
		for (d, s) in dst
			.as_chunks_mut::<4>()
			.0
			.iter_mut()
			.zip(src.as_chunks::<4>().0)
		{
			let sa = u32::from(s[3]);

			if sa == 0 {
				continue;
			}

			if sa == 255 {
				d.copy_from_slice(s);
				continue;
			}

			let inv = 255 - sa;

			d[0] = ((u32::from(s[0]) * sa + u32::from(d[0]) * inv + 127) / 255) as u8;
			d[1] = ((u32::from(s[1]) * sa + u32::from(d[1]) * inv + 127) / 255) as u8;
			d[2] = ((u32::from(s[2]) * sa + u32::from(d[2]) * inv + 127) / 255) as u8;
			d[3] = (sa + (u32::from(d[3]) * inv + 127) / 255).min(255) as u8;
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
pub use native_impl::GameRenderer3d;
#[cfg(not(target_arch = "wasm32"))]
pub use native_impl::GameSession;

#[cfg(test)]
mod tests {
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;

	use leptoskit_native::components::Button;
	use leptoskit_native::components::View;

	use super::*;
	use crate::hierarchy::Transform3d;
	use crate::hierarchy::propagate_transforms;

	#[test]
	fn world_ui_raycast_maps_3d_ray_to_2d_button_press() {
		let pressed = Arc::new(AtomicBool::new(false));
		let flag = Arc::clone(&pressed);

		let mut world = World::new();
		let panel_id = world.get_or_insert_default::<WorldUiStore>().create_panel(
			200,
			100,
			View().class("w-full h-full bg-black").child(
				Button("Launch")
					.class("w-full h-full bg-white text-black")
					.on_press(move || flag.store(true, Ordering::SeqCst)),
			),
		);
		let panel_entity = world.spawn((
			Transform3d::from_xyz(0.0, 1.5, -2.0),
			WorldUiQuad::new(panel_id, 2.0, 1.0),
		));
		propagate_transforms(&mut world);

		// Ray directly through center of panel hits UV (0.5, 0.5) -> pixel (100, 50) -> presses Button!
		let (hit_entity, hit) =
			raycast_world_ui(&mut world, Vec3::new(0.0, 1.5, 0.0), Vec3::NEG_Z, true)
				.expect("3D ray must intersect WorldUiQuad");
		assert_eq!(hit_entity, panel_entity);
		assert!((hit.distance - 2.0).abs() < 1.0e-4);
		assert!((hit.uv[0] - 0.5).abs() < 1.0e-4);
		assert!((hit.uv[1] - 0.5).abs() < 1.0e-4);
		assert!(hit.hit_control);
		assert!(
			pressed.load(Ordering::SeqCst),
			"3D ray press must trigger button callback"
		);

		// Ray missing the panel returns None.
		assert!(
			raycast_world_ui(&mut world, Vec3::new(5.0, 1.5, 0.0), Vec3::NEG_Z, true).is_none()
		);
	}
}
