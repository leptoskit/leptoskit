//! Surface marks (projected decals) anchored in world space or rigidly glued to
//! moving, rotating, and scaling scene models and skeleton parts.
//!
//! Supports four physically grounded mark kinds:
//! - [`MarkKind::WetPrint`]: darkened damp imprint with inward-pressed rim
//!   normals and pooled water specular glint under low grazing light.
//! - [`MarkKind::Crack`]: smoothly growing branching fissure with dark cavity
//!   occlusion and beveled shoulder normals, zero popping as `growth` advances.
//! - [`MarkKind::BareLattice`]: irregular torn plaster opening revealing crossed
//!   wooden/bamboo lattice slats over a dark hollow cavity, framed by a ragged
//!   chipped lip with bevel normals and contact occlusion.
//! - [`MarkKind::Tint`]: general projected decal (scorch, mud, wear, splatter)
//!   with configurable linear colour, roughness, normal relief, and softness.
//!
//! When a scene has no active marks, the renderer skips the GPU decal pass
//! completely with zero cost and bit-identical pixel output.

mod gpu;

use glam::Mat3;
use glam::Mat4;
use glam::Vec3;

use crate::asset::Aabb;
use crate::protocol::NodeId;
use crate::world::World;

pub(crate) use gpu::MarksMode;
pub(crate) use gpu::MarksRenderer;
pub(crate) use gpu::PreparedMarks;
pub(crate) use gpu::record_compat_marks;
pub(crate) use gpu::record_modern_marks_pass;

/// Default maximum active surface marks rendered per frame on desktop GPUs.
pub const MAX_SURFACE_MARKS_DESKTOP: usize = 128;

/// Recommended maximum active surface marks per frame on mobile / constrained GPUs.
pub const MAX_SURFACE_MARKS_MOBILE: usize = 32;

/// Hard upper capacity of the GPU surface-mark buffer.
pub const MAX_SURFACE_MARKS: usize = 256;

/// Maximum marks supported by the WebGL2 / Compat UBO fallback (`32 * 192 = 6144 B < 16 KiB`).
pub(crate) const MAX_COMPAT_MARKS: usize = 32;

/// Minimum alignment stride for dynamic per-view uniform offsets.
pub(crate) const MARK_VIEW_STRIDE: u64 = 256;

const MAX_WORLD_MARKS: usize = 4096;
const MAX_ANGLE_FADE: f32 = 0.96;
const MIN_EXTENT_M: f32 = 1.0e-5;
const MIN_ACTIVE_WEIGHT: f32 = 1.0e-4;
const MIN_ROUGHNESS: f32 = 0.045;
const MAX_LINEAR_RGB: f32 = 4.0;
const MIN_DETERMINANT: f32 = 1.0e-12;
const MIN_OBB_DETERMINANT: f32 = 1.0e-14;
const COLLINEAR_Z_LIMIT: f32 = 0.9;
const MIN_ASPECT: f32 = 0.05;
const MAX_ASPECT: f32 = 20.0;
const CRACK_TIGHT_MIN: f32 = 0.24;
const CRACK_TIGHT_SLOPE: f32 = 0.92;
const LATTICE_TIGHT_MIN: f32 = 0.30;
const LATTICE_TIGHT_SLOPE: f32 = 0.85;
const DEFAULT_WET_PRINT_DEPTH: f32 = 0.65;
const DEFAULT_TINT_SOFTNESS: f32 = 0.35;
const DEFAULT_ANGLE_FADE: f32 = 0.35;

const KIND_WET_PRINT: u32 = 0;
const KIND_CRACK: u32 = 1;
const KIND_BARE_LATTICE: u32 = 2;
const KIND_TINT: u32 = 3;

const DEFAULT_LATTICE_COLOR: [f32; 3] = [0.34, 0.22, 0.11];
const DEFAULT_LIP_COLOR: [f32; 3] = [0.64, 0.59, 0.51];

/// Opaque handle returned when adding a [`SurfaceMark`] to a [`World`], used
/// to update (e.g., advance crack growth) or remove that mark in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkHandle(pub u64);

/// Where a [`SurfaceMark`] is anchored in the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkAnchor {
	/// Fixed in world space (ground footprints, stationary walls, stonework).
	World {
		/// Center of the projection box in world metres.
		position: Vec3,
		/// Outward surface normal (local `+Z` projection axis).
		normal: Vec3,
		/// Primary in-plane axis along the surface (local `+X`).
		tangent: Vec3,
	},
	/// Anchored in a spawned [`NodeId`]'s local space (or one of its asset parts
	/// when `part` is `Some(index)`), so the mark stays rigidly glued to moving,
	/// rotating, scaling, or animated parts every frame with zero drift or lag.
	Model {
		/// Spawned scene node carrying the target model or group.
		node: NodeId,
		/// Optional asset part index (matching [`Asset::parts`](crate::Asset::parts)).
		/// When `None`, tracks the node's own world transform.
		part: Option<usize>,
		/// Center of the projection box in the target node/part's local space.
		local_position: Vec3,
		/// Outward surface normal in the target node/part's local space.
		local_normal: Vec3,
		/// Primary in-plane axis in the target node/part's local space.
		local_tangent: Vec3,
	},
}

impl MarkAnchor {
	/// Creates a world-space anchor.
	#[must_use]
	pub const fn world(position: Vec3, normal: Vec3, tangent: Vec3) -> Self {
		Self::World {
			position,
			normal,
			tangent,
		}
	}

	/// Creates a model-local anchor bound to `node`'s transform.
	#[must_use]
	pub const fn model(
		node: NodeId,
		local_position: Vec3,
		local_normal: Vec3,
		local_tangent: Vec3,
	) -> Self {
		Self::Model {
			node,
			part: None,
			local_position,
			local_normal,
			local_tangent,
		}
	}

	/// Creates a model-local anchor bound to a specific asset `part` of `node`.
	#[must_use]
	pub const fn model_part(
		node: NodeId,
		part: usize,
		local_position: Vec3,
		local_normal: Vec3,
		local_tangent: Vec3,
	) -> Self {
		Self::Model {
			node,
			part: Some(part),
			local_position,
			local_normal,
			local_tangent,
		}
	}
}

/// Physical and visual kind of a [`SurfaceMark`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkKind {
	/// Pressed damp imprint (footprint, rut, palm print): darkens albedo, presses
	/// normals inward along the rim, lowers roughness, and pools water (`wetness`)
	/// so grazing sunlight and sky glint off the depression.
	WetPrint {
		/// Water soaking and pooling strength in `[0.0, 1.0]`.
		wetness: f32,
		/// Pressed rim normal relief strength in `[0.0, 1.0]`.
		depth: f32,
	},
	/// Procedural branching fracture controlled by `growth` in `[0.0, 1.0]`: dark
	/// recessed fissure with crisp beveled shoulder normals that extend smoothly
	/// from center without popping or jumping.
	Crack {
		/// Fracture progression in `[0.0, 1.0]`. `0.0` leaves the surface untouched.
		growth: f32,
		/// Deterministic branch geometry seed.
		seed: u32,
		/// Fissure cavity depth and bevel normal strength in `[0.0, 1.0]`.
		depth: f32,
	},
	/// Irregular torn plaster/cladding opening revealing crossed woven wooden or
	/// bamboo lattice slats recessed over a dark hollow cavity, bordered by a
	/// chipped raised lip with bevel normals and contact occlusion.
	BareLattice {
		/// Opening growth in `[0.0, 1.0]`. `0.0` leaves the surface untouched.
		growth: f32,
		/// Deterministic ragged edge and lattice grain seed.
		seed: u32,
		/// Linear RGB base colour of the recessed lattice slats.
		lattice_color: [f32; 3],
		/// Linear RGB base colour of the chipped rim lip.
		lip_color: [f32; 3],
	},
	/// General colour/roughness/normal/opacity decal projection (scorch, mud,
	/// wear, stain, splatter).
	Tint {
		/// Linear RGB base colour.
		color: [f32; 3],
		/// Surface roughness in `[0.045, 1.0]`.
		roughness: f32,
		/// Edge normal relief strength in `[-1.0, 1.0]`.
		normal_strength: f32,
		/// Radial edge softness in `[0.0, 1.0]` (`0.0` crisp, `1.0` soft).
		softness: f32,
	},
}

impl MarkKind {
	/// A damp pressed imprint with default rim depression depth (`0.65`).
	#[must_use]
	pub const fn wet_print(wetness: f32) -> Self {
		Self::WetPrint {
			wetness,
			depth: DEFAULT_WET_PRINT_DEPTH,
		}
	}

	/// A procedural branching crack at `growth` (`0.0..=1.0`).
	#[must_use]
	pub const fn crack(growth: f32, seed: u32, depth: f32) -> Self {
		Self::Crack {
			growth,
			seed,
			depth,
		}
	}

	/// Torn plaster revealing warm wooden/bamboo lattice slats and a pale chipped lip.
	#[must_use]
	pub const fn bare_lattice(growth: f32, seed: u32) -> Self {
		Self::BareLattice {
			growth,
			seed,
			lattice_color: DEFAULT_LATTICE_COLOR,
			lip_color: DEFAULT_LIP_COLOR,
		}
	}

	/// A general-purpose tinted decal with neutral flat normal and moderate edge softness.
	#[must_use]
	pub const fn tint(color: [f32; 3], roughness: f32) -> Self {
		Self::Tint {
			color,
			roughness,
			normal_strength: 0.0,
			softness: DEFAULT_TINT_SOFTNESS,
		}
	}
}

/// A projected surface decal with oriented projection bounds and grazing fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceMark {
	/// World-space or model-local anchor transform.
	pub anchor: MarkAnchor,
	/// Visual and physical behavior of the mark.
	pub kind: MarkKind,
	/// Projection box half-extents `(half_width, half_height, half_depth)` in
	/// anchor-local units.
	pub half_extents: Vec3,
	/// Overall opacity in `[0.0, 1.0]`.
	pub opacity: f32,
	/// Grazing-angle cosine threshold in `[0.0, 0.96]`. Surfaces whose geometric
	/// normal has `dot(surface_normal, mark_normal) <= angle_fade` fade out
	/// cleanly so marks never smear across orthogonal corners.
	pub angle_fade: f32,
	/// Layering order: lower values draw first, higher values draw on top.
	pub sort_order: i16,
	/// Per-mark secondary variation seed.
	pub seed: u32,
}

impl SurfaceMark {
	/// Creates a surface mark with `opacity = 1.0`, `angle_fade = 0.35`,
	/// `sort_order = 0`, and `seed = 0`.
	#[must_use]
	pub const fn new(anchor: MarkAnchor, kind: MarkKind, half_extents: Vec3) -> Self {
		Self {
			anchor,
			kind,
			half_extents,
			opacity: 1.0,
			angle_fade: DEFAULT_ANGLE_FADE,
			sort_order: 0,
			seed: 0,
		}
	}

	/// Sets overall opacity multiplier (`[0.0, 1.0]`).
	#[must_use]
	pub const fn with_opacity(mut self, opacity: f32) -> Self {
		self.opacity = opacity;
		self
	}

	/// Sets grazing-angle cosine fade threshold (`[0.0, 0.96]`).
	#[must_use]
	pub const fn with_angle_fade(mut self, angle_fade: f32) -> Self {
		self.angle_fade = angle_fade;
		self
	}

	/// Sets deterministic draw layering order.
	#[must_use]
	pub const fn with_sort_order(mut self, sort_order: i16) -> Self {
		self.sort_order = sort_order;
		self
	}

	/// Sets secondary variation seed.
	#[must_use]
	pub const fn with_seed(mut self, seed: u32) -> Self {
		self.seed = seed;
		self
	}
}

/// Tier budget capping concurrent active surface marks per frame.
///
/// When more marks are in view than the cap allows, the ones nearest the camera
/// are drawn. WebGL2 and other GPUs without fragment storage buffers never draw
/// more than [`MAX_SURFACE_MARKS_MOBILE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceMarkBudget {
	/// Maximum active marks rendered per frame (capped at [`MAX_SURFACE_MARKS`]).
	pub max_marks: usize,
}

impl Default for SurfaceMarkBudget {
	fn default() -> Self {
		Self::desktop()
	}
}

impl SurfaceMarkBudget {
	/// Desktop quality cap ([`MAX_SURFACE_MARKS_DESKTOP`], 128 marks).
	#[must_use]
	pub const fn desktop() -> Self {
		Self {
			max_marks: MAX_SURFACE_MARKS_DESKTOP,
		}
	}

	/// Mobile / constrained quality cap ([`MAX_SURFACE_MARKS_MOBILE`], 32 marks).
	#[must_use]
	pub const fn mobile() -> Self {
		Self {
			max_marks: MAX_SURFACE_MARKS_MOBILE,
		}
	}

	/// Custom active mark cap, clamped to `0..=MAX_SURFACE_MARKS`.
	#[must_use]
	pub const fn with_cap(max_marks: usize) -> Self {
		Self {
			max_marks: if max_marks > MAX_SURFACE_MARKS {
				MAX_SURFACE_MARKS
			} else {
				max_marks
			},
		}
	}
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MarkEntry {
	pub handle: MarkHandle,
	pub order: u64,
	pub mark: SurfaceMark,
}

/// Retained collection of [`SurfaceMark`]s owned by [`World`].
#[derive(Debug, Default)]
pub(crate) struct WorldMarks {
	pub entries: Vec<MarkEntry>,
	next_id: u64,
	budget: SurfaceMarkBudget,
}

impl WorldMarks {
	pub fn add(&mut self, mark: SurfaceMark) -> MarkHandle {
		self.next_id = self.next_id.wrapping_add(1).max(1);
		let handle = MarkHandle(self.next_id);

		if self.entries.len() >= MAX_WORLD_MARKS {
			self.entries.remove(0);
		}

		self.entries.push(MarkEntry {
			handle,
			order: self.next_id,
			mark,
		});

		handle
	}

	pub fn update(&mut self, handle: MarkHandle, mark: SurfaceMark) -> bool {
		let Some(entry) = self.entries.iter_mut().find(|entry| entry.handle == handle) else {
			return false;
		};

		entry.mark = mark;

		true
	}

	pub fn remove(&mut self, handle: MarkHandle) -> bool {
		let Some(pos) = self.entries.iter().position(|entry| entry.handle == handle) else {
			return false;
		};

		self.entries.remove(pos);

		true
	}

	pub fn clear(&mut self) {
		self.entries.clear();
	}

	pub fn set_slice(&mut self, marks: &[SurfaceMark]) {
		self.entries.clear();
		let start = marks.len().saturating_sub(MAX_WORLD_MARKS);

		for &mark in &marks[start..] {
			self.next_id = self.next_id.wrapping_add(1).max(1);
			self.entries.push(MarkEntry {
				handle: MarkHandle(self.next_id),
				order: self.next_id,
				mark,
			});
		}
	}

	pub fn set_budget(&mut self, budget: SurfaceMarkBudget) {
		let clamped = SurfaceMarkBudget::with_cap(budget.max_marks);

		if self.budget != clamped {
			self.budget = clamped;
		}
	}

	pub fn budget(&self) -> SurfaceMarkBudget {
		self.budget
	}

	pub fn len(&self) -> usize {
		self.entries.len()
	}

	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	pub fn iter(&self) -> impl Iterator<Item = &SurfaceMark> {
		self.entries.iter().map(|entry| &entry.mark)
	}
}

/// Packed GPU representation of one active surface mark (`192` bytes, std140 & std430 identical).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuMark {
	pub box_r0: [f32; 4],
	pub box_r1: [f32; 4],
	pub box_r2: [f32; 4],
	pub inv_r0: [f32; 4],
	pub inv_r1: [f32; 4],
	pub inv_r2: [f32; 4],
	pub normal_fade: [f32; 4],
	pub tangent_opacity: [f32; 4],
	pub params: [f32; 4],
	pub color_a: [f32; 4],
	pub color_b: [f32; 4],
	pub kind_seed: [u32; 4],
}

/// Per-view inverse projection matrix (`MARK_VIEW_STRIDE` = 256 B aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MarkViewUniform {
	pub inv_view_proj: [[f32; 4]; 4],
}

const _: () = {
	assert!(size_of::<GpuMark>() == 192);
	assert!(size_of::<MarkViewUniform>() <= MARK_VIEW_STRIDE as usize);
	assert!(MAX_COMPAT_MARKS * size_of::<GpuMark>() <= 16_384);
};

struct PackedKind {
	params: [f32; 4],
	color_a: [f32; 3],
	color_b: [f32; 3],
	kind_seed: [u32; 4],
	tight_xy: f32,
}

struct ObbFrame {
	box_to_world: Mat4,
	world_to_obb: Mat4,
	world_normal: Vec3,
	world_tangent: Vec3,
	handedness: f32,
	aspect: f32,
	bounds: Aabb,
	world_pos: Vec3,
}

fn finite_clamp(value: f32, low: f32, high: f32) -> Option<f32> {
	value.is_finite().then(|| value.clamp(low, high))
}

fn finite_rgb(rgb: [f32; 3]) -> Option<[f32; 3]> {
	rgb.iter()
		.all(|channel| channel.is_finite())
		.then(|| rgb.map(|channel| channel.clamp(0.0, MAX_LINEAR_RGB)))
}

fn fallback_axis(normal: Vec3) -> Vec3 {
	if normal.z.abs() < COLLINEAR_Z_LIMIT {
		Vec3::Z
	} else {
		Vec3::X
	}
}

/// Constructs an orthonormal right-handed `(tangent, bitangent, normal)` basis
/// from possibly unnormalized or collinear inputs.
fn orthonormal_basis(normal: Vec3, tangent: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
	if !normal.is_finite() || !tangent.is_finite() {
		return None;
	}

	let unit_n = normal.try_normalize()?;
	let proj_t = tangent - unit_n * tangent.dot(unit_n);
	let unit_t = proj_t
		.try_normalize()
		.unwrap_or_else(|| unit_n.cross(fallback_axis(unit_n)).normalize());
	let unit_b = unit_n.cross(unit_t);

	Some((unit_t, unit_b, unit_n))
}

/// Resolves a mark anchor's `(world_transform, local_pos, local_n, local_t)`.
fn resolve_anchor(world: &World, anchor: MarkAnchor) -> Option<(Mat4, Vec3, Vec3, Vec3)> {
	match anchor {
		MarkAnchor::World {
			position,
			normal,
			tangent,
		} => Some((Mat4::IDENTITY, position, normal, tangent)),
		MarkAnchor::Model {
			node: id,
			part,
			local_position,
			local_normal,
			local_tangent,
		} => {
			let node = world.nodes.get(&id)?;

			if node.hidden {
				return None;
			}

			let matrix = resolve_node_matrix(node, part)?;

			Some((matrix, local_position, local_normal, local_tangent))
		}
	}
}

fn resolve_node_matrix(node: &crate::world::Node, part: Option<usize>) -> Option<Mat4> {
	let Some(part) = part else {
		let is_loading = node
			.instance
			.as_ref()
			.is_some_and(|instance| instance.asset.is_none());

		return (!is_loading).then_some(node.world);
	};
	let instance = node.instance.as_ref()?;
	instance.asset.as_ref()?;

	if instance.hidden.get(part).copied().unwrap_or(true) {
		return None;
	}

	instance.world.get(part).copied()
}

/// Packs kind-specific parameters; returns `None` when visual effect is zero.
fn pack_kind(kind: MarkKind, mark_seed: u32) -> Option<PackedKind> {
	match kind {
		MarkKind::WetPrint { wetness, depth } => {
			let wetness = finite_clamp(wetness, 0.0, 1.0)?;
			let depth = finite_clamp(depth, 0.0, 1.0)?;

			if wetness <= MIN_ACTIVE_WEIGHT && depth <= MIN_ACTIVE_WEIGHT {
				return None;
			}

			Some(PackedKind {
				params: [wetness, depth, 0.0, 0.0],
				color_a: [0.0; 3],
				color_b: [0.0; 3],
				kind_seed: [KIND_WET_PRINT, mark_seed, mark_seed, 1],
				tight_xy: 1.0,
			})
		}
		MarkKind::Crack {
			growth,
			seed,
			depth,
		} => {
			let growth = finite_clamp(growth, 0.0, 1.0)?;
			let depth = finite_clamp(depth, 0.0, 1.0)?;

			if growth <= MIN_ACTIVE_WEIGHT {
				return None;
			}

			let tight_xy =
				(growth * CRACK_TIGHT_SLOPE + CRACK_TIGHT_MIN).clamp(CRACK_TIGHT_MIN, 1.0);
			Some(PackedKind {
				params: [growth, depth, 0.0, 0.0],
				color_a: [0.0; 3],
				color_b: [0.0; 3],
				kind_seed: [KIND_CRACK, seed, mark_seed, 0],
				tight_xy,
			})
		}
		MarkKind::BareLattice {
			growth,
			seed,
			lattice_color,
			lip_color,
		} => {
			let growth = finite_clamp(growth, 0.0, 1.0)?;
			let lattice = finite_rgb(lattice_color)?;
			let lip = finite_rgb(lip_color)?;

			if growth <= MIN_ACTIVE_WEIGHT {
				return None;
			}

			let tight_xy =
				(growth * LATTICE_TIGHT_SLOPE + LATTICE_TIGHT_MIN).clamp(LATTICE_TIGHT_MIN, 1.0);
			Some(PackedKind {
				params: [growth, 0.0, 0.0, 0.0],
				color_a: lattice,
				color_b: lip,
				kind_seed: [KIND_BARE_LATTICE, seed, mark_seed, 0],
				tight_xy,
			})
		}
		MarkKind::Tint {
			color,
			roughness,
			normal_strength,
			softness,
		} => Some(PackedKind {
			params: [
				finite_clamp(roughness, MIN_ROUGHNESS, 1.0)?,
				finite_clamp(normal_strength, -1.0, 1.0)?,
				finite_clamp(softness, 0.0, 1.0)?,
				0.0,
			],
			color_a: finite_rgb(color)?,
			color_b: [0.0; 3],
			kind_seed: [KIND_TINT, mark_seed, mark_seed, 1],
			tight_xy: 1.0,
		}),
	}
}

/// Computes the world OBB matrices, cofactor normal, tangent frame, and bounds.
fn build_obb_frame(
	world_mat: Mat4,
	local_pos: Vec3,
	local_n: Vec3,
	local_t: Vec3,
	half_extents: Vec3,
	tight_xy: f32,
) -> Option<ObbFrame> {
	if !local_pos.is_finite() || !world_mat.is_finite() {
		return None;
	}

	let (local_x, local_y, local_z) = orthonormal_basis(local_n, local_t)?;
	let linear = Mat3::from_mat4(world_mat);
	let det_linear = linear.determinant();

	if !det_linear.is_finite() || det_linear.abs() < MIN_DETERMINANT {
		return None;
	}

	let world_pos = world_mat.transform_point3(local_pos);
	let axis_x = linear * (local_x * half_extents.x);
	let axis_y = linear * (local_y * half_extents.y);
	let axis_z = linear * (local_z * half_extents.z);
	let obb_to_world = Mat4::from_cols(
		axis_x.extend(0.0),
		axis_y.extend(0.0),
		axis_z.extend(0.0),
		world_pos.extend(1.0),
	);
	let obb_det = obb_to_world.determinant();

	if !obb_det.is_finite() || obb_det.abs() < MIN_OBB_DETERMINANT {
		return None;
	}

	let world_to_obb = obb_to_world.inverse();

	if !world_to_obb.is_finite() {
		return None;
	}

	let world_normal = (axis_x.cross(axis_y) * det_linear.signum()).try_normalize()?;
	let proj_x = axis_x - world_normal * axis_x.dot(world_normal);
	let world_tangent = proj_x.try_normalize().or_else(|| {
		world_normal
			.cross(fallback_axis(world_normal))
			.try_normalize()
	})?;
	let handedness = if world_normal.cross(world_tangent).dot(axis_y) < 0.0 {
		-1.0_f32
	} else {
		1.0_f32
	};

	let box_x = axis_x * if obb_det < 0.0 { -tight_xy } else { tight_xy };
	let box_y = axis_y * tight_xy;
	let box_to_world = Mat4::from_cols(
		box_x.extend(0.0),
		box_y.extend(0.0),
		axis_z.extend(0.0),
		world_pos.extend(1.0),
	);
	let extent = box_x.abs() + box_y.abs() + axis_z.abs();
	let aspect =
		(axis_x.length() / axis_y.length().max(MIN_EXTENT_M)).clamp(MIN_ASPECT, MAX_ASPECT);

	Some(ObbFrame {
		box_to_world,
		world_to_obb,
		world_normal,
		world_tangent,
		handedness,
		aspect,
		bounds: Aabb {
			min: world_pos - extent,
			max: world_pos + extent,
		},
		world_pos,
	})
}

/// Resolves, sanitizes, and builds one [`GpuMark`] and its world-space AABB.
pub(crate) fn resolve_single_mark(
	world: &World,
	mark: &SurfaceMark,
) -> Option<(GpuMark, Aabb, Vec3)> {
	let opacity = finite_clamp(mark.opacity, 0.0, 1.0)?;

	if opacity <= MIN_ACTIVE_WEIGHT {
		return None;
	}

	let angle_fade = finite_clamp(mark.angle_fade, 0.0, MAX_ANGLE_FADE)?;
	let extents = mark.half_extents;

	if !extents.is_finite()
		|| extents.x <= MIN_EXTENT_M
		|| extents.y <= MIN_EXTENT_M
		|| extents.z <= MIN_EXTENT_M
	{
		return None;
	}

	let packed = pack_kind(mark.kind, mark.seed)?;
	let (world_mat, local_pos, local_n, local_t) = resolve_anchor(world, mark.anchor)?;
	let frame = build_obb_frame(
		world_mat,
		local_pos,
		local_n,
		local_t,
		extents,
		packed.tight_xy,
	)?;

	let gpu = GpuMark {
		box_r0: frame.box_to_world.row(0).to_array(),
		box_r1: frame.box_to_world.row(1).to_array(),
		box_r2: frame.box_to_world.row(2).to_array(),
		inv_r0: frame.world_to_obb.row(0).to_array(),
		inv_r1: frame.world_to_obb.row(1).to_array(),
		inv_r2: frame.world_to_obb.row(2).to_array(),
		normal_fade: [
			frame.world_normal.x,
			frame.world_normal.y,
			frame.world_normal.z,
			angle_fade,
		],
		tangent_opacity: [
			frame.world_tangent.x,
			frame.world_tangent.y,
			frame.world_tangent.z,
			opacity,
		],
		params: packed.params,
		color_a: [
			packed.color_a[0],
			packed.color_a[1],
			packed.color_a[2],
			frame.aspect,
		],
		color_b: [
			packed.color_b[0],
			packed.color_b[1],
			packed.color_b[2],
			frame.handedness,
		],
		kind_seed: packed.kind_seed,
	};

	Some((gpu, frame.bounds, frame.world_pos))
}

#[cfg(test)]
mod tests {
	use glam::Quat;
	use glam::Vec4;

	use super::*;
	use crate::protocol::Op;
	use crate::protocol::Transform;

	const MISSING_NODE_ID: u32 = 999;
	const OVERSIZED_CAP: usize = 9999;
	const TEST_NODE_ID: u32 = 7;
	const TEST_SEED: u32 = 42;
	const TOLERANCE: f32 = 1.0e-4;

	#[test]
	fn sanitization_rejects_nan_inf_zero_extents_and_zero_growth() {
		let world = World::new();
		let valid_anchor = MarkAnchor::world(Vec3::ZERO, Vec3::Y, Vec3::X);
		let unit_box = Vec3::splat(0.5);

		let bad_cases = [
			SurfaceMark::new(
				MarkAnchor::world(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Y, Vec3::X),
				MarkKind::wet_print(0.8),
				unit_box,
			),
			SurfaceMark::new(
				valid_anchor,
				MarkKind::wet_print(0.8),
				Vec3::new(0.0, 0.5, 0.5),
			),
			SurfaceMark::new(
				valid_anchor,
				MarkKind::wet_print(0.8),
				Vec3::new(-0.2, 0.5, 0.5),
			),
			SurfaceMark::new(
				valid_anchor,
				MarkKind::wet_print(0.8),
				Vec3::new(f32::INFINITY, 0.5, 0.5),
			),
			SurfaceMark::new(valid_anchor, MarkKind::wet_print(0.8), unit_box).with_opacity(0.0),
			SurfaceMark::new(valid_anchor, MarkKind::crack(0.0, TEST_SEED, 0.8), unit_box),
			SurfaceMark::new(
				valid_anchor,
				MarkKind::bare_lattice(0.0, TEST_SEED),
				unit_box,
			),
			SurfaceMark::new(
				valid_anchor,
				MarkKind::crack(f32::NAN, TEST_SEED, 0.8),
				unit_box,
			),
			SurfaceMark::new(
				MarkAnchor::model(NodeId(MISSING_NODE_ID), Vec3::ZERO, Vec3::Y, Vec3::X),
				MarkKind::crack(0.6, 1, 0.8),
				unit_box,
			),
		];

		for (idx, mark) in bad_cases.iter().enumerate() {
			assert!(
				resolve_single_mark(&world, mark).is_none(),
				"case {idx} should be skipped safely"
			);
		}
	}

	#[test]
	fn model_anchor_tracks_translation_rotation_and_scale_without_drift() {
		let mut world = World::new();
		let rot = Quat::from_axis_angle(Vec3::new(0.2, 0.9, -0.3).normalize(), 1.25);
		let scale = Vec3::new(1.5, 0.8, 2.0);
		let translation = Vec3::new(3.0, -1.5, 4.2);

		world.apply([
			Op::Spawn {
				node: NodeId(TEST_NODE_ID),
				asset: None,
				parent: None,
			},
			Op::SetTransform {
				node: NodeId(TEST_NODE_ID),
				transform: Transform {
					translation: translation.to_array(),
					rotation: rot.to_array(),
					scale: scale.to_array(),
				},
			},
		]);
		world.advance(0.0);

		let local_pos = Vec3::new(0.25, 0.5, 0.1);
		let half_extents = Vec3::new(0.3, 0.2, 0.15);
		let mark = SurfaceMark::new(
			MarkAnchor::model(NodeId(TEST_NODE_ID), local_pos, Vec3::Z, Vec3::X),
			MarkKind::crack(1.0, TEST_SEED, 0.9),
			half_extents,
		);

		let (gpu, _, world_center) = resolve_single_mark(&world, &mark).expect("valid model mark");
		let model_mat = Mat4::from_scale_rotation_translation(scale, rot, translation);
		let expected_center = model_mat.transform_point3(local_pos);
		assert!((world_center - expected_center).length() < TOLERANCE);

		let test_local =
			local_pos + Vec3::X * (0.5 * half_extents.x) + Vec3::Y * (-0.4 * half_extents.y);
		let point = model_mat.transform_point3(test_local).extend(1.0);
		let local_u = Vec4::from(gpu.inv_r0).dot(point);
		let local_v = Vec4::from(gpu.inv_r1).dot(point);
		let local_w = Vec4::from(gpu.inv_r2).dot(point);

		assert!((local_u - 0.5).abs() < TOLERANCE, "local_u={local_u}");
		assert!((local_v - (-0.4)).abs() < TOLERANCE, "local_v={local_v}");
		assert!(local_w.abs() < TOLERANCE, "local_w={local_w}");
	}

	#[test]
	fn budget_clamps_to_desktop_and_mobile_caps() {
		assert_eq!(
			SurfaceMarkBudget::desktop().max_marks,
			MAX_SURFACE_MARKS_DESKTOP
		);
		assert_eq!(
			SurfaceMarkBudget::mobile().max_marks,
			MAX_SURFACE_MARKS_MOBILE
		);
		assert_eq!(
			SurfaceMarkBudget::with_cap(OVERSIZED_CAP).max_marks,
			MAX_SURFACE_MARKS
		);
		assert_eq!(SurfaceMarkBudget::with_cap(0).max_marks, 0);
	}
}
