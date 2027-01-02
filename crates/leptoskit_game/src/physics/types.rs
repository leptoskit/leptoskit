//! Public rigid-body, collider, compound-shape, and configuration types,
//! together with exact volume, center-of-mass, inertia tensor, and AABB math.

use std::sync::Arc;

use glam::Mat3;
use glam::Quat;
use glam::Vec3;

use crate::ecs::Entity;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Minimum allowed dynamic mass in kilograms.
pub(crate) const MIN_BODY_MASS: f32 = 1.0e-3;
/// Minimum allowed primitive dimension in meters.
pub(crate) const MIN_SHAPE_EXTENT: f32 = 1.0e-4;
/// Minimum allowed principal moment of inertia in kg·m².
const MIN_INERTIA: f32 = 1.0e-5;
/// Determinant floor below which a 3×3 inertia matrix is treated as singular.
const SINGULAR_DET: f32 = 1.0e-12;
/// Half-extent used for bounding infinite planes in broadphase snapshots.
const PLANE_AABB_EXTENT: f32 = 1.0e6;
/// Solid sphere moment-of-inertia factor (`2/5`).
const SPHERE_INERTIA_FACTOR: f32 = 0.4;
/// Solid sphere volume factor (`4/3 * pi`).
const SPHERE_VOLUME_FACTOR: f32 = 4.0 * std::f32::consts::FRAC_PI_3;
/// Full-size factor converting half-extents to box edge lengths (`2 * 2 * 2`).
const BOX_VOLUME_FACTOR: f32 = 8.0;
/// Solid box moment-of-inertia factor in terms of half-extents (`1/3`).
const BOX_INERTIA_FACTOR: f32 = 1.0 / 3.0;
/// Cylinder axial inertia factor (`1/2`).
const CYLINDER_AXIAL_FACTOR: f32 = 0.5;
/// Cylinder transverse length factor (`1/3` of `half_height²` = `1/12 * (2h)²`).
const CYLINDER_HEIGHT_FACTOR: f32 = 1.0 / 3.0;
/// Cylinder transverse radius factor (`1/4`).
const CYLINDER_RADIUS_FACTOR: f32 = 0.25;
/// Hemisphere Steiner coupling factor (`3/4 * h * r`).
const HEMISPHERE_COUPLING_FACTOR: f32 = 0.75;
/// Default linear damping per second for dynamic bodies.
const DEFAULT_LINEAR_DAMPING: f32 = 0.05;
/// Default angular damping per second for dynamic bodies.
const DEFAULT_ANGULAR_DAMPING: f32 = 0.1;
/// Default restitution coefficient.
const DEFAULT_RESTITUTION: f32 = 0.2;
/// Default Coulomb friction coefficient for dynamic/kinematic bodies.
const DEFAULT_FRICTION: f32 = 0.5;
/// Default Coulomb friction coefficient for static bodies.
const DEFAULT_STATIC_FRICTION: f32 = 0.6;
/// Default world gravitational acceleration along `-Y` (m/s²).
const DEFAULT_GRAVITY_Y: f32 = -9.81;
/// Default sequential impulse velocity iterations per substep.
const DEFAULT_SOLVER_ITERATIONS: u32 = 8;
/// Default physics substeps per fixed update tick.
const DEFAULT_SUBSTEPS: u32 = 2;
/// Default broadphase grid cell size in meters.
const DEFAULT_CELL_SIZE: f32 = 4.0;
/// Default character controller capsule radius.
const DEFAULT_CHAR_RADIUS: f32 = 0.35;
/// Default character controller cylinder half-height.
const DEFAULT_CHAR_HALF_HEIGHT: f32 = 0.55;
/// Default character controller auto step-up height.
const DEFAULT_CHAR_STEP_HEIGHT: f32 = 0.35;
/// Default character controller separation skin width.
const DEFAULT_CHAR_SKIN_WIDTH: f32 = 0.01;

/// Rigid-body motion class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
	/// Simulated by gravity, forces, impulses, and collision responses.
	#[default]
	Dynamic,
	/// Driven directly by gameplay/controller code; pushes dynamic bodies.
	Kinematic,
	/// Immovable world geometry (floors, walls, terrain).
	Static,
}

/// 3D rigid body dynamics component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidBody {
	/// Simulation type (`Dynamic`, `Kinematic`, or `Static`).
	pub kind: BodyKind,
	/// World-space linear velocity (m/s).
	pub linear_velocity: Vec3,
	/// World-space angular velocity (rad/s).
	pub angular_velocity: Vec3,
	/// Accumulated linear force cleared after each physics step (N).
	pub force: Vec3,
	/// Body mass in kilograms (ignored for `Kinematic` / `Static`).
	pub mass: f32,
	/// Exponential linear velocity damping per second.
	pub linear_damping: f32,
	/// Exponential angular velocity damping per second.
	pub angular_damping: f32,
	/// Multiplier on world gravity (`0.0` floats, `1.0` standard).
	pub gravity_scale: f32,
	/// Coefficient of restitution (`0.0` inelastic .. `1.0` perfectly bouncy).
	pub restitution: f32,
	/// Coulomb friction coefficient (`0.0` ice .. `1.0+` rubber).
	pub friction: f32,
	/// Disables angular rotation from collisions (useful for characters/crates).
	pub lock_rotation: bool,
}

impl Default for RigidBody {
	fn default() -> Self {
		Self::dynamic(1.0)
	}
}

impl RigidBody {
	/// Creates a dynamic rigid body with `mass` kg.
	#[must_use]
	pub fn dynamic(mass: f32) -> Self {
		Self {
			kind: BodyKind::Dynamic,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: mass.max(MIN_BODY_MASS),
			linear_damping: DEFAULT_LINEAR_DAMPING,
			angular_damping: DEFAULT_ANGULAR_DAMPING,
			gravity_scale: 1.0,
			restitution: DEFAULT_RESTITUTION,
			friction: DEFAULT_FRICTION,
			lock_rotation: false,
		}
	}

	/// Creates a kinematic rigid body (infinite mass, script-driven).
	#[must_use]
	pub const fn kinematic() -> Self {
		Self {
			kind: BodyKind::Kinematic,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: 0.0,
			linear_damping: 0.0,
			angular_damping: 0.0,
			gravity_scale: 0.0,
			restitution: 0.0,
			friction: DEFAULT_FRICTION,
			lock_rotation: true,
		}
	}

	/// Creates an immovable static body.
	#[must_use]
	pub const fn static_body() -> Self {
		Self {
			kind: BodyKind::Static,
			linear_velocity: Vec3::ZERO,
			angular_velocity: Vec3::ZERO,
			force: Vec3::ZERO,
			mass: 0.0,
			linear_damping: 0.0,
			angular_damping: 0.0,
			gravity_scale: 0.0,
			restitution: DEFAULT_RESTITUTION,
			friction: DEFAULT_STATIC_FRICTION,
			lock_rotation: true,
		}
	}

	/// Inverse mass (`0.0` for static and kinematic bodies).
	#[inline]
	#[must_use]
	pub fn inv_mass(&self) -> f32 {
		match self.kind {
			BodyKind::Dynamic => 1.0 / self.mass.max(MIN_BODY_MASS),
			BodyKind::Kinematic | BodyKind::Static => 0.0,
		}
	}

	/// Applies an instantaneous linear impulse (`Δv = impulse / mass`).
	pub fn apply_impulse(&mut self, impulse: Vec3) {
		if self.kind == BodyKind::Dynamic {
			self.linear_velocity += impulse * self.inv_mass();
		}
	}

	/// Accumulates a continuous world-space force for the next physics step.
	pub fn apply_force(&mut self, force: Vec3) {
		if self.kind == BodyKind::Dynamic {
			self.force += force;
		}
	}
}

/// Collision primitive shape in local body space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColliderShape {
	/// Sphere centered at offset with `radius`.
	Sphere {
		/// Sphere radius in meters.
		radius: f32,
	},
	/// Oriented box centered at offset with `half_extents`.
	Box {
		/// Half-size along local X, Y, Z.
		half_extents: Vec3,
	},
	/// Vertical Y-axis capsule (`total_height = 2 * (half_height + radius)`).
	Capsule {
		/// Hemisphere radius.
		radius: f32,
		/// Half-length of central cylindrical segment.
		half_height: f32,
	},
	/// Infinite half-space plane `dot(p, normal) <= offset`.
	Plane {
		/// Outward unit normal.
		normal: Vec3,
		/// Signed plane offset along `normal`.
		offset: f32,
	},
}

/// Collision geometry and layer filtering component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
	/// Collision primitive shape.
	pub shape: ColliderShape,
	/// Local offset relative to [`Transform3d::translation`](crate::Transform3d::translation).
	pub offset: Vec3,
	/// Sensors emit [`CollisionEvent`] without applying impulse responses.
	pub is_sensor: bool,
	/// Bitmask identifying which collision layers this collider belongs to.
	pub layer: u32,
	/// Bitmask selecting which collision layers this collider interacts with.
	pub mask: u32,
}

impl Collider {
	/// Creates a sphere collider on layer 1 colliding with all layers.
	#[must_use]
	pub fn sphere(radius: f32) -> Self {
		Self::from_shape(ColliderShape::Sphere {
			radius: radius.max(MIN_SHAPE_EXTENT),
		})
	}

	/// Creates a box collider from `half_extents`.
	#[must_use]
	pub fn cuboid(half_extents: Vec3) -> Self {
		Self::from_shape(ColliderShape::Box {
			half_extents: half_extents.max(Vec3::splat(MIN_SHAPE_EXTENT)),
		})
	}

	/// Creates a vertical capsule collider.
	#[must_use]
	pub fn capsule(radius: f32, half_height: f32) -> Self {
		Self::from_shape(ColliderShape::Capsule {
			radius: radius.max(MIN_SHAPE_EXTENT),
			half_height: half_height.max(0.0),
		})
	}

	/// Creates an infinite static ground/wall half-space plane.
	#[must_use]
	pub fn plane(normal: Vec3, offset: f32) -> Self {
		Self::from_shape(ColliderShape::Plane {
			normal: normal.normalize_or(Vec3::Y),
			offset,
		})
	}

	/// Wraps a [`ColliderShape`] with default layer filtering.
	#[must_use]
	pub const fn from_shape(shape: ColliderShape) -> Self {
		Self {
			shape,
			offset: Vec3::ZERO,
			is_sensor: false,
			layer: 1,
			mask: u32::MAX,
		}
	}

	/// Marks this collider as a trigger sensor (reports overlaps without impulses).
	#[must_use]
	pub const fn sensor(mut self) -> Self {
		self.is_sensor = true;
		self
	}

	/// Returns whether two layer/mask pairs interact.
	#[inline]
	pub(crate) const fn layers_interact(
		layer_a: u32,
		mask_a: u32,
		layer_b: u32,
		mask_b: u32,
	) -> bool {
		(layer_a & mask_b) != 0 && (layer_b & mask_a) != 0
	}
}

/// One primitive sub-shape attached rigidly to a [`CompoundCollider`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompoundPart {
	/// Primitive shape of this piece (planes are ignored inside compounds).
	pub shape: ColliderShape,
	/// Position in the owning entity's local frame.
	pub offset: Vec3,
	/// Orientation in the owning entity's local frame.
	pub rotation: Quat,
	/// Relative mass weight; values `<= 0.0` fall back to geometric volume.
	pub mass_weight: f32,
}

impl CompoundPart {
	/// Creates a compound sub-shape at `offset` with identity local rotation
	/// and volume-proportional mass weighting.
	#[must_use]
	pub const fn new(shape: ColliderShape, offset: Vec3) -> Self {
		Self {
			shape,
			offset,
			rotation: Quat::IDENTITY,
			mass_weight: 0.0,
		}
	}

	/// Creates a cuboid sub-shape at `offset`.
	#[must_use]
	pub fn cuboid(half_extents: Vec3, offset: Vec3) -> Self {
		Self::new(
			ColliderShape::Box {
				half_extents: half_extents.max(Vec3::splat(MIN_SHAPE_EXTENT)),
			},
			offset,
		)
	}

	/// Creates a sphere sub-shape at `offset`.
	#[must_use]
	pub fn sphere(radius: f32, offset: Vec3) -> Self {
		Self::new(
			ColliderShape::Sphere {
				radius: radius.max(MIN_SHAPE_EXTENT),
			},
			offset,
		)
	}

	/// Creates a capsule sub-shape at `offset`.
	#[must_use]
	pub fn capsule(radius: f32, half_height: f32, offset: Vec3) -> Self {
		Self::new(
			ColliderShape::Capsule {
				radius: radius.max(MIN_SHAPE_EXTENT),
				half_height: half_height.max(0.0),
			},
			offset,
		)
	}

	/// Sets the local orientation of this sub-shape.
	#[must_use]
	pub fn with_rotation(mut self, rotation: Quat) -> Self {
		self.rotation = if rotation.length_squared() > 0.0 {
			rotation.normalize()
		} else {
			Quat::IDENTITY
		};
		self
	}

	/// Sets an explicit relative mass weight for center-of-mass and inertia
	/// tensor calculation.
	#[must_use]
	pub fn with_mass_weight(mut self, mass_weight: f32) -> Self {
		self.mass_weight = mass_weight.max(0.0);
		self
	}

	/// Effective mass weight used when distributing total body mass across parts.
	pub(crate) fn effective_weight(&self) -> f32 {
		if self.mass_weight > 0.0 {
			self.mass_weight
		} else {
			shape_volume(self.shape).max(MIN_INERTIA)
		}
	}
}

/// Multi-shape rigid collider component composed of primitive [`CompoundPart`]s
/// in entity-local space (for furniture, stools, chairs, vessels, or tools).
#[derive(Debug, Clone, PartialEq)]
pub struct CompoundCollider {
	/// Rigidly attached sub-shapes in entity-local coordinates.
	pub parts: Arc<[CompoundPart]>,
	/// Sensors emit [`CollisionEvent`] without applying impulse responses.
	pub is_sensor: bool,
	/// Collision layer bitmask.
	pub layer: u32,
	/// Collision interaction mask.
	pub mask: u32,
}

impl CompoundCollider {
	/// Builds a compound collider from an iterator of [`CompoundPart`]s.
	#[must_use]
	pub fn new(parts: impl IntoIterator<Item = CompoundPart>) -> Self {
		let filtered: Vec<CompoundPart> = parts
			.into_iter()
			.filter(|part| !matches!(part.shape, ColliderShape::Plane { .. }))
			.collect();
		Self {
			parts: Arc::from(filtered),
			is_sensor: false,
			layer: 1,
			mask: u32::MAX,
		}
	}

	/// Marks this compound collider as a trigger sensor.
	#[must_use]
	pub const fn sensor(mut self) -> Self {
		self.is_sensor = true;
		self
	}

	/// Assigns custom collision layer and mask bitmasks.
	#[must_use]
	pub const fn on_layers(mut self, layer: u32, mask: u32) -> Self {
		self.layer = layer;
		self.mask = mask;
		self
	}

	/// Entity-local center of mass computed from part weights (or geometric
	/// volumes when weights are unset).
	#[must_use]
	pub fn center_of_mass(&self) -> Vec3 {
		compound_center_of_mass(&self.parts)
	}

	/// Entity-local 3×3 rotational inertia tensor about [`Self::center_of_mass`]
	/// for a rigid body of total mass `mass` kg, computed via the parallel axis
	/// theorem.
	#[must_use]
	pub fn inertia_tensor(&self, mass: f32) -> Mat3 {
		let local_com = self.center_of_mass();
		compound_inertia_tensor(&self.parts, mass.max(MIN_BODY_MASS), local_com)
	}
}

/// Global physics simulation settings resource stored in [`World`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsConfig {
	/// World gravity vector (default `[0, -9.81, 0]` m/s²).
	pub gravity: Vec3,
	/// Sequential impulse velocity solver iterations per substep.
	pub solver_iterations: u32,
	/// Number of fixed substeps per fixed update tick.
	pub substeps: u32,
	/// Broadphase spatial-hash grid cell size in meters.
	pub cell_size: f32,
}

impl Default for PhysicsConfig {
	fn default() -> Self {
		Self {
			gravity: Vec3::new(0.0, DEFAULT_GRAVITY_Y, 0.0),
			solver_iterations: DEFAULT_SOLVER_ITERATIONS,
			substeps: DEFAULT_SUBSTEPS,
			cell_size: DEFAULT_CELL_SIZE,
		}
	}
}

/// Contact event emitted into `Events<CollisionEvent>` whenever two colliders touch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionEvent {
	/// First entity in the contact pair.
	pub entity_a: Entity,
	/// Second entity in the contact pair.
	pub entity_b: Entity,
	/// World-space contact point.
	pub point: Vec3,
	/// Unit contact normal pointing from `entity_a` toward `entity_b`.
	pub normal: Vec3,
	/// Overlap penetration depth in meters.
	pub penetration: f32,
	/// True if either collider was marked `is_sensor`.
	pub is_sensor: bool,
}

/// Result of a physics raycast or sphere-cast query.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsRaycastHit {
	/// Hit entity.
	pub entity: Entity,
	/// Distance along ray from origin.
	pub distance: f32,
	/// World-space intersection point.
	pub point: Vec3,
	/// Outward surface normal at `point`.
	pub normal: Vec3,
	/// Which triangle of a [`MeshCollider`] it is, for
	/// [`TriangleMesh::triangle`](crate::TriangleMesh::triangle) and
	/// [`TriangleMesh::material`](crate::TriangleMesh::material). `None` for a
	/// [`Collider`].
	pub triangle: Option<u32>,
}

impl PhysicsRaycastHit {
	/// The name that the material of the triangle it hit has in the model, so
	/// that a step on wood can sound like one. `None` for a [`Collider`].
	#[must_use]
	pub fn material<'a>(&self, world: &'a World) -> Option<&'a str> {
		let collider = world.get_component::<MeshCollider>(self.entity)?;
		collider.mesh.material(self.triangle?)
	}
}

/// Kinematic character controller with slope limits, step-up climbing, and
/// collide-and-slide movement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterController {
	/// Capsule radius in meters.
	pub radius: f32,
	/// Half-height of the central cylinder segment.
	pub half_height: f32,
	/// Maximum walkable slope angle in radians (default ~45°).
	pub max_slope_angle: f32,
	/// Maximum vertical ledge height the character automatically steps onto.
	pub step_height: f32,
	/// Small separation margin to prevent numerical sticking.
	pub skin_width: f32,
	/// Whether the character stood on walkable ground on the last move.
	pub grounded: bool,
	/// Surface normal of the ground beneath the character.
	pub ground_normal: Vec3,
}

impl Default for CharacterController {
	fn default() -> Self {
		Self {
			radius: DEFAULT_CHAR_RADIUS,
			half_height: DEFAULT_CHAR_HALF_HEIGHT,
			max_slope_angle: std::f32::consts::FRAC_PI_4,
			step_height: DEFAULT_CHAR_STEP_HEIGHT,
			skin_width: DEFAULT_CHAR_SKIN_WIDTH,
			grounded: false,
			ground_normal: Vec3::Y,
		}
	}
}

/// Outcome of [`move_character`](crate::move_character).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharacterMoveResult {
	/// Actual world-space displacement applied after slide & step resolution.
	pub translation: Vec3,
	/// True if standing on walkable ground (`dot(normal, +Y) >= cos(max_slope_angle)`).
	pub grounded: bool,
	/// True if the character stepped up over a ledge during this move.
	pub stepped_up: bool,
	/// Ground surface normal when grounded.
	pub ground_normal: Vec3,
}

/// Geometric volume in cubic meters of a primitive shape.
pub(crate) fn shape_volume(shape: ColliderShape) -> f32 {
	match shape {
		ColliderShape::Sphere { radius } => SPHERE_VOLUME_FACTOR * radius * radius * radius,
		ColliderShape::Box { half_extents } => {
			BOX_VOLUME_FACTOR * half_extents.x * half_extents.y * half_extents.z
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let cyl = std::f32::consts::PI * radius * radius * (half_height * 2.0);
			let caps = SPHERE_VOLUME_FACTOR * radius * radius * radius;
			cyl + caps
		}
		ColliderShape::Plane { .. } => 0.0,
	}
}

/// Smallest characteristic half-size of a primitive shape, used to choose CCD
/// step sizes so fast objects cannot skip thin obstacles.
pub(crate) fn shape_min_extent(shape: ColliderShape) -> f32 {
	match shape {
		ColliderShape::Sphere { radius } | ColliderShape::Capsule { radius, .. } => {
			radius.max(MIN_SHAPE_EXTENT)
		}
		ColliderShape::Box { half_extents } => half_extents.min_element().max(MIN_SHAPE_EXTENT),
		ColliderShape::Plane { .. } => PLANE_AABB_EXTENT,
	}
}

/// Exact principal local-space inertia tensor of a homogeneous primitive about
/// its own center.
pub(crate) fn shape_inertia_tensor(shape: ColliderShape, mass: f32) -> Mat3 {
	let mass = mass.max(MIN_BODY_MASS);
	match shape {
		ColliderShape::Sphere { radius } => {
			let diag = (SPHERE_INERTIA_FACTOR * mass * radius * radius).max(MIN_INERTIA);
			Mat3::from_diagonal(Vec3::splat(diag))
		}
		ColliderShape::Box { half_extents } => {
			let sq = half_extents * half_extents;
			let diag =
				Vec3::new(sq.y + sq.z, sq.x + sq.z, sq.x + sq.y) * (BOX_INERTIA_FACTOR * mass);
			Mat3::from_diagonal(diag.max(Vec3::splat(MIN_INERTIA)))
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => capsule_inertia_tensor(radius, half_height, mass),
		ColliderShape::Plane { .. } => Mat3::ZERO,
	}
}

fn capsule_inertia_tensor(radius: f32, half_height: f32, mass: f32) -> Mat3 {
	let cyl_vol = std::f32::consts::PI * radius * radius * (half_height * 2.0);
	let cap_vol = SPHERE_VOLUME_FACTOR * radius * radius * radius;
	let total_vol = (cyl_vol + cap_vol).max(SINGULAR_DET);
	let cyl_mass = mass * (cyl_vol / total_vol);
	let cap_mass = mass * (cap_vol / total_vol);
	let rad_sq = radius * radius;

	let axial =
		cyl_mass * CYLINDER_AXIAL_FACTOR * rad_sq + cap_mass * SPHERE_INERTIA_FACTOR * rad_sq;
	let transverse = cyl_mass
		* (CYLINDER_HEIGHT_FACTOR * half_height * half_height + CYLINDER_RADIUS_FACTOR * rad_sq)
		+ cap_mass
			* (SPHERE_INERTIA_FACTOR * rad_sq
				+ half_height * half_height
				+ HEMISPHERE_COUPLING_FACTOR * half_height * radius);

	let diag = Vec3::new(transverse, axial, transverse).max(Vec3::splat(MIN_INERTIA));
	Mat3::from_diagonal(diag)
}

/// Center of mass in entity-local space for a slice of compound parts.
pub(crate) fn compound_center_of_mass(parts: &[CompoundPart]) -> Vec3 {
	let mut weighted_sum = Vec3::ZERO;
	let mut total_weight = 0.0_f32;

	for part in parts {
		let weight = part.effective_weight();
		weighted_sum += part.offset * weight;
		total_weight += weight;
	}

	if total_weight > SINGULAR_DET {
		weighted_sum / total_weight
	} else {
		Vec3::ZERO
	}
}

/// Full 3×3 local-space inertia tensor about `local_com` via Steiner's
/// parallel axis theorem.
pub(crate) fn compound_inertia_tensor(parts: &[CompoundPart], mass: f32, local_com: Vec3) -> Mat3 {
	let total_weight: f32 = parts.iter().map(CompoundPart::effective_weight).sum();

	if total_weight <= SINGULAR_DET {
		return Mat3::from_diagonal(Vec3::splat(MIN_INERTIA));
	}

	let mut inertia = Mat3::ZERO;

	for part in parts {
		let part_mass = mass * (part.effective_weight() / total_weight);
		let rot = Mat3::from_quat(part.rotation.normalize());
		let local_part = rot * shape_inertia_tensor(part.shape, part_mass) * rot.transpose();
		let delta = part.offset - local_com;
		let shift = parallel_axis_term(delta, part_mass);
		inertia += local_part + shift;
	}

	inertia
}

fn parallel_axis_term(delta: Vec3, mass: f32) -> Mat3 {
	let dist_sq = delta.length_squared();
	let diag = Mat3::from_diagonal(Vec3::splat(dist_sq));
	let outer = Mat3::from_cols(delta * delta.x, delta * delta.y, delta * delta.z);
	(diag - outer) * mass
}

/// Safely inverts a symmetric positive-definite 3×3 inertia tensor, returning
/// [`Mat3::ZERO`] for static, locked, or degenerate matrices.
pub(crate) fn invert_inertia_tensor(inertia: Mat3) -> Mat3 {
	let det = inertia.determinant();

	if !det.is_finite() || det.abs() <= SINGULAR_DET {
		return Mat3::ZERO;
	}

	let inv = inertia.inverse();
	// Symmetrize to eliminate floating-point asymmetry.
	(inv + inv.transpose()) * 0.5
}

/// World-space AABB for a single primitive shape at `(pos, rot)`.
pub(crate) fn collider_aabb(pos: Vec3, rot: Quat, shape: ColliderShape) -> (Vec3, Vec3) {
	match shape {
		ColliderShape::Sphere { radius } => {
			let extent = Vec3::splat(radius);
			(pos - extent, pos + extent)
		}
		ColliderShape::Box { half_extents } => {
			let axis_x = (rot * Vec3::X).abs() * half_extents.x;
			let axis_y = (rot * Vec3::Y).abs() * half_extents.y;
			let axis_z = (rot * Vec3::Z).abs() * half_extents.z;
			let extent = axis_x + axis_y + axis_z;
			(pos - extent, pos + extent)
		}
		ColliderShape::Capsule {
			radius,
			half_height,
		} => {
			let up = (rot * Vec3::Y).abs() * half_height;
			let extent = up + Vec3::splat(radius);
			(pos - extent, pos + extent)
		}
		ColliderShape::Plane { .. } => (
			Vec3::splat(-PLANE_AABB_EXTENT),
			Vec3::splat(PLANE_AABB_EXTENT),
		),
	}
}

/// World-space AABB covering all parts of a [`CompoundCollider`] placed at
/// entity origin `(entity_pos, entity_rot)`.
pub(crate) fn compound_aabb(
	entity_pos: Vec3,
	entity_rot: Quat,
	parts: &[CompoundPart],
) -> (Vec3, Vec3) {
	if parts.is_empty() {
		return (entity_pos, entity_pos);
	}

	let mut lowest = Vec3::INFINITY;
	let mut highest = Vec3::NEG_INFINITY;

	for part in parts {
		let part_pos = entity_pos + entity_rot * part.offset;
		let part_rot = (entity_rot * part.rotation).normalize();
		let (part_min, part_max) = collider_aabb(part_pos, part_rot, part.shape);
		lowest = lowest.min(part_min);
		highest = highest.max(part_max);
	}

	(lowest, highest)
}
