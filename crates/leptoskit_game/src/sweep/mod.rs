//! Continuous swept hit detection for held tools, blades, shafts, heads, and
//! projectiles moving from one simulation tick to the next.
//!
//! A [`SweepQuery`] describes the active [`ToolShape`] moving from its previous
//! pose (`from`) to its current pose (`to`) over `dt` seconds — or directly
//! between world-space segment endpoints. [`sweep_first`] returns the earliest
//! contact across every primitive [`Collider`](crate::Collider) and
//! [`MeshCollider`](crate::MeshCollider) in the [`World`], including the exact
//! instantaneous impact velocity and speed at the contacting point along the
//! lever arm.
//!
//! ```
//! use leptoskit_game::Collider;
//! use leptoskit_game::SurfaceMaterial;
//! use leptoskit_game::SweepQuery;
//! use leptoskit_game::ToolShape;
//! use leptoskit_game::Transform3d;
//! use leptoskit_game::World;
//! use leptoskit_game::glam::Quat;
//! use leptoskit_game::glam::Vec3;
//! use leptoskit_game::sweep_first;
//!
//! let mut world = World::new();
//! let post = world.spawn((
//! 	Transform3d::from_xyz(0.0, 0.0, -0.8),
//! 	Collider::cuboid(Vec3::new(0.02, 0.5, 0.02)),
//! 	SurfaceMaterial::new("wood"),
//! ));
//!
//! let blade = ToolShape::segment(Vec3::ZERO, Vec3::X, 0.01);
//! let from = Transform3d::IDENTITY;
//! let to = Transform3d::from_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
//! let query = SweepQuery::from_poses(blade, from, to, 1.0 / 60.0);
//!
//! let hit = sweep_first(&world, &query).expect("swing crosses the post");
//! assert_eq!(hit.entity, post);
//! assert_eq!(hit.material.as_deref(), Some("wood"));
//! assert!(hit.speed > 50.0);
//! ```

mod geometry;
mod mesh;
mod motion;
mod primitive;
mod triangle;

use std::cmp::Ordering;

use glam::Vec3;

use self::mesh::PlacedHit;
use self::mesh::test_placed;
use self::motion::PreparedSweep;
use crate::collider_index::Placed;
use crate::ecs::ArchetypeId;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::triangle_mesh::MeshCollider;
use crate::world::World;

/// Inline ignore-slot capacity kept on the stack to avoid heap allocation for
/// typical queries (e.g. ignoring the wielder and held tool entities).
const INLINE_IGNORE_CAP: usize = 4;

/// Names the surface material of an entity's collider for swept hit queries.
///
/// When a [`MeshCollider`](crate::MeshCollider) triangle already carries a
/// non-empty material name, that triangle material takes precedence; otherwise
/// [`SurfaceMaterial`] supplies the material name for primitive
/// [`Collider`](crate::Collider)s and untagged meshes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SurfaceMaterial(pub String);

impl SurfaceMaterial {
	/// Creates a surface material component with `name`.
	#[must_use]
	pub fn new(name: impl Into<String>) -> Self {
		Self(name.into())
	}

	/// Borrows the material name.
	#[inline]
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

impl From<&str> for SurfaceMaterial {
	fn from(value: &str) -> Self {
		Self(value.to_owned())
	}
}

impl From<String> for SurfaceMaterial {
	fn from(value: String) -> Self {
		Self(value)
	}
}

/// Active collision geometry of a tool, weapon, projectile, or limb in its own
/// local space (relative to the entity or grip [`Transform3d`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolShape {
	/// A point or spherical tip at `offset` in local space (e.g. a projectile
	/// tip, thrusting point, or fist). Use `radius: 0.0` for a ray-like point.
	Point {
		/// Local-space position relative to the tool's origin/grip.
		offset: Vec3,
		/// Tip radius in metres (`0.0` for an infinitesimal point).
		radius: f32,
	},
	/// A line segment or capsule between `start` and `end` in local space (e.g.
	/// a shaft, rod, or blade edge). Use `radius: 0.0` for a zero-thickness edge.
	Segment {
		/// Local-space start of the active segment.
		start: Vec3,
		/// Local-space end of the active segment.
		end: Vec3,
		/// Capsule radius around the segment in metres (`0.0` for a sharp edge).
		radius: f32,
	},
	/// A weighted head offset from the grip in local space (e.g. a hammer or
	/// club head): a sphere when `half_length == 0.0`, or a capsule centered at
	/// `offset` extending `±half_length` along `axis`.
	Head {
		/// Local-space center of the head relative to the grip.
		offset: Vec3,
		/// Head radius in metres.
		radius: f32,
		/// Local-space axis of the head (normalized internally; ignored when
		/// `half_length <= 0.0`).
		axis: Vec3,
		/// Half-length of the cylindrical core (`0.0` for a spherical head).
		half_length: f32,
	},
}

impl ToolShape {
	/// A point or spherical tip at local `offset` with `radius`.
	#[must_use]
	pub const fn point(offset: Vec3, radius: f32) -> Self {
		Self::Point { offset, radius }
	}

	/// A sphere centered at the tool's local origin.
	#[must_use]
	pub const fn sphere(radius: f32) -> Self {
		Self::Point {
			offset: Vec3::ZERO,
			radius,
		}
	}

	/// A capsule segment from `start` to `end` in local space with `radius`.
	#[must_use]
	pub const fn segment(start: Vec3, end: Vec3, radius: f32) -> Self {
		Self::Segment { start, end, radius }
	}

	/// A zero-thickness sharp edge from `start` to `end` in local space.
	#[must_use]
	pub const fn edge(start: Vec3, end: Vec3) -> Self {
		Self::Segment {
			start,
			end,
			radius: 0.0,
		}
	}

	/// A spherical head at `offset` from the grip with `radius`.
	#[must_use]
	pub const fn head(offset: Vec3, radius: f32) -> Self {
		Self::Head {
			offset,
			radius,
			axis: Vec3::Y,
			half_length: 0.0,
		}
	}

	/// A capsule-shaped head centered at `offset`, extending `±half_length`
	/// along `axis`, with `radius`.
	#[must_use]
	pub const fn head_capsule(offset: Vec3, axis: Vec3, half_length: f32, radius: f32) -> Self {
		Self::Head {
			offset,
			radius,
			axis,
			half_length,
		}
	}
}

/// How the swept geometry moves across the simulation step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SweepMotionInput {
	Poses {
		shape: ToolShape,
		from: Transform3d,
		to: Transform3d,
	},
	Endpoints {
		from: [Vec3; 2],
		to: [Vec3; 2],
		radius: f32,
	},
}

/// Describes a continuous tool sweep from its previous pose or endpoints to its
/// current pose or endpoints over `dt` seconds.
///
/// Queries with non-finite positions, rotations, scales, radii, or `dt` safely
/// report no hits. When `dt <= 0.0`, spatial contact is still evaluated and the
/// reported impact `velocity` and `speed` are zero.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepQuery {
	pub(crate) motion: SweepMotionInput,
	/// Step duration in seconds used to compute instantaneous impact velocity.
	pub dt: f32,
	/// Bitmask selecting which collider layers can be hit (default `u32::MAX`).
	pub layer_mask: u32,
	/// Whether trigger sensor colliders (`Collider::is_sensor`) can be hit
	/// (default `false`).
	pub include_sensors: bool,
	ignore_inline: [Option<Entity>; INLINE_IGNORE_CAP],
	ignore_extra: Vec<Entity>,
}

impl SweepQuery {
	/// Sweeps `shape` rigidly from world pose `from` to world pose `to` across
	/// `dt` seconds, following the shortest-arc quaternion rotation.
	#[must_use]
	pub const fn from_poses(shape: ToolShape, from: Transform3d, to: Transform3d, dt: f32) -> Self {
		Self {
			motion: SweepMotionInput::Poses { shape, from, to },
			dt,
			layer_mask: u32::MAX,
			include_sensors: false,
			ignore_inline: [None; INLINE_IGNORE_CAP],
			ignore_extra: Vec::new(),
		}
	}

	/// Sweeps a world-space point or sphere of `radius` linearly from `from` to
	/// `to` across `dt` seconds.
	#[must_use]
	pub const fn from_point(from: Vec3, to: Vec3, radius: f32, dt: f32) -> Self {
		Self {
			motion: SweepMotionInput::Endpoints {
				from: [from, from],
				to: [to, to],
				radius,
			},
			dt,
			layer_mask: u32::MAX,
			include_sensors: false,
			ignore_inline: [None; INLINE_IGNORE_CAP],
			ignore_extra: Vec::new(),
		}
	}

	/// Sweeps a world-space line segment or capsule of `radius` from
	/// `[from_start, from_end]` to `[to_start, to_end]` across `dt` seconds.
	#[must_use]
	pub const fn from_segment(
		from_start: Vec3,
		from_end: Vec3,
		to_start: Vec3,
		to_end: Vec3,
		radius: f32,
		dt: f32,
	) -> Self {
		Self {
			motion: SweepMotionInput::Endpoints {
				from: [from_start, from_end],
				to: [to_start, to_end],
				radius,
			},
			dt,
			layer_mask: u32::MAX,
			include_sensors: false,
			ignore_inline: [None; INLINE_IGNORE_CAP],
			ignore_extra: Vec::new(),
		}
	}

	/// Excludes `entity` from being struck (for example, the wielder or the
	/// held tool's own collider).
	#[must_use]
	pub fn ignore(mut self, entity: Entity) -> Self {
		self.add_ignore(entity);
		self
	}

	/// Excludes all `entities` from being struck.
	#[must_use]
	pub fn ignore_entities(mut self, entities: impl IntoIterator<Item = Entity>) -> Self {
		for entity in entities {
			self.add_ignore(entity);
		}
		self
	}

	/// Restricts hits to colliders whose layer bits overlap `layer_mask`.
	#[must_use]
	pub const fn on_layers(mut self, layer_mask: u32) -> Self {
		self.layer_mask = layer_mask;
		self
	}

	/// Controls whether trigger sensor colliders (`Collider::is_sensor`) are
	/// eligible hits.
	#[must_use]
	pub const fn include_sensors(mut self, include: bool) -> Self {
		self.include_sensors = include;
		self
	}

	fn add_ignore(&mut self, entity: Entity) {
		if self.is_ignored(entity) {
			return;
		}

		for slot in &mut self.ignore_inline {
			if slot.is_none() {
				*slot = Some(entity);

				return;
			}
		}

		self.ignore_extra.push(entity);
	}

	#[inline]
	fn is_ignored(&self, entity: Entity) -> bool {
		self.ignore_inline.contains(&Some(entity)) || self.ignore_extra.contains(&entity)
	}
}

/// First contact recorded along a [`SweepQuery`].
#[derive(Clone, Debug, PartialEq)]
pub struct SweepHit {
	/// The entity whose collider was hit.
	pub entity: Entity,
	/// Normalized time of impact in `[0.0, 1.0]` along the sweep.
	pub t: f32,
	/// World-space contact point on the struck surface.
	pub point: Vec3,
	/// Unit outward surface normal at `point`.
	pub normal: Vec3,
	/// Surface material name from a caller lookup, hit [`MeshCollider`]
	/// triangle, or [`SurfaceMaterial`] component.
	pub material: Option<String>,
	/// Instantaneous speed (m/s) of the contacting point on the tool at time
	/// `t`, including rotational lever-arm speed.
	pub speed: f32,
	/// Instantaneous world-space velocity vector (m/s) of the contacting point
	/// on the tool at time `t`.
	pub velocity: Vec3,
	/// Triangle index in the struck [`TriangleMesh`](crate::TriangleMesh) when
	/// a [`MeshCollider`] was hit, or `None` for a primitive
	/// [`Collider`](crate::Collider).
	pub triangle: Option<u32>,
}

/// Deterministic tie-break key matching `World` iteration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TieKey {
	order: Option<(ArchetypeId, u32)>,
	is_mesh: bool,
	triangle: Option<u32>,
	entity: Entity,
}

#[derive(Clone, Copy, Debug)]
struct RawHit {
	entity: Entity,
	hit: PlacedHit,
	tie: TieKey,
}

impl RawHit {
	fn cmp_earliest(&self, other: &Self) -> Ordering {
		self.hit
			.time_frac
			.total_cmp(&other.hit.time_frac)
			.then_with(|| self.tie.cmp(&other.tie))
	}
}

/// Sweeps `query` against every primitive [`Collider`](crate::Collider) and
/// [`MeshCollider`] in `world`, returning the earliest contact (`t` in `[0, 1]`).
#[must_use]
pub fn sweep_first(world: &World, query: &SweepQuery) -> Option<SweepHit> {
	sweep_first_with_material(world, query, |_, _| None)
}

/// Like [`sweep_first`], allowing a caller-supplied material lookup to resolve
/// or override the hit's surface material before falling back to
/// [`MeshCollider`] triangle materials and [`SurfaceMaterial`].
#[must_use]
pub fn sweep_first_with_material(
	world: &World,
	query: &SweepQuery,
	mut material_of: impl FnMut(Entity, Option<u32>) -> Option<String>,
) -> Option<SweepHit> {
	let prepared = PreparedSweep::prepare(query)?;
	let mut best: Option<RawHit> = None;
	let mut max_t = 1.0_f32;

	world
		.colliders()
		.near(prepared.aabb_min, prepared.aabb_max, |placed| {
			if !eligible(query, placed) {
				return;
			}

			let Some(hit) = test_placed(&prepared, placed, max_t) else {
				return;
			};

			let candidate = make_raw_hit(world, placed, hit);

			if best.is_none_or(|prev| candidate.cmp_earliest(&prev) == Ordering::Less) {
				max_t = hit.time_frac;
				best = Some(candidate);
			}
		});

	best.map(|raw| finalize_hit(world, &prepared, raw, &mut material_of))
}

/// Sweeps `query` against every primitive [`Collider`](crate::Collider) and
/// [`MeshCollider`] in `world`, returning the earliest contact on each struck
/// entity ordered by ascending time of impact `t`.
#[must_use]
pub fn sweep_all(world: &World, query: &SweepQuery) -> Vec<SweepHit> {
	sweep_all_with_material(world, query, |_, _| None)
}

/// Like [`sweep_all`], allowing a caller-supplied material lookup to resolve or
/// override each hit's surface material.
#[must_use]
pub fn sweep_all_with_material(
	world: &World,
	query: &SweepQuery,
	mut material_of: impl FnMut(Entity, Option<u32>) -> Option<String>,
) -> Vec<SweepHit> {
	let Some(prepared) = PreparedSweep::prepare(query) else {
		return Vec::new();
	};
	let mut hits: Vec<RawHit> = Vec::new();

	world
		.colliders()
		.near(prepared.aabb_min, prepared.aabb_max, |placed| {
			if !eligible(query, placed) {
				return;
			}

			// If this entity was already hit (e.g. via its other collider),
			// bound the search to beat that earlier contact.
			let existing = hits
				.iter()
				.position(|entry| entry.entity == placed.whose.entity);
			let limit = existing.map_or(1.0, |idx| hits[idx].hit.time_frac);

			let Some(hit) = test_placed(&prepared, placed, limit) else {
				return;
			};

			let candidate = make_raw_hit(world, placed, hit);
			insert_or_replace_earliest(&mut hits, existing, candidate);
		});

	hits.sort_unstable_by(RawHit::cmp_earliest);
	hits.into_iter()
		.map(|raw| finalize_hit(world, &prepared, raw, &mut material_of))
		.collect()
}

fn insert_or_replace_earliest(hits: &mut Vec<RawHit>, existing: Option<usize>, candidate: RawHit) {
	let Some(idx) = existing else {
		hits.push(candidate);

		return;
	};

	if candidate.cmp_earliest(&hits[idx]) == Ordering::Less {
		hits[idx] = candidate;
	}
}

#[inline]
fn eligible(query: &SweepQuery, placed: &Placed) -> bool {
	if placed.layer & query.layer_mask == 0 {
		return false;
	}

	if placed.is_sensor && !query.include_sensors {
		return false;
	}

	!query.is_ignored(placed.whose.entity)
}

fn make_raw_hit(world: &World, placed: &Placed, hit: PlacedHit) -> RawHit {
	let entity = placed.whose.entity;
	RawHit {
		entity,
		hit,
		tie: TieKey {
			order: world.order(entity),
			is_mesh: placed.whose.is_mesh,
			triangle: hit.triangle,
			entity,
		},
	}
}

fn finalize_hit(
	world: &World,
	prepared: &PreparedSweep,
	raw: RawHit,
	material_of: &mut impl FnMut(Entity, Option<u32>) -> Option<String>,
) -> SweepHit {
	let velocity = prepared.velocity_at(raw.hit.time_frac, raw.hit.point, raw.hit.seg_u);
	let speed = velocity.length();
	let material = resolve_material(world, raw.entity, raw.hit.triangle, material_of);

	SweepHit {
		entity: raw.entity,
		t: raw.hit.time_frac,
		point: raw.hit.point,
		normal: raw.hit.normal,
		material,
		speed,
		velocity,
		triangle: raw.hit.triangle,
	}
}

fn resolve_material(
	world: &World,
	entity: Entity,
	triangle: Option<u32>,
	material_of: &mut impl FnMut(Entity, Option<u32>) -> Option<String>,
) -> Option<String> {
	if let Some(custom) = material_of(entity, triangle).filter(|name| !name.is_empty()) {
		return Some(custom);
	}

	if let Some(tri) = triangle
		&& let Some(mesh_col) = world.get_component::<MeshCollider>(entity)
		&& let Some(name) = mesh_col.mesh.material(tri).filter(|name| !name.is_empty())
	{
		return Some(name.to_owned());
	}

	world
		.get_component::<SurfaceMaterial>(entity)
		.filter(|mat| !mat.0.is_empty())
		.map(|mat| mat.0.clone())
}
