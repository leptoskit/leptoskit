//! 4-Cascade Cascaded Shadow Maps (CSM), local spotlight shadow atlas, and
//! 3D Clustered Forward+ GPU light culling (`RenderTier::Modern`).

use glam::Mat4;
use glam::Vec2;
use glam::Vec3;
use glam::Vec4;

use crate::casters::CasterPipelines;
use crate::casters::CasterVolume;
use crate::casters::CasterVolumes;
use crate::casters::FrameCasters;
use crate::casters::MAX_CASCADES;
use crate::casters::MAX_SHADOW_MAPS;
use crate::casters::Mark;
use crate::gpu::Gpu;
use crate::gpu::shadow_vertex_layouts;
use crate::gpu::shadow_vertex_layouts_packed;
use crate::graph::GpuTimestampProfiler;
use crate::protocol::PunctualLight;
use crate::protocol::PunctualLightKind;
use crate::protocol::ShadowConfig;
use crate::renderer::ViewParams;
use crate::sanitize::MAX_PUNCTUAL_LIGHTS;
use crate::shader::MeshShader;
use crate::shader::SurfaceKind;
use crate::upload::DEPTH_FORMAT;

/// Horizontal frustum clusters (`16 × 9 × 24 = 3,456` clusters).
pub const CLUSTER_X: u32 = 16;
/// Vertical frustum clusters.
pub const CLUSTER_Y: u32 = 9;
/// Exponential depth slices.
pub const CLUSTER_Z: u32 = 24;
/// Total 3D frustum clusters.
pub const CLUSTER_COUNT: usize = (CLUSTER_X * CLUSTER_Y * CLUSTER_Z) as usize;
/// Maximum culled punctual light indices stored per cluster.
pub const MAX_LIGHTS_PER_CLUSTER: usize = 64;
/// Maximum shadow-casting spotlights rendered into the 4×4 local shadow atlas.
pub const MAX_LOCAL_SHADOWS: usize = 16;
/// Resolution of the 4×4 local shadow atlas (`4 × 512 = 2048`).
pub const LOCAL_SHADOW_ATLAS_SIZE: u32 = 2048;
/// Resolution of one tile inside the local shadow atlas.
pub const LOCAL_SHADOW_TILE_SIZE: u32 = LOCAL_SHADOW_ATLAS_SIZE / 4;

/// Depth-only CSM & local shadow atlas vertex shader WGSL source.
#[must_use]
pub const fn csm_shader_source() -> &'static str {
	include_str!("shadow_csm.wgsl")
}

/// 3D Clustered Forward+ light culling compute shader WGSL source.
#[must_use]
pub const fn clustered_shader_source() -> &'static str {
	include_str!("clustered.wgsl")
}

/// The mesh shader with `@group(3)` bindings for 4-cascade CSM PCF/PCSS
/// shadows and 3D Clustered Forward+ punctual lights (`Point`, `Spot`,
/// `AreaRect`).
///
/// The forward variant stays free of storage buffers and depth comparison
/// arrays so `RenderTier::Compat` (WebGL2 / OpenGL ES 3.0) remains intact.
#[must_use]
pub fn forward_plus_shader_source() -> String {
	MeshShader::Clustered.source(SurfaceKind::Material)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuPunctualLight {
	pub position_range: [f32; 4],
	pub direction_kind: [f32; 4],
	pub color_intensity: [f32; 4],
	pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct LightingHeader {
	pub to_light: [[f32; 4]; 4],
	/// Each cascade's scale, then its offset: `Cascade` in the shader.
	pub cascades: [[[f32; 4]; 2]; MAX_CASCADES],
	pub cascade_splits: [f32; 4],
	pub shadow_params: [f32; 4],
	pub shadow_extra: [f32; 4],
	pub cluster_params: [f32; 4],
	pub cluster_params2: [f32; 4],
	pub local_shadow_vp: [[[f32; 4]; 4]; MAX_LOCAL_SHADOWS],
	pub local_shadow_rect: [[f32; 4]; MAX_LOCAL_SHADOWS],
}

impl Default for LightingHeader {
	fn default() -> Self {
		let identity = Mat4::IDENTITY.to_cols_array_2d();
		Self {
			to_light: identity,
			cascades: [[[0.0; 4]; 2]; MAX_CASCADES],
			cascade_splits: [15.0, 30.0, 60.0, 120.0],
			shadow_params: [0.0; 4],
			shadow_extra: [4.0, 1.0 / 1024.0, 0.0, 0.0],
			cluster_params: [0.1, 100.0, 1.0, 1.0],
			cluster_params2: [1.0, 0.0, 0.0, 0.0],
			local_shadow_vp: [identity; MAX_LOCAL_SHADOWS],
			local_shadow_rect: [[0.0, 0.0, 0.25, 0.25]; MAX_LOCAL_SHADOWS],
		}
	}
}

impl LightingHeader {
	/// Says where the sun's maps lie, and how to read them.
	fn set_cascades(&mut self, cascades: &CsmCascades, config: &ShadowConfig) {
		self.to_light = cascades.to_light.to_cols_array_2d();
		self.cascade_splits = cascades.splits;
		self.shadow_params = [
			f32::from(u8::from(config.enabled)),
			config.depth_bias,
			config.normal_bias,
			config.pcf_radius,
		];

		// Undoes the light's axes, so that a scale and an offset are left.
		let from_light = cascades.to_light.transpose();
		let to_uv = Mat4::from_translation(Vec3::new(0.5, 0.5, 0.0))
			* Mat4::from_scale(Vec3::new(0.5, -0.5, 1.0));

		for (index, cascade) in self.cascades[..cascades.count].iter_mut().enumerate() {
			let map = to_uv * cascades.matrices[index] * from_light;
			let scale = Vec3::new(map.x_axis.x, map.y_axis.y, map.z_axis.z);
			*cascade = [
				scale.extend(cascades.texels[index]).to_array(),
				map.w_axis
					.truncate()
					.extend(look_distance(config))
					.to_array(),
			];
		}
	}
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct CullUniforms {
	view: [[f32; 4]; 4],
	inv_projection: [[f32; 4]; 4],
	params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowPassUniform {
	light_view_projection: [[f32; 4]; 4],
	/// The least depth a vertex may have. See `shadow_csm.wgsl`.
	least_depth: [f32; 4],
	/// What thins out the shadow of hair. See `shadow_csm.wgsl`.
	pattern: [f32; 4],
}

/// Result of computing directional Cascaded Shadow Map splits & texel-snapped matrices.
#[derive(Clone, Copy, Debug)]
pub struct CsmCascades {
	/// Light-space view-projection matrix per cascade (`0..4`).
	pub matrices: [Mat4; 4],
	/// View-space far split distance per cascade (`0..4`).
	pub splits: [f32; 4],
	/// How wide one texel of each cascade is, in metres (`0..4`).
	pub texels: [f32; 4],
	/// From the world to the light's own axes, which every cascade shares: `+z`
	/// toward the light.
	pub to_light: Mat4,
	/// Active cascade count (`1..=4`).
	pub count: usize,
}

impl CsmCascades {
	/// Whether something between these `corners` may be shaded by the map `index`,
	/// because the maps for its distance, from `nearest` on, don't reach it: see
	/// `covering` in `shader/shadows_cascaded.wgsl`.
	fn falls_back(
		&self,
		nearest: usize,
		index: usize,
		corners: &(impl Iterator<Item = Vec3> + Clone),
		config: &ShadowConfig,
	) -> bool {
		let covers = |map: usize| {
			let matrix = &self.matrices[map];
			let border = COVER_BORDER * self.texels[map] + config.normal_bias.abs();
			let [x, y, z] = [0, 1, 2].map(|row| 1.0 - border * matrix.row(row).truncate().length());
			corners.clone().all(|corner| {
				let at = matrix.transform_point3(corner);
				at.x.abs() <= x && at.y.abs() <= y && at.z <= z
			})
		};
		let next = nearest + 1;
		let is_last = index == self.count - 1;
		!covers(nearest) && (index == next || is_last && !covers(next))
	}
}

impl Default for CsmCascades {
	fn default() -> Self {
		Self {
			matrices: [Mat4::IDENTITY; 4],
			splits: [0.0; 4],
			texels: [0.0; 4],
			to_light: Mat4::IDENTITY,
			count: 0,
		}
	}
}

/// How far toward the light a cascade keeps true depths, in metres beyond the
/// sphere it covers: as far as a 20 m tree throws its shadow at 5°. How soft a
/// shadow is follows from them. Casters farther off still count: they are drawn
/// at the cascade's near plane.
///
/// Depths are 32-bit floats, so over 500 m they are still true to 0.03 mm.
const CASTER_DEPTH: f32 = 220.0;

/// How far the grid of the sun's shadow maps is turned around the light, in
/// radians.
///
/// Most shadows have level and upright edges. One that ran nearly along the rows of
/// the grid would cross them in long steps, which no filter hides. The slope is the
/// golden ratio's, which is the furthest from every ratio of small numbers, so
/// that the steps such an edge does make are short and never line up.
const GRID_TURN: f32 = 0.553_574_4;

/// The share of each cascade, at its far end, that eases into the next one, and
/// of the last that eases into light: `CASCADE_BLEND` in
/// `shader/shadows_cascaded.wgsl`.
const CASCADE_BLEND: f32 = 0.1;

/// How many of a map's texels a blur has to cover to be read there:
/// `COARSE_BLUR` in `shader/shadows_cascaded.wgsl`.
const COARSE_BLUR: f32 = 2.5;

/// How far from a point the shader looks for what blurs over it, and no less
/// than the filter reads for the smallest blurs, in texels.
const SEARCH_REACH: f32 = 4.0;

/// How far inside a map's edge a place has to lie to be read there, in texels, and a
/// little more: `is_covered` in `shader/shadows_cascaded.wgsl`.
const COVER_BORDER: f32 = 6.0;

/// How much a shadow softens for each metre from what casts it: the tangent of
/// half the sun's width.
fn sun_tangent(config: &ShadowConfig) -> f32 {
	(config.sun_width.to_radians() * 0.5).tan()
}

/// How far from a point each of the four looks lies that soften the edges of a
/// sun without a width, in texels. With the sampler's blend, the four spread as
/// far as a disc of `pcf_radius` does.
fn look_distance(config: &ShadowConfig) -> f32 {
	if config.sun_width > 0.0 {
		return 0.0;
	}

	// Along an axis, a disc varies by r²/4, four looks by d²/2, and the blend
	// over a texel by 1/12.
	(config.pcf_radius.powi(2) / 2.0 - 1.0 / 6.0)
		.max(0.0)
		.sqrt()
}

/// Where the corners of a view are, between two distances ahead of it, in the
/// order [`CasterVolume::sun_on_slice`] takes them.
fn slice_corners(inv_view: &Mat4, projection: &Mat4, start: f32, end: f32) -> [Vec3; 8] {
	std::array::from_fn(|index| {
		let ahead = if index < 4 { start } else { end };
		let [x, y] = [0, 1].map(|axis| {
			// Off-centre views, such as an eye of a headset, lean to a side.
			let side = if index & (1 << axis) == 0 { -1.0 } else { 1.0 };
			let scale = projection.col(axis)[axis];
			let scale = scale.signum() * scale.abs().max(1.0e-4);
			(side + projection.z_axis[axis]) / scale * ahead
		});
		inv_view.transform_point3(Vec3::new(x, y, -ahead))
	})
}

/// The corners of what is left of a slice where the view's near end cuts through it,
/// as the surface of water does through what it reflects. Below there is nothing to
/// see.
fn seen_part(view: &ViewParams, slice: &[Vec3; 8]) -> impl Iterator<Item = Vec3> + Clone {
	let slice = *slice;
	let near_end = (view.projection * view.view).row(2);
	let past = slice.map(|corner| near_end.dot(corner.extend(1.0)));
	let whole = (0..8).filter(move |corner| past[*corner] >= 0.0);
	let edges = (0..8).flat_map(|corner| [1, 2, 4].map(|bit| (corner, corner | bit)));
	let cuts = edges
		.filter(move |(from, to)| (past[*from] < 0.0) != (past[*to] < 0.0))
		.map(move |(from, to)| slice[from].lerp(slice[to], past[from] / (past[from] - past[to])));
	whole.map(move |corner| slice[corner]).chain(cuts)
}

/// Computes Practical Split Scheme cascade depths and texel-snapped orthographic
/// light-space view-projection matrices for a right-handed `[0, 1]` Z projection.
///
/// Each cascade covers the smallest sphere, centred on the view's axis, around
/// the view up to the cascade's far end. A sphere looks the same however the view
/// turns, so the texels keep their size, and they are snapped to a grid that is
/// fixed in the world. Shadows then hold still while the camera moves.
///
/// Each covers what the ones before it do as well, since wide soft edges are read
/// from a coarser map than the one for their distance.
#[must_use]
pub fn compute_csm_cascades(
	view: Mat4,
	projection: Mat4,
	near: f32,
	far: f32,
	light_toward: Vec3,
	config: &ShadowConfig,
) -> CsmCascades {
	let count = usize::from(config.cascades.clamp(1, 4));
	let near = near.max(0.01);
	let max_dist = config.max_distance.clamp(near * 2.0, far.max(near * 2.0));
	let lambda = config.split_lambda.clamp(0.0, 1.0);
	let res = config.resolution.max(64) as f32;
	let mut cascades = CsmCascades {
		splits: [max_dist; 4],
		count,
		..CsmCascades::default()
	};

	for (i, split) in cascades.splits.iter_mut().take(count).enumerate() {
		let share = (i + 1) as f32 / count as f32;
		let [even, by_ratio] = ShadowConfig::splits(near, max_dist, share);
		*split = by_ratio * lambda + even * (1.0 - lambda);
	}

	let inv_view = view.inverse();
	let half_width = 1.0 / projection.x_axis.x.abs().max(1.0e-4);
	let half_height = 1.0 / projection.y_axis.y.abs().max(1.0e-4);
	// How far a corner of the view is from its axis, for each metre ahead.
	let spread = half_width.hypot(half_height);
	let light_dir = (-light_toward).normalize_or(Vec3::NEG_Y);
	let up = if light_dir.y.abs() < 0.98 {
		Vec3::Y
	} else {
		Vec3::Z
	};

	// The light's axes, from the world's origin: a grid that never moves.
	let to_light = Mat4::from_rotation_z(GRID_TURN) * look_to_rh(Vec3::ZERO, light_dir, up);
	cascades.to_light = to_light;

	for i in 0..count {
		let end = cascades.splits[i];
		// As far from the view's near corners as from its far ones, or at the far
		// end, where that would lie beyond it.
		let ahead = (f32::midpoint(near, end) * (1.0 + spread * spread)).min(end);
		let radius = (end - ahead).hypot(end * spread);
		// Rounded, so that rounding errors never change a texel's size.
		let radius = ((radius * 16.0).ceil() / 16.0).max(0.5);
		let texel = radius * 2.0 / res;

		let center = to_light.transform_point3(inv_view.transform_point3(Vec3::NEG_Z * ahead));
		let x = (center.x / texel).round() * texel;
		let y = (center.y / texel).round() * texel;
		// Right-handed view space looks down -Z.
		let depth = -center.z;

		let ortho = glam::camera::rh::proj::directx::orthographic(
			x - radius,
			x + radius,
			y - radius,
			y + radius,
			depth - radius - CASTER_DEPTH,
			depth + radius,
		);
		cascades.matrices[i] = ortho * to_light;
		cascades.texels[i] = texel;
	}

	cascades
}

fn look_to_rh(eye: Vec3, dir: Vec3, up: Vec3) -> Mat4 {
	let f = dir.normalize_or(Vec3::NEG_Z);
	let s = f.cross(up).normalize_or(Vec3::X);
	let u = s.cross(f);
	Mat4::from_cols(
		Vec4::new(s.x, u.x, -f.x, 0.0),
		Vec4::new(s.y, u.y, -f.y, 0.0),
		Vec4::new(s.z, u.z, -f.z, 0.0),
		Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
	)
}

/// Computes a perspective light-space view-projection matrix for a shadow-casting spotlight.
#[must_use]
pub fn compute_spot_shadow_matrix(light: &PunctualLight) -> Mat4 {
	let pos = Vec3::from(light.position);
	let dir = Vec3::from(light.direction).normalize_or(Vec3::NEG_Y);
	let up = if dir.y.abs() < 0.98 { Vec3::Y } else { Vec3::Z };

	let fov = match light.kind {
		PunctualLightKind::Spot { outer_cone, .. } => (outer_cone * 2.0).clamp(0.1, 2.9),
		_ => std::f32::consts::FRAC_PI_2,
	};

	let far = light.range.max(0.2);
	let near = (far * 0.005).clamp(0.05, 0.5);
	let view = look_to_rh(pos, dir, up);
	let proj = glam::camera::rh::proj::directx::perspective(fov, 1.0, near, far);

	proj * view
}

/// Extracts `(near, far)` planes from a right-handed `[0, 1]` projection matrix.
#[must_use]
pub(crate) fn extract_near_far(projection: Mat4) -> (f32, f32) {
	let c = projection.z_axis.z;
	let d = projection.w_axis.z;

	if c.abs() > 1.0e-5 && (c + 1.0).abs() > 1.0e-5 && d.abs() > 1.0e-5 {
		let near = (-d / c).abs().clamp(0.01, 100.0);
		let far = (-d / (c + 1.0)).abs().clamp(near * 2.0, 10_000.0);
		(near, far)
	} else {
		(0.1, 100.0)
	}
}

/// The shadow maps of one frame: where each looks, and so what can cast into
/// it. Made before anything is drawn, because casters are gathered by it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShadowPlan {
	/// The sun's cascades.
	cascades: CsmCascades,
	/// The spot lights with a tile of the atlas, in tile order: which light,
	/// and its tile's matrix.
	spots: Vec<(usize, Mat4)>,
	/// What can cast into each map: the cascades, then the tiles.
	pub volumes: CasterVolumes,
}

impl ShadowPlan {
	/// Plans the maps `config` asks for, around the first of `views`. With shadows
	/// off there are none.
	///
	/// A cascade is only drawn with what can shade the parts of it that the views
	/// see: the camera's, and a reflection's or the other eye's.
	pub fn update(
		&mut self,
		views: &[ViewParams],
		light_toward: Vec3,
		punctual_lights: &[PunctualLight],
		config: &ShadowConfig,
	) {
		self.cascades = CsmCascades::default();
		self.spots.clear();
		self.volumes.clear();

		if !config.enabled {
			return;
		}

		let main = &views[0];
		let (near, far) = extract_near_far(main.projection);
		self.cascades =
			compute_csm_cascades(main.view, main.projection, near, far, light_toward, config);
		self.volumes
			.set_cascade_texels(self.cascades.count, self.cascades.texels);
		self.spots.extend(
			punctual_lights
				.iter()
				.take(MAX_PUNCTUAL_LIGHTS)
				.enumerate()
				.filter(|(_, light)| {
					light.casts_shadow && matches!(light.kind, PunctualLightKind::Spot { .. })
				})
				.take(MAX_LOCAL_SHADOWS)
				.map(|(index, light)| (index, compute_spot_shadow_matrix(light))),
		);

		for index in 0..self.cascades.count {
			self.volumes.add_map();

			for (number, view) in views.iter().enumerate() {
				self.add_casters(index, view, number == 0, near, light_toward, config);
			}
		}

		for (_, matrix) in &self.spots {
			self.volumes.push(CasterVolume::spot(matrix));
		}
	}

	/// Lets the last map, the cascade `index`, be drawn with what can shade the
	/// parts of it that `view` sees. The maps lie around the `main` view, which
	/// begins `near` metres ahead.
	fn add_casters(
		&mut self,
		index: usize,
		view: &ViewParams,
		is_main: bool,
		near: f32,
		light_toward: Vec3,
		config: &ShadowConfig,
	) {
		let cascades = &self.cascades;
		let last = cascades.count - 1;
		let texel = cascades.texels[index];
		let tangent = sun_tangent(config);
		// The widest that anything can blur, in metres.
		let size = config.resolution as f32 * cascades.texels[last];
		let widest = tangent * (CASTER_DEPTH + size);
		// What blurs more than this is read from the next map.
		let blur = if index == last {
			widest
		} else {
			widest.min(COARSE_BLUR * cascades.texels[index + 1])
		};
		let margin =
			blur + config.normal_bias.abs() + (look_distance(config) + SEARCH_REACH) * texel;

		let inv_view = view.view.inverse();
		let between = |start, end| slice_corners(&inv_view, &view.projection, start, end);
		// The end of each cascade fades into the start of the next.
		let start_of = |index: usize| match index.checked_sub(1) {
			Some(before) => cascades.splits[before] * (1.0 - CASCADE_BLEND),
			None => near,
		};
		let slice_of = |index| between(start_of(index), cascades.splits[index]);
		let shades =
			|corners: &[Vec3; 8]| CasterVolume::sun_on_slice(corners, light_toward, margin);
		self.volumes.widen(shades(&slice_of(index)));

		// Another view reads a coarser map where the one for a distance doesn't reach.
		let elsewhere = if is_main { 0 } else { index };
		let fallen_back = (0..elsewhere)
			.map(|nearer| (nearer, slice_of(nearer)))
			.filter(|(nearer, slice)| {
				cascades.falls_back(*nearer, index, &seen_part(view, slice), config)
			});

		for (_, slice) in fallen_back {
			self.volumes.widen(shades(&slice));
		}

		// What shades the nearer slices from far enough off to be looked for here:
		// from where it blurs by a texel.
		if index > 0 && tangent > 0.0 {
			let nearer = between(near, start_of(index));
			let lowest = nearer
				.iter()
				.map(|corner| corner.dot(light_toward))
				.fold(f32::INFINITY, f32::min);
			self.volumes.widen(
				CasterVolume::sun_on_slice(&nearer, light_toward, widest)
					.beyond(light_toward, lowest + texel / tangent),
			);
		}
	}

	/// How many maps there are.
	pub fn maps(&self) -> usize {
		self.cascades.count + self.spots.len()
	}
}

/// The pipelines that draw shadow maps.
struct ShadowPipelines {
	/// For the sun, which casters may be nearer to than the map begins.
	sun: CasterPipelines,
	/// For lamps. What is nearer to one than its map begins, such as its own
	/// shade, casts nothing.
	spot: CasterPipelines,
}

impl ShadowPipelines {
	fn new(
		device: &wgpu::Device,
		pass_layout: &wgpu::BindGroupLayout,
		morph_layout: &wgpu::BindGroupLayout,
		material_layout: &wgpu::BindGroupLayout,
	) -> Self {
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d csm shader"),
			source: wgpu::ShaderSource::Wgsl(csm_shader_source().into()),
		});
		// Solid casters bind no material.
		let [solid, cutout] = [None, Some(material_layout)].map(|material| {
			device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d csm pipeline layout"),
				bind_group_layouts: &[Some(pass_layout), Some(morph_layout), material],
				immediate_size: 0,
			})
		});
		let set = |unclipped: bool| {
			let pipeline = |layout, entry, fragment, skinned, packed, cull_mode| {
				caster_pipeline(
					device, &shader, layout, entry, fragment, skinned, packed, unclipped, cull_mode,
				)
			};
			let cull_modes = [None, Some(wgpu::Face::Back), Some(wgpu::Face::Front)];
			CasterPipelines {
				solid: cull_modes.map(|cull| {
					[
						pipeline(&solid, "vs_shadow_static", None, false, true, cull),
						pipeline(&solid, "vs_shadow_skinned", None, true, true, cull),
						pipeline(&solid, "vs_shadow_static", None, false, false, cull),
					]
				}),
				cutout: [
					pipeline(
						&cutout,
						"vs_cutout_static",
						Some("fs_cutout"),
						false,
						false,
						None,
					),
					pipeline(
						&cutout,
						"vs_cutout_skinned",
						Some("fs_cutout"),
						true,
						false,
						None,
					),
				],
			}
		};
		let spot = set(false);
		let sun = if clamps_depth(device) {
			set(true)
		} else {
			spot.clone()
		};

		Self { sun, spot }
	}
}

/// One shadow map, by all that decides what is in it. Where two are equal, the later
/// one need not be drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DrawnMap {
	casters: Mark,
	from: ShadowPassUniform,
}

/// What the lighting's buffers and maps hold, so that a frame only makes again what
/// would differ. They are written nowhere else, and whatever is recorded is always
/// submitted.
#[derive(Default)]
struct Held {
	header: Option<LightingHeader>,
	/// What the clusters were culled by, and the lights in them.
	cull: Option<CullUniforms>,
	lights: Vec<GpuPunctualLight>,
	/// The sun's maps.
	cascades: [Option<DrawnMap>; MAX_CASCADES],
	/// Static-only cascade keys seen on the previous frame; only cascades whose
	/// static casters stay stable across consecutive frames promote to the static
	/// cache, avoiding extra blit/reload work during continuous camera panning.
	last_static_cascades: [Option<DrawnMap>; MAX_CASCADES],
	/// Consecutive frames each cascade's static key has remained unchanged.
	static_stable: [u8; MAX_CASCADES],
	/// Cached static-only sun cascade layers when dynamic casters also draw.
	static_cascades: [Option<DrawnMap>; MAX_CASCADES],
	/// The lamps' tiles, which are drawn all at once.
	atlas: Vec<DrawnMap>,
}

/// Lazily allocated shadow depth array holding static-only cascades so dynamic
/// characters can composite on top via texture copy + `LoadOp::Load` without
/// re-rasterizing millions of static triangles.
struct CsmStaticCache {
	texture: wgpu::Texture,
	layer_views: [wgpu::TextureView; MAX_CASCADES],
}

/// Persistent GPU state for 4-cascade CSM, local spotlight shadow atlas, and
/// 3D Clustered Forward+ light culling.
pub(crate) struct ModernLightingState {
	pub group3_layout: wgpu::BindGroupLayout,
	cull_bgl: wgpu::BindGroupLayout,
	cull_pipeline: wgpu::ComputePipeline,
	shadow_pass_bgl: wgpu::BindGroupLayout,
	/// None in a scene that has not asked for shadow maps.
	shadow_pipelines: Option<ShadowPipelines>,
	cull_uniforms_buf: wgpu::Buffer,
	header_buf: wgpu::Buffer,
	lights_buf: wgpu::Buffer,
	cluster_counts_buf: wgpu::Buffer,
	light_indices_buf: wgpu::Buffer,
	shadow_pass_buf: wgpu::Buffer,
	shadow_pass_stride: u64,
	shadow_pass_staging: Vec<u8>,
	cached_shadow_pass_bg: Option<(wgpu::TextureView, wgpu::BindGroup)>,
	csm_resolution: u32,
	csm_texture: wgpu::Texture,
	csm_array_view: wgpu::TextureView,
	csm_layer_views: [wgpu::TextureView; 4],
	csm_static: Option<CsmStaticCache>,
	_local_atlas_texture: wgpu::Texture,
	local_atlas_view: wgpu::TextureView,
	shadow_cmp_sampler: wgpu::Sampler,
	/// Reads the sun's maps as they are, to find what casts a shadow.
	shadow_depth_sampler: wgpu::Sampler,
	group3_bg: wgpu::BindGroup,
	cached_group3_contacts: [Option<(wgpu::TextureView, wgpu::BindGroup)>; 2],
	contact: ContactMap,
	cull_bg: wgpu::BindGroup,
	packed_lights: Vec<GpuPunctualLight>,
	held: Held,
	/// How many shadow maps the last frame drew.
	maps_drawn: u32,
}

/// What [`ContactMap::found`] holds in each texel.
pub(crate) const CONTACT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How much light what is close to each surface keeps from it, for the meshes to
/// read. `shader/contact_map.wgsl` says what is in there.
#[derive(Clone, Debug)]
pub(crate) struct ContactMap {
	pub found: wgpu::TextureView,
	pub uniform: wgpu::Buffer,
}

impl ContactMap {
	/// What `Contact` takes up in `shader/contact_map.wgsl`.
	pub const UNIFORM_BYTES: u64 = 176;

	/// What stands in while there are no contact shadows. Nothing reads it.
	fn unread(device: &wgpu::Device) -> Self {
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d no contact shadows"),
			size: wgpu::Extent3d::default(),
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: CONTACT_FORMAT,
			usage: wgpu::TextureUsages::TEXTURE_BINDING,
			view_formats: &[],
		});

		Self {
			found: texture.create_view(&wgpu::TextureViewDescriptor::default()),
			uniform: device.create_buffer(&wgpu::BufferDescriptor {
				label: Some("leptoskit_3d no contact shadows"),
				size: Self::UNIFORM_BYTES,
				usage: wgpu::BufferUsages::UNIFORM,
				mapped_at_creation: false,
			}),
		}
	}
}

impl ModernLightingState {
	/// Builds the Modern Forward+ lighting pipelines on `gpu`, and with
	/// `shadow_maps` the ones that draw those.
	#[must_use]
	#[allow(clippy::too_many_lines)]
	pub fn new(
		gpu: &Gpu,
		morph_layout: &wgpu::BindGroupLayout,
		material_layout: &wgpu::BindGroupLayout,
		shadow_maps: bool,
	) -> Option<Self> {
		let caps = gpu.capabilities();

		if !caps.is_modern() || !caps.supports_compute || !caps.supports_storage_in_fragment {
			return None;
		}

		let device = gpu.device();

		let group3_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d forward+ group3 bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::FRAGMENT, false),
				storage_entry(1, wgpu::ShaderStages::FRAGMENT, true),
				storage_entry(2, wgpu::ShaderStages::FRAGMENT, true),
				storage_entry(3, wgpu::ShaderStages::FRAGMENT, true),
				wgpu::BindGroupLayoutEntry {
					binding: 4,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Depth,
						view_dimension: wgpu::TextureViewDimension::D2Array,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 5,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 6,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Depth,
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 7,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
					count: None,
				},
				crate::gpu::texture_entry(
					8,
					wgpu::ShaderStages::FRAGMENT,
					wgpu::TextureSampleType::Float { filterable: false },
					wgpu::TextureViewDimension::D2,
				),
				uniform_entry(9, wgpu::ShaderStages::FRAGMENT, false),
			],
		});

		let cull_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d cluster cull bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::COMPUTE, false),
				storage_entry(1, wgpu::ShaderStages::COMPUTE, true),
				storage_entry(2, wgpu::ShaderStages::COMPUTE, false),
				storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
			],
		});
		let cull_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d clustered compute"),
			source: wgpu::ShaderSource::Wgsl(clustered_shader_source().into()),
		});
		let cull_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d cluster cull layout"),
			bind_group_layouts: &[Some(&cull_bgl)],
			immediate_size: 0,
		});
		let cull_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d cluster cull"),
			layout: Some(&cull_layout),
			module: &cull_shader,
			entry_point: Some("cs_cull_clusters"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});

		let shadow_pass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d csm pass bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, true),
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::VERTEX,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
			],
		});
		let shadow_pipelines = shadow_maps
			.then(|| ShadowPipelines::new(device, &shadow_pass_bgl, morph_layout, material_layout));

		let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(256));
		let shadow_pass_stride = (size_of::<ShadowPassUniform>() as u64).next_multiple_of(align);
		let shadow_pass_slots = MAX_SHADOW_MAPS as u64;

		let cull_uniforms_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cull uniforms"),
			size: size_of::<CullUniforms>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let header_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d lighting header"),
			size: size_of::<LightingHeader>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d punctual lights"),
			size: (MAX_PUNCTUAL_LIGHTS * size_of::<GpuPunctualLight>()) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let cluster_counts_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cluster counts"),
			size: (CLUSTER_COUNT * 4) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let light_indices_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cluster light indices"),
			size: (CLUSTER_COUNT * MAX_LIGHTS_PER_CLUSTER * 4) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let shadow_pass_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d shadow pass uniforms"),
			size: shadow_pass_stride * shadow_pass_slots,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});

		let csm_resolution = 1024;
		let (csm_texture, csm_array_view, csm_layer_views) =
			create_csm_texture(device, csm_resolution);
		let local_atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d local shadow atlas"),
			size: wgpu::Extent3d {
				width: LOCAL_SHADOW_ATLAS_SIZE,
				height: LOCAL_SHADOW_ATLAS_SIZE,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: DEPTH_FORMAT,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
			view_formats: &[],
		});
		let local_atlas_view =
			local_atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());

		let shadow_cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d shadow cmp sampler"),
			address_mode_u: wgpu::AddressMode::ClampToEdge,
			address_mode_v: wgpu::AddressMode::ClampToEdge,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			compare: Some(wgpu::CompareFunction::LessEqual),
			..wgpu::SamplerDescriptor::default()
		});

		let shadow_depth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d shadow depth sampler"),
			..wgpu::SamplerDescriptor::default()
		});

		let contact = ContactMap::unread(device);
		let group3_bg = create_group3_bg(
			device,
			&group3_layout,
			&header_buf,
			&lights_buf,
			&cluster_counts_buf,
			&light_indices_buf,
			&csm_array_view,
			[&shadow_cmp_sampler, &shadow_depth_sampler],
			&local_atlas_view,
			&contact,
		);
		let cull_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d cluster cull bg"),
			layout: &cull_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: cull_uniforms_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: lights_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: cluster_counts_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: light_indices_buf.as_entire_binding(),
				},
			],
		});

		Some(Self {
			group3_layout,
			cull_bgl,
			cull_pipeline,
			shadow_pass_bgl,
			shadow_pipelines,
			cull_uniforms_buf,
			header_buf,
			lights_buf,
			cluster_counts_buf,
			light_indices_buf,
			shadow_pass_buf,
			shadow_pass_stride,
			shadow_pass_staging: vec![0_u8; MAX_SHADOW_MAPS * shadow_pass_stride as usize],
			cached_shadow_pass_bg: None,
			csm_resolution,
			csm_texture,
			csm_array_view,
			csm_layer_views,
			csm_static: None,
			_local_atlas_texture: local_atlas_texture,
			local_atlas_view,
			shadow_cmp_sampler,
			shadow_depth_sampler,
			group3_bg,
			cached_group3_contacts: [None, None],
			contact,
			cull_bg,
			packed_lights: Vec::new(),
			held: Held::default(),
			maps_drawn: 0,
		})
	}

	/// Whether it can draw shadow maps.
	pub fn draws_shadow_maps(&self) -> bool {
		self.shadow_pipelines.is_some()
	}

	/// Resizes the CSM texture array if `config.resolution` changed.
	fn ensure_csm_resolution(&mut self, device: &wgpu::Device, resolution: u32) {
		if resolution == self.csm_resolution {
			return;
		}

		let (tex, array_view, layer_views) = create_csm_texture(device, resolution);
		self.csm_resolution = resolution;
		self.csm_texture = tex;
		self.csm_array_view = array_view;
		self.csm_layer_views = layer_views;
		self.csm_static = None;
		self.held.cascades = [None; MAX_CASCADES];
		self.held.last_static_cascades = [None; MAX_CASCADES];
		self.held.static_stable = [0; MAX_CASCADES];
		self.held.static_cascades = [None; MAX_CASCADES];
		self.cached_group3_contacts = [None, None];
		self.bind_group3(device);
	}

	/// Has the meshes read this frame's contact shadows, or none.
	pub fn read_contacts(&mut self, device: &wgpu::Device, contact: Option<ContactMap>) {
		let Some(contact) = contact else {
			self.contact = ContactMap::unread(device);
			self.cached_group3_contacts = [None, None];
			self.bind_group3(device);
			return;
		};

		if let Some(idx) = self.cached_group3_contacts.iter().position(|entry| {
			entry
				.as_ref()
				.is_some_and(|(view, _)| *view == contact.found)
		}) {
			self.contact = contact;
			self.group3_bg = self.cached_group3_contacts[idx]
				.as_ref()
				.expect("matched")
				.1
				.clone();
			return;
		}

		self.contact = contact;
		self.bind_group3(device);
		self.cached_group3_contacts.swap(0, 1);
		self.cached_group3_contacts[0] = Some((self.contact.found.clone(), self.group3_bg.clone()));
	}

	fn bind_group3(&mut self, device: &wgpu::Device) {
		self.group3_bg = create_group3_bg(
			device,
			&self.group3_layout,
			&self.header_buf,
			&self.lights_buf,
			&self.cluster_counts_buf,
			&self.light_indices_buf,
			&self.csm_array_view,
			[&self.shadow_cmp_sampler, &self.shadow_depth_sampler],
			&self.local_atlas_view,
			&self.contact,
		);
	}

	/// How many shadow maps the last frame drew. The others still held what they
	/// should.
	pub fn maps_drawn(&self) -> u32 {
		self.maps_drawn
	}

	/// Updates lighting uniforms, dispatches 3D Clustered Forward+ light culling,
	/// and records CSM + local spotlight shadow passes. What the last frame has left
	/// as it should be stays.
	#[allow(clippy::too_many_arguments)]
	pub fn prepare_and_record<'a>(
		&'a mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		view: Mat4,
		projection: Mat4,
		viewport: [f32; 4],
		punctual_lights: &[PunctualLight],
		shadow_config: &ShadowConfig,
		plan: &ShadowPlan,
		data_view: &wgpu::TextureView,
		casters: FrameCasters<'_>,
		phase: f32,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) -> &'a wgpu::BindGroup {
		let device = gpu.device();
		let queue = gpu.queue();

		if shadow_config.enabled {
			self.ensure_csm_resolution(device, shadow_config.resolution);
		}

		let (near, far) = extract_near_far(projection);
		let header =
			self.pack_lights_and_header(plan, near, far, viewport, punctual_lights, shadow_config);

		if casters.anew {
			self.held = Held::default();
		}

		if self.held.header != Some(header) {
			queue.write_buffer(&self.header_buf, 0, bytemuck::bytes_of(&header));
			self.held.header = Some(header);
		}

		let cull_uniforms = CullUniforms {
			view: view.to_cols_array_2d(),
			inv_projection: projection.inverse().to_cols_array_2d(),
			params: [near, far, self.packed_lights.len() as f32, 0.0],
		};
		let is_culled =
			self.held.cull == Some(cull_uniforms) && self.held.lights == self.packed_lights;

		if !self.packed_lights.is_empty() && !is_culled {
			self.held.cull = Some(cull_uniforms);
			self.held.lights.clone_from(&self.packed_lights);
			queue.write_buffer(
				&self.lights_buf,
				0,
				bytemuck::cast_slice(&self.packed_lights),
			);
			queue.write_buffer(
				&self.cull_uniforms_buf,
				0,
				bytemuck::bytes_of(&cull_uniforms),
			);
			let ts = profiler
				.as_deref_mut()
				.and_then(|p| p.compute_pass_timestamps("clustered_light_cull"));
			let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
				label: Some("leptoskit_3d clustered light cull"),
				timestamp_writes: ts,
			});
			cpass.set_pipeline(&self.cull_pipeline);
			cpass.set_bind_group(0, &self.cull_bg, &[]);
			cpass.dispatch_workgroups(
				CLUSTER_X.div_ceil(4),
				CLUSTER_Y.div_ceil(4),
				CLUSTER_Z.div_ceil(4),
			);
		}

		self.maps_drawn = 0;

		if shadow_config.enabled {
			self.record_shadow_passes(
				device, queue, encoder, plan, data_view, casters, phase, profiler,
			);
		}

		let _ = &self.csm_texture;
		let _ = &self.cull_bgl;
		&self.group3_bg
	}

	fn pack_lights_and_header(
		&mut self,
		plan: &ShadowPlan,
		near: f32,
		far: f32,
		viewport: [f32; 4],
		punctual_lights: &[PunctualLight],
		shadow_config: &ShadowConfig,
	) -> LightingHeader {
		self.packed_lights.clear();
		let mut header = LightingHeader::default();
		let cascades = &plan.cascades;

		header.set_cascades(cascades, shadow_config);

		for (slot, (_, matrix)) in plan.spots.iter().enumerate() {
			header.local_shadow_vp[slot] = matrix.to_cols_array_2d();
			// The first row holds 1 / tan(half the cone's angle), so this is how
			// wide a texel is, one metre from the lamp.
			let texel =
				2.0 / matrix.row(0).truncate().length().max(1.0e-4) / LOCAL_SHADOW_TILE_SIZE as f32;
			header.local_shadow_rect[slot] = [
				(slot % 4) as f32 * 0.25,
				(slot / 4) as f32 * 0.25,
				0.25,
				texel,
			];
		}

		for (index, light) in punctual_lights.iter().take(MAX_PUNCTUAL_LIGHTS).enumerate() {
			let shadow_slot = plan
				.spots
				.iter()
				.position(|(light, _)| *light == index)
				.map_or(-1.0, |slot| slot as f32);

			let (kind_id, extra0, extra1) = match light.kind {
				PunctualLightKind::Point => (0.0, 0.0, 0.0),
				PunctualLightKind::Spot {
					inner_cone,
					outer_cone,
				} => (1.0, inner_cone.cos(), outer_cone.cos()),
				PunctualLightKind::AreaRect { width, height } => (2.0, width * 0.5, height * 0.5),
			};

			let dir = Vec3::from(light.direction).normalize_or(Vec3::NEG_Y);
			self.packed_lights.push(GpuPunctualLight {
				position_range: [
					light.position[0],
					light.position[1],
					light.position[2],
					light.range,
				],
				direction_kind: [dir.x, dir.y, dir.z, kind_id],
				color_intensity: [
					light.color[0],
					light.color[1],
					light.color[2],
					light.intensity,
				],
				extra: [extra0, extra1, shadow_slot, 0.0],
			});
		}

		header.shadow_extra = [
			cascades.count as f32,
			1.0 / self.csm_resolution as f32,
			sun_tangent(shadow_config),
			self.packed_lights.len() as f32,
		];
		header.cluster_params = [
			near,
			far,
			1.0 / (far / near).ln().max(1.0e-4),
			viewport[2].max(1.0),
		];
		header.cluster_params2 = [
			viewport[3].max(1.0),
			plan.spots.len() as f32,
			viewport[0],
			viewport[1],
		];
		header
	}

	/// What the maps of `plan` are drawn from: the sun's cascades, then the lamps'
	/// tiles.
	fn maps_of<'a>(
		&self,
		device: &wgpu::Device,
		plan: &'a ShadowPlan,
		marks: &'a [Mark],
		phase: f32,
	) -> impl Iterator<Item = DrawnMap> + use<'a> {
		// The suns' maps follow the camera, by whole texels. The spots' stay with their lamps.
		let resolution = self.csm_resolution as f32;
		let texel_of_origin = move |matrix: &Mat4| {
			let place = matrix.w_axis.truncate().truncate() * Vec2::new(0.5, -0.5) + 0.5;
			(place * resolution).round()
		};
		let least = sun_least_depth(device);
		let suns = plan.cascades.matrices[..plan.cascades.count]
			.iter()
			.map(move |matrix| (matrix, least, texel_of_origin(matrix)));
		let spots = plan
			.spots
			.iter()
			.map(|(_, matrix)| (matrix, NO_LEAST_DEPTH, Vec2::ZERO));

		suns.chain(spots)
			.zip(marks)
			.map(move |((matrix, least, origin), casters)| DrawnMap {
				casters: *casters,
				from: ShadowPassUniform {
					light_view_projection: matrix.to_cols_array_2d(),
					least_depth: [least, 0.0, 0.0, 0.0],
					// Nothing else reads it, and it differs in every frame.
					pattern: shadow_pattern(*casters, origin, phase),
				},
			})
	}

	/// Uploads shadow-pass uniforms for `maps` and caches the bind group for `data_view`.
	fn prepare_shadow_pass_bg(
		&mut self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		maps: &[DrawnMap],
		data_view: &wgpu::TextureView,
	) {
		let stride = self.shadow_pass_stride as usize;
		let total = maps.len() * stride;
		let staging = &mut self.shadow_pass_staging[..total];
		staging.fill(0);

		for (map, slot) in maps.iter().zip(staging.chunks_exact_mut(stride)) {
			let bytes = bytemuck::bytes_of(&map.from);
			slot[..bytes.len()].copy_from_slice(bytes);
		}

		queue.write_buffer(&self.shadow_pass_buf, 0, staging);

		let hit = self
			.cached_shadow_pass_bg
			.as_ref()
			.is_some_and(|(view, _)| view == data_view);

		if !hit {
			let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("leptoskit_3d shadow pass bg"),
				layout: &self.shadow_pass_bgl,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
							buffer: &self.shadow_pass_buf,
							offset: 0,
							size: std::num::NonZeroU64::new(size_of::<ShadowPassUniform>() as u64),
						}),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::TextureView(data_view),
					},
				],
			});
			self.cached_shadow_pass_bg = Some((data_view.clone(), bg));
		}
	}

	/// Draws the shadow maps that don't hold yet what they should.
	#[allow(clippy::too_many_arguments)]
	fn record_shadow_passes(
		&mut self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		encoder: &mut wgpu::CommandEncoder,
		plan: &ShadowPlan,
		data_view: &wgpu::TextureView,
		casters: FrameCasters<'_>,
		phase: f32,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let count = plan.cascades.count;
		let mut maps = [DrawnMap::default(); MAX_SHADOW_MAPS];
		debug_assert_eq!(casters.marks.len(), plan.maps());

		for (slot, map) in maps
			.iter_mut()
			.zip(self.maps_of(device, plan, casters.marks, phase))
		{
			*slot = map;
		}

		let (cascades, tiles) = maps[..plan.maps()].split_at(count);
		let is_stale: [bool; MAX_CASCADES] = std::array::from_fn(|index| {
			cascades
				.get(index)
				.is_some_and(|map| self.held.cascades[index] != Some(*map))
		});
		let is_atlas_stale = !tiles.is_empty() && self.held.atlas != tiles;

		if !is_atlas_stale && is_stale == [false; MAX_CASCADES] {
			return;
		}

		self.prepare_shadow_pass_bg(device, queue, &maps[..plan.maps()], data_view);
		let static_keys: [Option<DrawnMap>; MAX_CASCADES] = std::array::from_fn(|i| {
			(i < count
				&& is_stale[i]
				&& !casters.anew
				&& casters.has_list(0, i)
				&& casters.has_list(1, i)
				&& !casters.lists[1].mark_of(i).is_by_alpha())
			.then(|| DrawnMap {
				casters: casters.lists[1].mark_of(i),
				from: ShadowPassUniform {
					pattern: [0.0; 4],
					..cascades[i].from
				},
			})
		});
		let use_static_cache: [bool; MAX_CASCADES] = std::array::from_fn(|i| {
			static_keys[i].is_some_and(|key| {
				self.held.static_cascades[i] == Some(key)
					|| (self.held.last_static_cascades[i] == Some(key)
						&& self.held.static_stable[i] >= 3)
			})
		});

		if use_static_cache.iter().any(|&use_it| use_it) && self.csm_static.is_none() {
			self.csm_static = Some(create_csm_static_cache(device, self.csm_resolution));
		}

		let shadow_pass_bg = &self.cached_shadow_pass_bg.as_ref().expect("cached above").1;
		let pipelines = self
			.shadow_pipelines
			.as_ref()
			.expect("made when shadows are on");

		for (i, layer_view) in self.csm_layer_views.iter().take(count).enumerate() {
			if !is_stale[i] {
				continue;
			}

			let offset = (i as u32) * (self.shadow_pass_stride as u32);

			if let Some(static_key) = static_keys[i]
				&& use_static_cache[i]
			{
				let static_cache = self.csm_static.as_ref().expect("created above");
				record_cached_csm_cascade(
					encoder,
					static_cache,
					&self.csm_texture,
					self.csm_resolution,
					layer_view,
					shadow_pass_bg,
					&pipelines.sun,
					casters,
					i,
					offset,
					static_key,
					&mut self.held,
					profiler.as_deref_mut(),
				);
			} else {
				record_full_csm_cascade(
					encoder,
					layer_view,
					shadow_pass_bg,
					&pipelines.sun,
					casters,
					i,
					offset,
					static_keys[i],
					&mut self.held,
					profiler.as_deref_mut(),
				);
			}

			self.held.cascades[i] = Some(cascades[i]);
			self.maps_drawn += 1;
		}

		if is_atlas_stale {
			let timestamps = profiler
				.filter(|_| (count..plan.maps()).any(|map| !casters.is_empty(map)))
				.and_then(|p| p.render_pass_timestamps("local_shadow_atlas"));
			let atlas = &self.local_atlas_view;
			let mut pass = begin_map(
				encoder,
				"leptoskit_3d local shadow atlas",
				atlas,
				wgpu::LoadOp::Clear(1.0),
				timestamps,
			);
			let tile = LOCAL_SHADOW_TILE_SIZE as f32;

			for slot in 0..tiles.len() {
				let map = count + slot;
				let tx = (slot % 4) as f32 * tile;
				let ty = (slot / 4) as f32 * tile;
				let offset = (map as u32) * (self.shadow_pass_stride as u32);

				pass.set_viewport(tx, ty, tile, tile, 0.0, 1.0);
				pass.set_scissor_rect(
					tx as u32,
					ty as u32,
					LOCAL_SHADOW_TILE_SIZE,
					LOCAL_SHADOW_TILE_SIZE,
				);
				pass.set_bind_group(0, shadow_pass_bg, &[offset]);
				casters.draw(map, &mut pass, &pipelines.spot);
			}

			self.held.atlas.clear();
			self.held.atlas.extend_from_slice(tiles);
			self.maps_drawn += tiles.len() as u32;
		}
	}
}

/// Renders all casters into `cascade` in a single pass and tracks consecutive
/// static-key stability so still cameras promote to [`record_cached_csm_cascade`].
#[allow(clippy::too_many_arguments)]
fn record_full_csm_cascade(
	encoder: &mut wgpu::CommandEncoder,
	layer_view: &wgpu::TextureView,
	shadow_pass_bg: &wgpu::BindGroup,
	pipelines: &CasterPipelines,
	casters: FrameCasters<'_>,
	cascade: usize,
	offset: u32,
	static_key: Option<DrawnMap>,
	held: &mut Held,
	profiler: Option<&mut GpuTimestampProfiler>,
) {
	// A pass that only clears its map has no time to report.
	let timestamps = profiler
		.filter(|_| !casters.is_empty(cascade))
		.and_then(|p| p.render_pass_timestamps(format!("csm_cascade_{cascade}")));
	let mut pass = begin_map(
		encoder,
		"leptoskit_3d csm cascade",
		layer_view,
		wgpu::LoadOp::Clear(1.0),
		timestamps,
	);
	pass.set_bind_group(0, shadow_pass_bg, &[offset]);
	casters.draw(cascade, &mut pass, pipelines);

	if static_key.is_some() && held.last_static_cascades[cascade] == static_key {
		held.static_stable[cascade] = held.static_stable[cascade].saturating_add(1);
	} else {
		held.static_stable[cascade] = 0;
	}

	held.last_static_cascades[cascade] = static_key;
}

/// Updates `static_cache` layer `cascade` when stale, blits it into `csm_texture`,
/// and overlays only dynamic casters via `LoadOp::Load`.
#[allow(clippy::too_many_arguments)]
fn record_cached_csm_cascade(
	encoder: &mut wgpu::CommandEncoder,
	static_cache: &CsmStaticCache,
	csm_texture: &wgpu::Texture,
	csm_resolution: u32,
	layer_view: &wgpu::TextureView,
	shadow_pass_bg: &wgpu::BindGroup,
	pipelines: &CasterPipelines,
	casters: FrameCasters<'_>,
	cascade: usize,
	offset: u32,
	static_key: DrawnMap,
	held: &mut Held,
	mut profiler: Option<&mut GpuTimestampProfiler>,
) {
	if held.static_cascades[cascade] != Some(static_key) {
		let timestamps = profiler
			.as_deref_mut()
			.and_then(|p| p.render_pass_timestamps(format!("csm_static_{cascade}")));
		let mut pass = begin_map(
			encoder,
			"leptoskit_3d csm static",
			&static_cache.layer_views[cascade],
			wgpu::LoadOp::Clear(1.0),
			timestamps,
		);
		pass.set_bind_group(0, shadow_pass_bg, &[offset]);
		casters.draw_only(1, cascade, &mut pass, pipelines);
		held.static_cascades[cascade] = Some(static_key);
	}

	encoder.copy_texture_to_texture(
		wgpu::TexelCopyTextureInfo {
			texture: &static_cache.texture,
			mip_level: 0,
			origin: wgpu::Origin3d {
				x: 0,
				y: 0,
				z: cascade as u32,
			},
			aspect: wgpu::TextureAspect::All,
		},
		wgpu::TexelCopyTextureInfo {
			texture: csm_texture,
			mip_level: 0,
			origin: wgpu::Origin3d {
				x: 0,
				y: 0,
				z: cascade as u32,
			},
			aspect: wgpu::TextureAspect::All,
		},
		wgpu::Extent3d {
			width: csm_resolution,
			height: csm_resolution,
			depth_or_array_layers: 1,
		},
	);

	let timestamps =
		profiler.and_then(|p| p.render_pass_timestamps(format!("csm_cascade_{cascade}")));
	let mut pass = begin_map(
		encoder,
		"leptoskit_3d csm dynamic",
		layer_view,
		wgpu::LoadOp::Load,
		timestamps,
	);
	pass.set_bind_group(0, shadow_pass_bg, &[offset]);
	casters.draw_only(0, cascade, &mut pass, pipelines);
	held.last_static_cascades[cascade] = Some(static_key);
	held.static_stable[cascade] = held.static_stable[cascade].saturating_add(1);
}

/// Returns the alpha-dither pattern uniform for a shadow map, or zeros when unused.
fn shadow_pattern(casters: Mark, origin: Vec2, phase: f32) -> [f32; 4] {
	if casters.is_by_alpha() {
		[origin.x, origin.y, phase, 0.0]
	} else {
		[0.0; 4]
	}
}

/// Starts to draw a shadow map with `load` (`Clear(1.0)` or `Load`).
fn begin_map<'a>(
	encoder: &'a mut wgpu::CommandEncoder,
	label: &str,
	map: &wgpu::TextureView,
	load: wgpu::LoadOp<f32>,
	timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'a> {
	encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
		label: Some(label),
		color_attachments: &[],
		depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
			view: map,
			depth_ops: Some(wgpu::Operations {
				load,
				store: wgpu::StoreOp::Store,
			}),
			stencil_ops: None,
		}),
		timestamp_writes,
		occlusion_query_set: None,
		multiview_mask: None,
	})
}

/// Lets a vertex be as near as it likes.
const NO_LEAST_DEPTH: f32 = -1.0e30;

/// Whether the device can draw what is nearer than a map begins at the map's
/// near plane, pixel by pixel.
fn clamps_depth(device: &wgpu::Device) -> bool {
	device
		.features()
		.contains(wgpu::Features::DEPTH_CLIP_CONTROL)
}

/// Where the device cannot clamp pixels, the vertex stage clamps corners. That
/// bends a triangle that crosses the near plane, so it is second best.
fn sun_least_depth(device: &wgpu::Device) -> f32 {
	if clamps_depth(device) {
		NO_LEAST_DEPTH
	} else {
		0.0
	}
}

/// A pipeline that writes depth alone.
///
/// It has no depth bias. Receivers are moved instead, by the size of the map's
/// own texels: see `shader/shadows_cascaded.wgsl`.
#[allow(clippy::too_many_arguments)]
fn caster_pipeline(
	device: &wgpu::Device,
	shader: &wgpu::ShaderModule,
	layout: &wgpu::PipelineLayout,
	vertex: &str,
	fragment: Option<&str>,
	skinned: bool,
	packed: bool,
	unclipped_depth: bool,
	cull_mode: Option<wgpu::Face>,
) -> wgpu::RenderPipeline {
	let (vertices, skin, instances) = if packed {
		shadow_vertex_layouts_packed()
	} else {
		shadow_vertex_layouts(fragment.is_some())
	};
	let buffers = [Some(vertices), Some(instances), Some(skin)];
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some(vertex),
		layout: Some(layout),
		vertex: wgpu::VertexState {
			module: shader,
			entry_point: Some(vertex),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: if skinned { &buffers } else { &buffers[..2] },
		},
		primitive: wgpu::PrimitiveState {
			cull_mode,
			unclipped_depth,
			..wgpu::PrimitiveState::default()
		},
		depth_stencil: Some(wgpu::DepthStencilState {
			format: DEPTH_FORMAT,
			depth_write_enabled: Some(true),
			depth_compare: Some(wgpu::CompareFunction::LessEqual),
			stencil: wgpu::StencilState::default(),
			bias: wgpu::DepthBiasState::default(),
		}),
		multisample: wgpu::MultisampleState::default(),
		fragment: fragment.map(|entry| wgpu::FragmentState {
			module: shader,
			entry_point: Some(entry),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			targets: &[],
		}),
		multiview_mask: None,
		cache: None,
	})
}

fn create_csm_texture(
	device: &wgpu::Device,
	resolution: u32,
) -> (wgpu::Texture, wgpu::TextureView, [wgpu::TextureView; 4]) {
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d csm array"),
		size: wgpu::Extent3d {
			width: resolution,
			height: resolution,
			depth_or_array_layers: MAX_CASCADES as u32,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: DEPTH_FORMAT,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT
			| wgpu::TextureUsages::TEXTURE_BINDING
			| wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});
	let array_view = texture.create_view(&wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::D2Array),
		base_array_layer: 0,
		array_layer_count: Some(MAX_CASCADES as u32),
		..wgpu::TextureViewDescriptor::default()
	});
	let layer_views = std::array::from_fn(|layer| {
		texture.create_view(&wgpu::TextureViewDescriptor {
			dimension: Some(wgpu::TextureViewDimension::D2),
			base_array_layer: layer as u32,
			array_layer_count: Some(1),
			..wgpu::TextureViewDescriptor::default()
		})
	});
	(texture, array_view, layer_views)
}

fn create_csm_static_cache(device: &wgpu::Device, resolution: u32) -> CsmStaticCache {
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d csm static cache"),
		size: wgpu::Extent3d {
			width: resolution,
			height: resolution,
			depth_or_array_layers: MAX_CASCADES as u32,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: DEPTH_FORMAT,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
		view_formats: &[],
	});
	let layer_views = std::array::from_fn(|layer| {
		texture.create_view(&wgpu::TextureViewDescriptor {
			dimension: Some(wgpu::TextureViewDimension::D2),
			base_array_layer: layer as u32,
			array_layer_count: Some(1),
			..wgpu::TextureViewDescriptor::default()
		})
	});
	CsmStaticCache {
		texture,
		layer_views,
	}
}

#[allow(clippy::too_many_arguments)]
fn create_group3_bg(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	header_buf: &wgpu::Buffer,
	lights_buf: &wgpu::Buffer,
	cluster_counts_buf: &wgpu::Buffer,
	light_indices_buf: &wgpu::Buffer,
	csm_array_view: &wgpu::TextureView,
	[shadow_cmp_sampler, shadow_depth_sampler]: [&wgpu::Sampler; 2],
	local_atlas_view: &wgpu::TextureView,
	contact: &ContactMap,
) -> wgpu::BindGroup {
	device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: Some("leptoskit_3d forward+ group3 bg"),
		layout,
		entries: &[
			wgpu::BindGroupEntry {
				binding: 0,
				resource: header_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 1,
				resource: lights_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 2,
				resource: cluster_counts_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 3,
				resource: light_indices_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 4,
				resource: wgpu::BindingResource::TextureView(csm_array_view),
			},
			wgpu::BindGroupEntry {
				binding: 5,
				resource: wgpu::BindingResource::Sampler(shadow_cmp_sampler),
			},
			wgpu::BindGroupEntry {
				binding: 6,
				resource: wgpu::BindingResource::TextureView(local_atlas_view),
			},
			wgpu::BindGroupEntry {
				binding: 7,
				resource: wgpu::BindingResource::Sampler(shadow_depth_sampler),
			},
			wgpu::BindGroupEntry {
				binding: 8,
				resource: wgpu::BindingResource::TextureView(&contact.found),
			},
			wgpu::BindGroupEntry {
				binding: 9,
				resource: contact.uniform.as_entire_binding(),
			},
		],
	})
}

fn uniform_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	has_dynamic_offset: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset,
			min_binding_size: None,
		},
		count: None,
	}
}

fn storage_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Storage { read_only },
			has_dynamic_offset: false,
			min_binding_size: None,
		},
		count: None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn csm_practical_splits_are_strictly_increasing_and_contain_frustum() {
		let eye = Vec3::new(0.0, 2.0, 6.0);
		let view = look_to_rh(eye, -eye, Vec3::Y);
		let proj = glam::camera::rh::proj::directx::perspective(0.9, 16.0 / 9.0, 0.1, 100.0);
		let cfg = ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution: 1024,
			max_distance: 80.0,
			..ShadowConfig::default()
		};
		let csm = compute_csm_cascades(
			view,
			proj,
			0.1,
			100.0,
			Vec3::new(0.4, 1.0, 0.6).normalize(),
			&cfg,
		);
		assert_eq!(csm.count, 4);
		assert!(csm.splits[0] > 0.1);
		assert!(csm.splits[1] > csm.splits[0]);

		assert!(csm.splits[2] > csm.splits[1]);
		assert!((csm.splits[3] - 80.0).abs() < 1.0e-3);

		// A point at the world origin (distance ~6.3m from camera) must project inside cascade 0 or 1.
		let clip = csm.matrices[1] * Vec4::new(0.0, 0.0, 0.0, 1.0);
		let ndc = clip.truncate() / clip.w;
		assert!(
			ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0,
			"origin ndc = {ndc}"
		);
		assert!((0.0..=1.0).contains(&ndc.z), "origin z = {}", ndc.z);
	}

	/// A shadow's edge crawls when the texels under it move. They must stay put
	/// in the world while the camera walks and turns.
	#[test]
	fn cascades_hold_still_while_the_camera_moves() {
		let proj = glam::camera::rh::proj::directx::perspective(0.7, 16.0 / 9.0, 0.1, 400.0);
		let config = ShadowConfig {
			enabled: true,
			cascades: 3,
			resolution: 1536,
			max_distance: 120.0,
			..ShadowConfig::default()
		};
		let toward_sun = Vec3::new(0.3, 0.09, 0.95).normalize();
		let cascades = |step: f32| {
			let eye = Vec3::new(step * 0.013, 1.6 + step * 0.002, step * 0.031);
			let look = Vec3::new((step * 0.01).sin(), -0.1, -(step * 0.01).cos());
			let view = look_to_rh(eye, look, Vec3::Y);
			compute_csm_cascades(view, proj, 0.1, 400.0, toward_sun, &config)
		};
		let still = cascades(0.0);

		for step in 1..60 {
			let moved = cascades(step as f32);

			for index in 0..3 {
				assert_eq!(moved.texels[index], still.texels[index], "a texel grew");
				// Where one point falls among its map's texels.
				let texel = |cascades: &CsmCascades| {
					let at = cascades.matrices[index].transform_point3(Vec3::new(0.4, 0.0, -3.0));
					at.truncate() * 1536.0 * 0.5
				};
				let by = texel(&moved) - texel(&still);
				let off = (by - by.round()).abs().max_element();
				assert!(
					off < 0.02,
					"step {step} moved cascade {index} by {off} texels"
				);
			}
		}
	}

	/// A view of all of its target.
	fn seen(view: Mat4, projection: Mat4) -> ViewParams {
		ViewParams {
			view,
			projection,
			viewport: [0.0, 0.0, 64.0, 64.0],
		}
	}

	/// The camera at `eye`, and what water at the world's origin reflects to it.
	fn over_water(eye: Vec3, look: Vec3) -> [ViewParams; 2] {
		let projection = glam::camera::rh::proj::directx::perspective(0.8, 1.6, 0.1, 400.0);
		let camera = seen(look_to_rh(eye, look, Vec3::Y), projection);
		let (view, projection) = crate::renderer::water::mirrored(&camera, 0.0);
		[camera, seen(view, projection)]
	}

	fn small_box(at: Vec3) -> crate::asset::Aabb {
		crate::asset::Aabb {
			min: at - 0.02,
			max: at + 0.02,
		}
	}

	/// The map for what a view sees at `point`, `ahead` metres away, and the one that
	/// the shader reads: `cascade_at` and `covering` in `shader/shadows_cascaded.wgsl`.
	fn map_read(
		cascades: &CsmCascades,
		point: Vec3,
		ahead: f32,
		sooner: f32,
	) -> Option<(usize, usize)> {
		let last = cascades.count - 1;
		let passed = |split: &f32| ahead >= split * (1.0 - sooner);
		let first = cascades.splits[..=last]
			.iter()
			.filter(|split| passed(split))
			.count();
		let first = first.min(last);
		let covers = |map: usize| {
			let at = cascades.matrices[map].transform_point3(point);
			let resolution = cascade_width(cascades, map) / cascades.texels[map];
			at.truncate().abs().max_element() <= 1.0 - 8.0 / resolution && at.z < 1.0
		};
		[first, (first + 1).min(last), last]
			.into_iter()
			.find(|map| covers(*map))
			.map(|map| (first, map))
	}

	fn cascade_width(cascades: &CsmCascades, map: usize) -> f32 {
		2.0 / cascades.matrices[map].row(0).truncate().length()
	}

	/// Places all over what `view` shows, and how far ahead of it each is.
	fn places(view: &ViewParams) -> impl Iterator<Item = (Vec3, f32)> {
		let inverse = view.view.inverse();
		let widths = [view.projection.x_axis.x, view.projection.y_axis.y];
		let clip = view.projection * view.view;

		(0..16 * 16 * 24)
			.map(move |place| {
				let side = |step: i32| (step % 16) as f32 / 7.5 - 1.0;
				let ahead = 0.3 * 1.29_f32.powi(place / 256);
				let across = Vec3::new(side(place) / widths[0], side(place / 16) / widths[1], -1.0);
				(inverse.transform_point3(across * ahead), ahead)
			})
			.filter(move |(place, _)| clip.row(2).dot(place.extend(1.0)) >= 0.0)
	}

	/// Looks at places all over each picture, and at what stands between each and the
	/// sun. The map that is read there has to hold it, and so do the coarser ones that
	/// are searched for what blurs over their texels.
	#[test]
	fn the_maps_hold_all_that_shades_what_any_view_shows() {
		let config = ShadowConfig {
			enabled: true,
			cascades: 3,
			resolution: 1536,
			max_distance: 120.0,
			sun_width: 0.53,
			..ShadowConfig::default()
		};
		let mut fell_back = 0;

		for (height, down, sun) in [
			(1.7, -0.05, Vec3::new(0.3, 0.2, 0.9)),
			(1.7, -0.4, Vec3::new(-0.8, 0.5, -0.4)),
			(9.0, -0.2, Vec3::new(0.2, 1.0, 0.1)),
			(30.0, -0.9, Vec3::new(0.9, 0.12, -0.2)),
		] {
			let toward_sun = sun.normalize();
			let [camera, water] =
				over_water(Vec3::new(40.0, height, -12.0), Vec3::new(0.4, down, -1.0));
			// It sees much that the map for its distance leaves out.
			let aside = look_to_rh(Vec3::new(28.0, height, -20.0), Vec3::X, Vec3::Y);
			let views = [camera, water, seen(aside, camera.projection)];
			let mut plan = ShadowPlan::default();
			plan.update(&views, toward_sun, &[], &config);

			for view in &views {
				let read: Vec<_> = places(view)
					.flat_map(|(place, ahead)| {
						[0.0, CASCADE_BLEND].map(|sooner| (place, ahead, sooner))
					})
					.filter_map(|(place, ahead, sooner)| {
						let (first, map) = map_read(&plan.cascades, place, ahead, sooner)?;
						fell_back += usize::from(map > first);
						Some((place, map))
					})
					.collect();
				assert!(read.len() > 1_000, "only {} places", read.len());

				for (place, map) in read {
					assert_shaded(&plan, place, map, toward_sun, sun_tangent(&config));
				}
			}
		}

		assert!(fell_back > 100, "only {fell_back} read another map");
	}

	/// Whatever stands between `place` and the sun has to be in `map`, and in each
	/// coarser one whose texels it blurs over.
	fn assert_shaded(plan: &ShadowPlan, place: Vec3, map: usize, toward_sun: Vec3, tangent: f32) {
		let texels = &plan.cascades.texels[..plan.cascades.count];

		for away in [0.1, 2.0, 15.0, 60.0, 200.0] {
			let held = plan.volumes.holding(&small_box(place + toward_sun * away));

			for (needed, texel) in texels.iter().enumerate().skip(map) {
				assert!(
					held & 1 << needed != 0 || needed > map && tangent * away <= 1.1 * texel,
					"map {needed} lacks what is {away} m from {place}"
				);
			}
		}
	}

	/// Both maps are read where one cascade eases into the next.
	#[test]
	fn what_shades_the_end_of_a_cascade_is_drawn_in_the_next_one_too() {
		let projection = glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 200.0);
		let config = ShadowConfig {
			enabled: true,
			cascades: 2,
			max_distance: 80.0,
			..ShadowConfig::default()
		};
		let mut plan = ShadowPlan::default();
		plan.update(&[seen(Mat4::IDENTITY, projection)], Vec3::Y, &[], &config);
		let maps_at = |share: f32| {
			let at = Vec3::NEG_Z * plan.cascades.splits[0] * share;
			plan.volumes.holding(&crate::asset::Aabb {
				min: at - 0.01,
				max: at + 0.01,
			})
		};
		assert_eq!([0.5, 0.95, 1.5].map(maps_at), [0b01, 0b11, 0b10]);
	}

	/// Three maps for a view along -z from the world's origin, 45° each way, and
	/// the sun right above.
	fn three_maps(sun_width: f32) -> ShadowPlan {
		let projection = glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 400.0);
		let config = ShadowConfig {
			enabled: true,
			cascades: 3,
			resolution: 1536,
			max_distance: 120.0,
			sun_width,
			..ShadowConfig::default()
		};
		let mut plan = ShadowPlan::default();
		plan.update(&[seen(Mat4::IDENTITY, projection)], Vec3::Y, &[], &config);
		plan
	}

	/// The soft edge of what stands far off is wide, and read from a coarser map
	/// than the one for its distance.
	#[test]
	fn what_shades_from_far_off_is_drawn_in_the_coarser_maps_too() {
		let maps_at = |height: f32, sun_width: f32| {
			// Over a point 3 m ahead, which the first map is for.
			let at = Vec3::new(0.0, height, -3.0);
			three_maps(sun_width).volumes.holding(&crate::asset::Aabb {
				min: at - 0.1,
				max: at + 0.1,
			})
		};
		assert_eq!(maps_at(1.0, 0.53), 0b001, "its edge is sharp");
		assert_eq!(maps_at(100.0, 0.53), 0b111, "its edge is 0.9 m wide");
		assert_eq!(maps_at(100.0, 0.0), 0b001, "no edge is soft");
	}

	/// How soft a shadow is follows from depths, so they must not be cut short.
	#[test]
	fn what_stands_as_far_off_as_a_tall_tree_keeps_its_depth_in_every_map() {
		let cascades = three_maps(0.53).cascades;

		for (index, matrix) in cascades.matrices[..cascades.count].iter().enumerate() {
			let ground = Vec3::NEG_Z * cascades.splits[index] * 0.95;
			let depth = |up: f32| matrix.transform_point3(ground + Vec3::Y * up).z;
			assert!(depth(CASTER_DEPTH) > 0.0, "map {index} flattens it");
			assert!(depth(0.0) < 1.0, "map {index} ends above the ground");
			// Depths that are a millimetre apart stay so.
			assert!(depth(0.0) > depth(0.001), "map {index} is too coarse");
		}
	}

	#[test]
	fn four_looks_spread_as_far_as_the_disc_they_stand_for() {
		let spread = |pcf_radius: f32, sun_width: f32| {
			let distance = look_distance(&ShadowConfig {
				pcf_radius,
				sun_width,
				..ShadowConfig::default()
			});
			// How much the looks vary along an axis, with the sampler's blend.
			(distance > 0.0).then_some(distance.powi(2) / 2.0 + 1.0 / 12.0)
		};

		for radius in [1.0, 1.5, 4.0_f32] {
			let looks = spread(radius, 0.0).unwrap();
			assert!((looks - radius.powi(2) / 4.0).abs() < 1.0e-4, "{radius}");
			assert_eq!(spread(radius, 0.53), None, "the sun's width does it");
		}

		assert_eq!(spread(0.5, 0.0), None, "the sampler's blend is enough");
	}
}
