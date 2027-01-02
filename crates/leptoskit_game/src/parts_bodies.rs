//! Turning a model's parts into independent rigid bodies, and returning
//! sleeping pieces cleanly to still rendered parts.
//!
//! # Overview
//!
//! [`break_into_parts`] detaches a whole entity into rigid-body piece entities
//! in a single atomic tick with no 1-frame flash, no position jump, and clean
//! temporal AA history ([`PreviousTransform`]):
//!
//! - **Multi-part shared asset (default):** when breaking a [`Mesh3d`] whose
//!   [`Asset`] contains named mesh nodes (or when supplying a replacement
//!   [`FractureOptions::pieces_asset`]), the whole entity keeps its single
//!   scene node (optionally swapped atomically via `World::swap_model`) and
//!   each spawned [`PartBody`] drives its matching named part directly. All
//!   copies of the asset share one `AssetId` and merge into instanced draw
//!   calls, while preserving exact per-part temporal AA history.
//! - **Standalone shared piece assets:** when [`PartSpec::asset`] supplies
//!   shared piece `Arc<Asset>` handles, the whole entity's [`Mesh3d`] is
//!   hidden atomically (`visible = false`) in the same tick that each piece
//!   entity spawns with its shared `Arc<Asset>`, allowing `leptoskit_3d` to
//!   batch all copies of every piece into flat instanced draws.
//!
//! Once active pieces come to rest and sleep in physics
//! ([`is_body_sleeping`](crate::is_body_sleeping)), [`reabsorb_sleeping_parts`]
//! (driven automatically by [`PartBodyPlugin`]) promotes them back to still
//! rendered parts at their exact settled world transforms — removing dynamic
//! [`RigidBody`] overhead while preserving optional static collision and
//! keeping `PreviousTransform == GlobalTransform` with zero flash, jump, or
//! temporal AA trail. Still pieces can wake back into dynamic rigid bodies via
//! [`wake_part_body`], [`wake_fracture_group`], or automatically when struck by
//! another moving body.
//!
//! ```
//! use std::sync::Arc;
//!
//! use leptoskit_game::Collider;
//! use leptoskit_game::FractureOptions;
//! use leptoskit_game::Mesh3d;
//! use leptoskit_game::PartBodyState;
//! use leptoskit_game::PartSpec;
//! use leptoskit_game::Transform3d;
//! use leptoskit_game::World;
//! use leptoskit_game::break_into_parts;
//! use leptoskit_game::glam::Vec3;
//! use leptoskit_game::leptoskit_3d::Asset;
//! use leptoskit_game::leptoskit_3d::ProceduralMaterial;
//! use leptoskit_game::settle_part_body;
//! use leptoskit_game::wake_part_body;
//!
//! let mut world = World::new();
//! let whole_mesh = Arc::new(Asset::box_mesh([1.0; 3], ProceduralMaterial::new()));
//! let shard_mesh = Arc::new(Asset::box_mesh([0.5; 3], ProceduralMaterial::new()));
//! let whole = world.spawn((
//! 	Transform3d::from_xyz(2.0, 1.0, 0.0),
//! 	Mesh3d::new(whole_mesh),
//! 	Collider::cuboid(Vec3::splat(0.5)),
//! ));
//!
//! let report = break_into_parts(
//! 	&mut world,
//! 	whole,
//! 	FractureOptions {
//! 		parts: vec![
//! 			PartSpec::named("left")
//! 				.with_asset(Arc::clone(&shard_mesh))
//! 				.with_local_transform(Transform3d::from_xyz(-0.25, 0.0, 0.0)),
//! 			PartSpec::named("right")
//! 				.with_asset(shard_mesh)
//! 				.with_local_transform(Transform3d::from_xyz(0.25, 0.0, 0.0)),
//! 		],
//! 		..FractureOptions::default()
//! 	},
//! )?;
//! assert_eq!(report.pieces.len(), 2);
//! assert!(!world.get_component::<Mesh3d>(whole).unwrap().visible);
//! assert!(settle_part_body(&mut world, report.pieces[0]));
//! assert_eq!(
//! 	world.get_component::<leptoskit_game::PartBody>(report.pieces[0]).unwrap().state,
//! 	PartBodyState::Still
//! );
//! assert!(wake_part_body(&mut world, report.pieces[0], Vec3::Y, Vec3::ZERO));
//! # Ok::<(), leptoskit_game::FractureError>(())
//! ```

mod bounds;
mod fracture;
mod lifecycle;

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

pub use self::fracture::break_into_parts;
pub(crate) use self::lifecycle::capture_pre_step_velocities;
pub use self::lifecycle::despawn_fracture_group;
pub(crate) use self::lifecycle::pose_part_bodies;
pub use self::lifecycle::reabsorb_sleeping_parts;
pub use self::lifecycle::settle_part_body;
pub use self::lifecycle::snapshot_previous_transforms;
pub use self::lifecycle::wake_fracture_group;
pub use self::lifecycle::wake_part_body;
pub use self::lifecycle::wake_struck_still_parts;
use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::hierarchy::Transform3d;
use crate::physics::Collider;
use crate::physics::ColliderShape;
use crate::physics::CompoundCollider;
use crate::physics::RigidBody;
use crate::triangle_mesh::TriangleMesh;
use crate::world::World;

/// Default minimum closing impact speed (m/s) that wakes a settled still piece.
pub const DEFAULT_WAKE_IMPACT_SPEED: f32 = 0.25;

/// World-space transform from the previous rendered frame, used for temporal
/// anti-aliasing (TAA) motion-vector hygiene.
///
/// Spawned [`PartBody`] entities always initialize this to their exact initial
/// world transform (or their pre-fracture previous-frame world transform when
/// the whole was already moving) — never to the world origin `(0, 0, 0)` — and
/// settle with `PreviousTransform == GlobalTransform` when sleeping pieces
/// return to still parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviousTransform(pub Mat4);

impl Default for PreviousTransform {
	fn default() -> Self {
		Self::IDENTITY
	}
}

impl PreviousTransform {
	/// Identity previous transform.
	pub const IDENTITY: Self = Self(Mat4::IDENTITY);

	/// Wraps a world-space `4×4` affine matrix.
	#[must_use]
	pub const fn from_matrix(matrix: Mat4) -> Self {
		Self(matrix)
	}

	/// Builds a previous transform from a world-space [`Transform3d`].
	#[must_use]
	pub fn from_transform(transform: &Transform3d) -> Self {
		Self(transform.to_matrix())
	}

	/// World-space origin of this previous transform.
	#[inline]
	#[must_use]
	pub fn translation(&self) -> Vec3 {
		self.0.w_axis.truncate()
	}

	/// Decomposes into `(scale, rotation, translation)`.
	#[inline]
	#[must_use]
	pub fn to_scale_rotation_translation(&self) -> (Vec3, Quat, Vec3) {
		self.0.to_scale_rotation_translation()
	}

	/// Returns `true` when every matrix entry is finite.
	#[inline]
	#[must_use]
	pub fn is_finite(&self) -> bool {
		self.0.is_finite()
	}
}

/// How a fractured piece builds its collision geometry.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum PartColliderSpec {
	/// Tight axis-aligned box derived automatically from the piece's vertices
	/// in rigid-body local space (with exact center-of-mass offset).
	#[default]
	AutoBox,
	/// Bounding sphere derived automatically from the piece's vertices.
	AutoSphere,
	/// Explicit primitive collider shape and local offset.
	Primitive {
		/// Collision shape in rigid-body local space.
		shape: ColliderShape,
		/// Local offset relative to the piece's [`Transform3d::translation`].
		offset: Vec3,
	},
	/// Explicit multi-shape compound collider.
	Compound(CompoundCollider),
	/// Explicit static triangle-mesh collider. While dynamic, the piece
	/// simulates with its tight bounding box; once settled and still (with
	/// `keep_static_collider`), it promotes to this exact [`TriangleMesh`].
	Mesh(Arc<TriangleMesh>),
}

/// Specification for one piece when calling [`break_into_parts`].
#[derive(Debug, Clone)]
pub struct PartSpec {
	/// Piece name (matches a node name in a multi-part [`Asset`], or labels a
	/// standalone piece mesh).
	pub name: String,
	/// Optional standalone shared `Arc<Asset>` for this piece.
	///
	/// When `Some`, the piece spawns as its own drawn entity reusing this
	/// `Arc<Asset>` across all broken copies (for instanced draw sharing), and
	/// the whole entity's [`Mesh3d`](crate::Mesh3d) is hidden atomically.
	/// When `None`, the piece drives the matching named node inside the
	/// group's shared multi-part [`Asset`].
	pub asset: Option<Arc<Asset>>,
	/// Optional transform relative to the whole entity's local space.
	/// Automatically read from the named node's rest pose when `None`.
	pub local_transform: Option<Transform3d>,
	/// Collision shape strategy (default: [`PartColliderSpec::AutoBox`]).
	pub collider: PartColliderSpec,
	/// Explicit mass in kilograms (`None` distributes total mass proportionally
	/// by piece volume).
	pub mass: Option<f32>,
	/// Optional extra world-space linear velocity kick (m/s).
	pub extra_linear_velocity: Vec3,
	/// Optional extra world-space angular velocity kick (rad/s).
	pub extra_angular_velocity: Vec3,
}

impl PartSpec {
	/// Creates a piece spec referencing `name` with automatic box bounds and
	/// volume-proportional mass.
	#[must_use]
	pub fn named(name: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			asset: None,
			local_transform: None,
			collider: PartColliderSpec::AutoBox,
			mass: None,
			extra_linear_velocity: Vec3::ZERO,
			extra_angular_velocity: Vec3::ZERO,
		}
	}

	/// Assigns a shared standalone piece [`Asset`].
	#[must_use]
	pub fn with_asset(mut self, asset: Arc<Asset>) -> Self {
		self.asset = Some(asset);
		self
	}

	/// Sets the piece's rest transform relative to the whole entity.
	#[must_use]
	pub const fn with_local_transform(mut self, transform: Transform3d) -> Self {
		self.local_transform = Some(transform);
		self
	}

	/// Sets the collision shape specification.
	#[must_use]
	pub fn with_collider(mut self, collider: PartColliderSpec) -> Self {
		self.collider = collider;
		self
	}

	/// Sets an explicit piece mass in kilograms.
	#[must_use]
	pub const fn with_mass(mut self, mass: f32) -> Self {
		self.mass = Some(mass);
		self
	}

	/// Adds explicit linear and angular velocity kicks on break.
	#[must_use]
	pub const fn with_velocity_kick(mut self, linear: Vec3, angular: Vec3) -> Self {
		self.extra_linear_velocity = linear;
		self.extra_angular_velocity = angular;
		self
	}
}

/// Policy controlling when sleeping piece rigid bodies promote back to still
/// rendered parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SleepPolicy {
	/// Promote each piece as soon as its own physics body falls asleep.
	#[default]
	PerPiece,
	/// Keep all pieces dynamic until every dynamic piece in the group is
	/// asleep, then promote the entire group together in one tick.
	WholeGroup,
	/// Do not auto-promote in [`reabsorb_sleeping_parts`]; caller promotes
	/// explicitly via [`settle_part_body`].
	Manual,
}

/// Configuration for [`break_into_parts`].
#[derive(Debug, Clone)]
pub struct FractureOptions {
	/// Explicit piece list. When empty, every mesh-bearing named node in the
	/// whole's [`Mesh3d`](crate::Mesh3d) asset (or [`Self::pieces_asset`]) is
	/// detached in deterministic file order.
	pub parts: Vec<PartSpec>,
	/// Optional replacement multi-part `Arc<Asset>` swapped atomically onto the
	/// whole entity's scene node (preserving temporal AA history via
	/// `World::swap_model`).
	pub pieces_asset: Option<Arc<Asset>>,
	/// Named nodes inside the multi-part asset to hide atomically on fracture
	/// (for example, an intact `"whole"` shell node alongside fractured parts).
	pub hide_whole_nodes: Vec<String>,
	/// Total mass in kilograms distributed proportionally by piece volume when
	/// pieces omit explicit mass. Defaults to the whole's [`RigidBody::mass`],
	/// or `1.0` kg if the whole had no dynamic body.
	pub total_mass: Option<f32>,
	/// Override restitution for spawned piece bodies.
	pub restitution: Option<f32>,
	/// Override Coulomb friction for spawned piece bodies.
	pub friction: Option<f32>,
	/// Override linear damping for spawned piece bodies.
	pub linear_damping: Option<f32>,
	/// Override angular damping for spawned piece bodies.
	pub angular_damping: Option<f32>,
	/// Override gravity scale for spawned piece bodies.
	pub gravity_scale: Option<f32>,
	/// Radial outward speed (m/s) away from [`Self::impact_point`] (or the
	/// whole's center of mass).
	pub outward_speed: f32,
	/// Optional world-space origin for radial outward speed.
	pub impact_point: Option<Vec3>,
	/// Uniform world-space impulse (N·s) distributed proportionally by piece
	/// mass (`Δv = impact_impulse / total_mass`).
	pub impact_impulse: Vec3,
	/// Extra world-space angular velocity kick (rad/s) added to every piece.
	pub angular_kick: Vec3,
	/// Optional seconds to back-project each piece's initial
	/// [`PreviousTransform`] along the whole's pre-fracture rigid-body velocity
	/// when the whole has no [`PreviousTransform`] component (`0.0` initializes
	/// `PreviousTransform == initial GlobalTransform`).
	pub back_project_dt: f32,
	/// Collision layer bitmask for piece colliders (defaults to the whole's
	/// collider layer or `1`).
	pub layer: Option<u32>,
	/// Collision interaction mask for piece colliders (defaults to the whole's
	/// collider mask or `u32::MAX`).
	pub mask: Option<u32>,
	/// Whether still pieces retain static collision after sleeping (`true` by
	/// default).
	pub keep_static_collider: bool,
	/// Whether still pieces automatically wake back into dynamic rigid bodies
	/// when struck by a moving dynamic body (`true` by default).
	pub wake_on_impact: bool,
	/// Minimum closing impact speed (m/s) required to auto-wake a still piece.
	pub wake_impact_speed: f32,
	/// Automatic sleep-to-still promotion policy.
	pub sleep_policy: SleepPolicy,
}

impl Default for FractureOptions {
	fn default() -> Self {
		Self {
			parts: Vec::new(),
			pieces_asset: None,
			hide_whole_nodes: Vec::new(),
			total_mass: None,
			restitution: None,
			friction: None,
			linear_damping: None,
			angular_damping: None,
			gravity_scale: None,
			outward_speed: 0.0,
			impact_point: None,
			impact_impulse: Vec3::ZERO,
			angular_kick: Vec3::ZERO,
			back_project_dt: 0.0,
			layer: None,
			mask: None,
			keep_static_collider: true,
			wake_on_impact: true,
			wake_impact_speed: DEFAULT_WAKE_IMPACT_SPEED,
			sleep_policy: SleepPolicy::PerPiece,
		}
	}
}

/// Lifecycle state of one fractured piece entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartBodyState {
	/// Active dynamic rigid body simulated by physics.
	Dynamic,
	/// Settled still rendered part (dynamic [`RigidBody`] removed).
	Still,
}

/// Lifecycle state of a [`FractureGroup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FractureState {
	/// At least one piece is currently dynamic.
	Active,
	/// All living pieces have settled into still rendered parts.
	Settled,
}

/// Saved dynamic collider so a still piece can wake back into physics with its
/// exact original collision geometry.
#[derive(Debug, Clone)]
pub(crate) enum DynamicPieceCollider {
	Primitive(Collider),
	Compound(CompoundCollider),
}

/// Component attached to every piece entity spawned by [`break_into_parts`].
#[derive(Debug, Clone)]
pub struct PartBody {
	/// The fractured whole entity owning the [`FractureGroup`].
	pub group: Entity,
	/// Piece name.
	pub name: String,
	/// Deterministic 0-based index within the owning [`FractureGroup`].
	pub piece_index: usize,
	/// Node index inside the multi-part [`Asset`] when driven on the group's
	/// shared scene node (`None` for standalone piece entities).
	pub asset_node: Option<usize>,
	/// Rest transform of this piece in the whole entity's local space.
	pub rest_local: Transform3d,
	/// Current lifecycle state (`Dynamic` or `Still`).
	pub state: PartBodyState,
	/// Whether static collision is retained when transitioning to `Still`.
	pub keep_static_collider: bool,
	/// Whether impacts from moving bodies automatically wake this piece.
	pub wake_on_impact: bool,
	/// Minimum closing impact speed (m/s) needed to auto-wake this piece.
	pub wake_impact_speed: f32,
	/// Saved dynamic rigid-body properties (velocities zeroed) for re-waking.
	pub body_template: RigidBody,
	/// Saved dynamic collider for restoring collision on wake.
	pub(crate) dynamic_collider: DynamicPieceCollider,
	/// Optional triangle mesh installed as static `MeshCollider` when still.
	pub(crate) static_mesh: Option<Arc<TriangleMesh>>,
	/// Collision layer for static mesh promotion.
	pub(crate) collider_layer: u32,
}

/// Internal state for multi-part-node rendering on the group's single scene
/// node.
#[derive(Debug, Clone)]
pub(crate) struct MultiPartNodeState {
	pub asset: Arc<Asset>,
	pub swap_to_pieces: bool,
	pub rest_poses: Vec<PartPose>,
	pub parents: Vec<Option<usize>>,
	pub topo_order: Vec<usize>,
	pub node_to_piece: Vec<Option<Entity>>,
	pub hidden_nodes: Vec<bool>,
	pub last_posed_poses: Vec<PartPose>,
	pub needs_pose: bool,
}

/// How a [`FractureGroup`] presents its pieces to `leptoskit_3d`.
#[derive(Debug, Clone)]
pub(crate) enum GroupRenderMode {
	MultiPartNode(Box<MultiPartNodeState>),
	PieceEntities,
}

/// Component attached to a fractured whole entity, tracking its piece entities
/// and settle lifecycle.
#[derive(Debug, Clone)]
pub struct FractureGroup {
	/// Spawned piece entities in deterministic order.
	pub pieces: Vec<Entity>,
	/// Current group state (`Active` or `Settled`).
	pub state: FractureState,
	/// Automatic sleep-to-still policy.
	pub sleep_policy: SleepPolicy,
	/// Number of living pieces currently in [`PartBodyState::Dynamic`].
	pub dynamic_count: usize,
	/// Number of living pieces currently in [`PartBodyState::Still`].
	pub still_count: usize,
	/// Internal rendering strategy.
	pub(crate) render: GroupRenderMode,
}

impl FractureGroup {
	/// Returns `true` when pieces are driven on the group's shared multi-part
	/// scene node rather than separate piece `Mesh3d` entities.
	#[must_use]
	pub const fn uses_shared_model_node(&self) -> bool {
		matches!(self.render, GroupRenderMode::MultiPartNode(_))
	}
}

/// Summary returned by [`break_into_parts`].
#[derive(Debug, Clone, PartialEq)]
pub struct FractureReport {
	/// The fractured whole entity (now carrying [`FractureGroup`]).
	pub group: Entity,
	/// Spawned piece entities in deterministic order.
	pub pieces: Vec<Entity>,
	/// Total mass distributed across all pieces, in kilograms.
	pub total_mass: f32,
}

/// Why [`break_into_parts`] refused to fracture an entity.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FractureError {
	/// The target entity is no longer alive in the world.
	#[error("cannot break entity {0}: entity is not alive")]
	EntityNotAlive(Entity),
	/// The entity already carries a [`FractureGroup`].
	#[error("entity {0} is already broken into parts")]
	AlreadyFractured(Entity),
	/// The entity has no valid finite transform in the world.
	#[error("entity {0} has no valid finite transform")]
	MissingTransform(Entity),
	/// The entity has no multi-part [`Mesh3d`](crate::Mesh3d) asset and no
	/// standalone piece assets were supplied.
	#[error("entity {0} has no multi-part model or piece assets to break")]
	MissingAsset(Entity),
	/// The model resolved to zero breakable pieces.
	#[error("entity {0} has no breakable parts")]
	NoParts(Entity),
	/// A requested piece name was not found in the multi-part asset.
	#[error("part `{part}` was not found in the model for entity {entity}")]
	UnknownPart {
		/// Target whole entity.
		entity: Entity,
		/// Requested part name.
		part: String,
	},
	/// Caller mixed standalone piece assets with specs missing an asset.
	#[error("piece `{0}` is missing a standalone asset while sibling specs provide one")]
	MissingPieceAsset(String),
}

/// Event emitted when [`break_into_parts`] fractures a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartsFracturedEvent {
	/// Fractured whole entity.
	pub group: Entity,
	/// Number of pieces spawned.
	pub piece_count: usize,
}

/// Event emitted when a dynamic [`PartBody`] sleeps and promotes to still.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSettledEvent {
	/// Owning [`FractureGroup`] entity.
	pub group: Entity,
	/// Piece entity promoted to [`PartBodyState::Still`].
	pub piece: Entity,
}

/// Event emitted when a still [`PartBody`] wakes back into a dynamic body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartWokenEvent {
	/// Owning [`FractureGroup`] entity.
	pub group: Entity,
	/// Piece entity woken into [`PartBodyState::Dynamic`].
	pub piece: Entity,
}

/// Plugin installing [`PartBody`] temporal AA history snapshotting, automatic
/// impact waking of still pieces, and sleep-to-still promotion.
#[derive(Debug, Default, Clone, Copy)]
pub struct PartBodyPlugin;

impl GamePlugin for PartBodyPlugin {
	fn build(&self, app: &mut GameApp) {
		app.add_event::<PartsFracturedEvent>()
			.add_event::<PartSettledEvent>()
			.add_event::<PartWokenEvent>()
			.add_system(
				Stage::PreUpdate,
				SystemConfig::new("part_bodies_snapshot_prev", snapshot_previous_transforms),
			)
			.add_system(
				Stage::FixedUpdate,
				SystemConfig::new("part_bodies_capture_pre_vel", capture_pre_step_velocities)
					.before("physics_step"),
			)
			.add_system(
				Stage::FixedPostUpdate,
				SystemConfig::new("part_bodies_maintain", maintain_part_bodies),
			);
	}
}

/// Runs automatic impact waking, sleep-to-still promotion, and piece global
/// transform refresh after each fixed physics tick.
fn maintain_part_bodies(world: &mut World) {
	wake_struck_still_parts(world);
	reabsorb_sleeping_parts(world);
	lifecycle::refresh_piece_transforms_and_dirty_flags(world);
}
