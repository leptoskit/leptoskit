//! Unified 3D PBR game rendering (`leptoskit_3d` + `leptoskit_canvas` sharing
//! one [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device), interactive
//! [`GameSession`], and diegetic world-space VR/AR UI panels ([`WorldUiQuad`],
//! [`WorldUiStore`], [`raycast_world_ui`]).

use std::sync::Arc;

use glam::Mat4;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::Backdrop;
use leptoskit_3d::PostProcessConfig;
use leptoskit_3d::ShadowConfig;
use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;

use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Transform3d;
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

/// Perspective 3D camera component synced from its entity's [`GlobalTransform`]
/// (or [`Transform3d`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera3d {
	/// Vertical field of view in radians (default `0.85`).
	pub fov_y: f32,
	/// Near clip plane in meters (default `0.1`).
	pub near: f32,
	/// Far clip plane in meters (default `200.0`).
	pub far: f32,
	/// Whether this camera is active for rendering.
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

/// Global 3D scene rendering configuration resource stored in [`World`].
#[derive(Debug, Clone, PartialEq)]
pub struct Render3dSettings {
	/// Scene backdrop color or transparency.
	pub backdrop: Backdrop,
	/// Cascaded shadow map & local shadow atlas configuration.
	pub shadows: ShadowConfig,
	/// HDR bloom, auto-exposure, and filmic tonemapping configuration.
	pub post_process: PostProcessConfig,
	/// Exposure multiplier (`1.0` default).
	pub exposure: f32,
}

impl Default for Render3dSettings {
	fn default() -> Self {
		Self {
			backdrop: Backdrop::Color([0.05, 0.08, 0.13, 1.0]),
			shadows: ShadowConfig::default(),
			post_process: PostProcessConfig::default(),
			exposure: 1.0,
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
	#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
	cached_asset: Option<Arc<Asset>>,
	#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
	cached_dims: (f32, f32, bool),
	dirty: bool,
	version: u64,
}

impl WorldUiSurface {
	/// Commits a new leptoskit UI element tree to this world-space panel.
	pub fn set_ui(&mut self, element: Element) {
		self.surface.set_owned_root(element);
		self.dirty = true;
		self.version = self.version.wrapping_add(1);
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
				cached_asset: None,
				cached_dims: (0.0, 0.0, true),
				dirty: true,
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
pub fn raycast_world_ui(
	world: &mut World,
	ray_origin: Vec3,
	ray_dir: Vec3,
	press: bool,
) -> Option<(Entity, WorldUiHit)> {
	let mut candidates: Vec<(Entity, WorldUiQuad, Mat4)> = Vec::new();
	world.for_each_read::<(Entity, &WorldUiQuad)>(|(entity, quad)| {
		if !quad.visible {
			return;
		}

		let mat = world
			.get_component::<GlobalTransform>(entity)
			.map(|g| g.0)
			.or_else(|| {
				world
					.get_component::<Transform3d>(entity)
					.map(Transform3d::to_matrix)
			})
			.unwrap_or(Mat4::IDENTITY);
		candidates.push((entity, *quad, mat));
	});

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
	use leptoskit_3d::AssetId;
	use leptoskit_3d::Light;
	use leptoskit_3d::NodeId;
	use leptoskit_3d::Op;
	use leptoskit_3d::ProceduralMaterial;
	use leptoskit_3d::PunctualLight;

	use super::*;
	use crate::Error;
	use crate::ecs::GameApp;
	use crate::hierarchy::propagate_transforms;
	use crate::overlay;
	use crate::raster::DrawList;
	use crate::scene;
	use crate::sim::Input;
	use crate::world::Mesh;
	use crate::world::Transform;

	/// Unified GPU renderer combining `leptoskit_3d::Renderer` (PBR, CSM shadows,
	/// Clustered Forward+, HDR bloom/AgX) and `leptoskit_canvas::Renderer`
	/// (2D HUD overlay & world-space UI panels) on ONE shared
	/// [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device.
	pub struct GameRenderer3d {
		renderer_3d: leptoskit_3d::Renderer,
		canvas: leptoskit_canvas::Renderer,
		/// Maps `Arc::as_ptr(asset)` to uploaded `AssetId`.
		asset_ids: FastMap<usize, AssetId>,
		/// Cached procedural unit boxes keyed by straight sRGB RGBA color.
		cube_assets: FastMap<[u8; 4], Arc<Asset>>,
		next_asset_id: u32,
		/// Currently spawned 3D node IDs tracked across frames.
		active_nodes: Vec<NodeId>,
	}

	impl GameRenderer3d {
		/// Initializes the unified 3D + 2D GPU renderer using the process-wide
		/// shared [`GpuHub`](leptoskit_canvas::leptoskit_gpu::GpuHub) device.
		pub fn new() -> Result<Self, Error> {
			let device = leptoskit_canvas::leptoskit_gpu::GpuHub::global()
				.device(None)
				.map_err(|err| Error::Gpu(err.to_string()))?;
			let gpu_3d = leptoskit_3d::Gpu::from_device(device.clone());
			let renderer_3d = leptoskit_3d::Renderer::new(&gpu_3d);
			let canvas = leptoskit_canvas::Renderer::from_gpu(
				&device,
				leptoskit_canvas::wgpu::TextureFormat::Rgba8Unorm,
			);
			Ok(Self {
				renderer_3d,
				canvas,
				asset_ids: FastMap::default(),
				cube_assets: FastMap::default(),
				next_asset_id: 1,
				active_nodes: Vec::new(),
			})
		}

		fn ensure_asset(&mut self, asset: &Arc<Asset>) -> AssetId {
			let key = Arc::as_ptr(asset) as usize;

			if let Some(&id) = self.asset_ids.get(&key) {
				return id;
			}

			let id = AssetId(self.next_asset_id);
			self.next_asset_id += 1;
			let w3d = self.renderer_3d.world_mut();
			w3d.apply([Op::LoadAsset {
				asset: id,
				path: format!("game/asset_{}.glb", id.0),
			}]);
			let _ = w3d.take_loads();

			w3d.asset_loaded(id, Ok(Arc::clone(asset)));
			let _ = w3d.take_events();
			self.asset_ids.insert(key, id);
			id
		}

		fn cube_asset_for_color(&mut self, color: [u8; 4]) -> Arc<Asset> {
			if let Some(cached) = self.cube_assets.get(&color) {
				return Arc::clone(cached);
			}

			let srgb_to_lin = |c: u8| {
				let s = f32::from(c) / 255.0;

				if s <= 0.04045 {
					s / 12.92
				} else {
					((s + 0.055) / 1.055).powf(2.4)
				}
			};
			let rgba = [
				srgb_to_lin(color[0]),
				srgb_to_lin(color[1]),
				srgb_to_lin(color[2]),
				f32::from(color[3]) / 255.0,
			];
			let asset = Arc::new(Asset::box_mesh(
				[1.0, 1.0, 1.0],
				ProceduralMaterial::new()
					.base_color(rgba)
					.roughness(0.55)
					.metallic(0.05),
			));

			self.cube_assets.insert(color, Arc::clone(&asset));
			asset
		}

		fn rasterize_panel_asset(
			&mut self,
			panel: &mut WorldUiSurface,
			width_m: f32,
			height_m: f32,
			unlit: bool,
		) -> Arc<Asset> {
			let dims = (width_m, height_m, unlit);

			if !panel.dirty
				&& panel.cached_dims == dims
				&& let Some(cached) = &panel.cached_asset
			{
				return Arc::clone(cached);
			}
			let ov = overlay::read(&panel.surface);
			let list = DrawList {
				sky: [0, 0, 0, 0],
				quads: Vec::new(),
				rects: ov.rects,
				glyphs: ov.glyphs,
			};
			let canvas_scene = scene::to_scene(&list, panel.pixel_width, panel.pixel_height);
			let rgba = self
				.canvas
				.render_to_rgba(&canvas_scene, panel.pixel_width, panel.pixel_height, 1.0)
				.unwrap_or_else(|_| {
					let mut cpu = Vec::new();
					crate::raster::paint_into(
						&mut cpu,
						&list,
						panel.pixel_width,
						panel.pixel_height,
					);
					cpu
				});
			let asset = Arc::new(Asset::textured_quad(
				width_m,
				height_m,
				panel.pixel_width,
				panel.pixel_height,
				rgba,
				unlit,
			));
			panel.cached_asset = Some(Arc::clone(&asset));
			panel.cached_dims = dims;
			panel.dirty = false;
			asset
		}

		/// Synchronizes `world` into `leptoskit_3d`, renders the 3D scene to RGBA,
		/// and composites `hud` (if any) on top using `leptoskit_canvas`.
		#[allow(clippy::too_many_lines)]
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

			// Clear prior frame's dynamic scene nodes cleanly.
			if !self.active_nodes.is_empty() {
				let removes: Vec<Op> = self
					.active_nodes
					.drain(..)
					.map(|node| Op::Remove { node })
					.collect();
				self.renderer_3d.world_mut().apply(removes);
			}

			let mut ops: Vec<Op> = Vec::new();

			// 1. Settings & backdrop.
			let settings = world.get::<Render3dSettings>().cloned().unwrap_or_default();
			ops.push(Op::SetBackdrop(settings.backdrop));
			ops.push(Op::SetExposure(settings.exposure));
			ops.push(Op::SetShadows(settings.shadows));
			ops.push(Op::SetPostProcess(settings.post_process));

			// 2. Camera (first active Camera3d, or sensible isometric fallback).
			let mut active_cam: Option<(leptoskit_3d::Transform, Camera3d)> = None;
			world.for_each_read::<(Entity, &Camera3d)>(|(entity, cam)| {
				if active_cam.is_none() && cam.active {
					let tf = world
						.get_component::<GlobalTransform>(entity)
						.map(GlobalTransform::to_3d_transform)
						.or_else(|| {
							world
								.get_component::<Transform3d>(entity)
								.map(Transform3d::to_3d_transform)
						})
						.unwrap_or_else(|| {
							Transform3d::from_xyz(0.0, 2.5, 6.0)
								.looking_at(Vec3::ZERO, Vec3::Y)
								.to_3d_transform()
						});
					active_cam = Some((tf, *cam));
				}
			});
			let (cam_tf, cam) = active_cam.unwrap_or_else(|| {
				(
					Transform3d::from_xyz(0.0, 2.5, 6.0)
						.looking_at(Vec3::ZERO, Vec3::Y)
						.to_3d_transform(),
					Camera3d::default(),
				)
			});
			ops.push(Op::SetCamera {
				transform: cam_tf,
				fov_y: cam.fov_y,
				near: cam.near,
				far: cam.far,
			});

			// 3. Directional key light + clustered punctual point/spot lights.
			let mut dir_light = DirectionalLight3d::default();
			world.for_each_read::<(Entity, &DirectionalLight3d)>(|(entity, dl)| {
				dir_light = *dl;
				if let Some(gtf) = world.get_component::<GlobalTransform>(entity) {
					dir_light.direction = gtf.forward().to_array();
				} else if let Some(tf) = world.get_component::<Transform3d>(entity) {
					dir_light.direction = tf.forward().to_array();
				}
			});
			ops.push(Op::SetLight(Light {
				direction: dir_light.direction,
				color: dir_light.color,
				intensity: dir_light.intensity,
				ambient: dir_light.ambient,
				shadow: 0.0,
				..Light::default()
			}));

			let mut punctual_lights: Vec<PunctualLight> = Vec::new();
			world.for_each_read::<(Entity, &PointLight3d)>(|(entity, pl)| {
				let pos = world
					.get_component::<GlobalTransform>(entity)
					.map(GlobalTransform::translation)
					.or_else(|| {
						world
							.get_component::<Transform3d>(entity)
							.map(|t| t.translation)
					})
					.unwrap_or(Vec3::ZERO);
				punctual_lights.push(PunctualLight::point(
					pos.to_array(),
					pl.color,
					pl.intensity,
					pl.range,
				));
			});
			world.for_each_read::<(Entity, &SpotLight3d)>(|(entity, sl)| {
				let (pos, fwd) = world
					.get_component::<GlobalTransform>(entity)
					.map(|g| (g.translation(), g.forward()))
					.or_else(|| {
						world
							.get_component::<Transform3d>(entity)
							.map(|t| (t.translation, t.forward()))
					})
					.unwrap_or((Vec3::ZERO, Vec3::NEG_Y));
				let mut light = PunctualLight::spot(
					pos.to_array(),
					fwd.to_array(),
					sl.color,
					sl.intensity,
					sl.range,
					sl.inner_cone,
					sl.outer_cone,
				);
				light.casts_shadow = sl.shadows;
				punctual_lights.push(light);
			});
			ops.push(Op::SetPunctualLights(punctual_lights));

			// 4. Spawn Mesh3d entities.
			let mut next_node_id = 1_u32;
			let mut mesh_draws: Vec<(Arc<Asset>, leptoskit_3d::Transform, [f32; 4])> = Vec::new();
			world.for_each_read::<(Entity, &Mesh3d)>(|(entity, mesh)| {
				if !mesh.visible {
					return;
				}

				let tf = world
					.get_component::<GlobalTransform>(entity)
					.map(GlobalTransform::to_3d_transform)
					.or_else(|| {
						world
							.get_component::<Transform3d>(entity)
							.map(Transform3d::to_3d_transform)
					})
					.unwrap_or(leptoskit_3d::Transform::IDENTITY);
				mesh_draws.push((Arc::clone(&mesh.asset), tf, mesh.tint));
			});
			// Also support legacy `(Transform, Mesh)` cubes natively in 3D PBR!
			let mut legacy_cubes: Vec<([f32; 3], [f32; 3], [u8; 4])> = Vec::new();
			world.for_each_read::<(&Transform, &Mesh)>(|(tf, mesh)| {
				legacy_cubes.push((tf.position, mesh.scale, mesh.color));
			});

			for (pos, scale, color) in legacy_cubes {
				let asset = self.cube_asset_for_color(color);
				let tf = leptoskit_3d::Transform {
					translation: pos,
					rotation: [0.0, 0.0, 0.0, 1.0],
					scale,
				};
				mesh_draws.push((asset, tf, [1.0; 4]));
			}

			// 5. Rasterize and spawn WorldUiQuad diegetic/VR panels!
			let mut ui_quads: Vec<(WorldUiQuad, leptoskit_3d::Transform)> = Vec::new();
			world.for_each_read::<(Entity, &WorldUiQuad)>(|(entity, quad)| {
				if !quad.visible {
					return;
				}

				let tf = world
					.get_component::<GlobalTransform>(entity)
					.map(GlobalTransform::to_3d_transform)
					.or_else(|| {
						world
							.get_component::<Transform3d>(entity)
							.map(Transform3d::to_3d_transform)
					})
					.unwrap_or(leptoskit_3d::Transform::IDENTITY);
				ui_quads.push((*quad, tf));
			});

			if !ui_quads.is_empty()
				&& let Some(mut store) = world.remove_resource::<WorldUiStore>()
			{
				for (quad, tf) in ui_quads {
					if let Some(panel) = store.get_mut(quad.panel) {
						let asset =
							self.rasterize_panel_asset(panel, quad.width, quad.height, quad.unlit);
						mesh_draws.push((asset, tf, [1.0; 4]));
					}
				}

				world.insert(store);
			}

			for (asset, tf, tint) in mesh_draws {
				let asset_id = self.ensure_asset(&asset);
				let node = NodeId(next_node_id);
				next_node_id += 1;
				self.active_nodes.push(node);
				ops.push(Op::Spawn {
					node,
					asset: Some(asset_id),
					parent: None,
				});
				ops.push(Op::SetTransform {
					node,
					transform: tf,
				});

				if tint != [1.0; 4] {
					ops.push(Op::SetMaterial {
						node,
						part: None,
						material: leptoskit_3d::MaterialOverride {
							color: Some(tint),
							..leptoskit_3d::MaterialOverride::default()
						},
					});
				}
			}

			self.renderer_3d.world_mut().apply(ops);
			self.renderer_3d.advance(0.0);
			let mut rgba = self
				.renderer_3d
				.render_to_rgba(width, height)
				.map_err(|err| Error::Gpu(err.to_string()))?;

			// 6. Composite 2D screen-space leptoskit HUD over the 3D PBR picture.
			if let Some(surface) = hud {
				let ov = overlay::read(surface);

				if !ov.rects.is_empty() || !ov.glyphs.is_empty() {
					let list = DrawList {
						sky: [0, 0, 0, 0],
						quads: Vec::new(),
						rects: ov.rects,
						glyphs: ov.glyphs,
					};
					let hud_scene = scene::to_scene(&list, width, height);
					let hud_rgba = self
						.canvas
						.render_to_rgba(&hud_scene, width, height, 1.0)
						.unwrap_or_else(|_| {
							let mut cpu = Vec::new();
							crate::raster::paint_into(&mut cpu, &list, width, height);
							cpu
						});
					alpha_over(&mut rgba, &hud_rgba);
				}
			}

			Ok(rgba)
		}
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
		pub fn new(app: GameApp, width: u32, height: u32) -> Self {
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
			self.input.set_messages(crate::sim::drain_posts());
			self.app.world_mut().insert(self.input.clone());
			self.app.update(dt);
			propagate_transforms(self.app.world_mut());

			let root = hud(self.app.world());
			self.hud_surface.set_owned_root(root);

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
