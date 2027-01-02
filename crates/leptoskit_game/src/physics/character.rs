//! Scene queries (`physics_raycast`, `physics_sphere_cast`) and kinematic
//! [`CharacterController`] collide-and-slide movement.

use glam::Quat;
use glam::Vec3;

use super::geometry::Posed;
use super::geometry::grown;
use super::geometry::ray_vs_shape;
use super::manifold::collide_shapes;
use super::types::CharacterController;
use super::types::CharacterMoveResult;
use super::types::ColliderShape;
use super::types::PhysicsRaycastHit;
use crate::collider_index::Form;
use crate::collider_index::Placed;
use crate::collider_index::Sweep;
use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::world::World;

/// Extra query radius around a character so consecutive sub-moves reuse the
/// cached local solid list without requerying the collider index.
const AROUND_MARGIN: f32 = 1.0;
/// Maximum depenetration passes per character position solve.
const MAX_DEPENETRATION_PASSES: usize = 4;
/// Minimum slope cosine clamping bounds.
const MIN_SLOPE_ANGLE: f32 = 0.05;
const MAX_SLOPE_ANGLE: f32 = 1.5;
/// Minimum step height for step-up probing.
const MIN_STEP_HEIGHT: f32 = 0.01;
/// Horizontal progress ratio below which a step-up attempt is triggered.
const STEP_BLOCKED_RATIO: f32 = 0.85;
/// Extra drop margin when snapping down onto a climbed ledge.
const STEP_DROP_MARGIN: f32 = 0.02;
/// Minimum horizontal movement squared for step-up probing.
const HORIZ_EPSILON_SQ: f32 = 1.0e-6;
/// Minimum horizontal gain squared to accept a step-up move.
const STEP_GAIN_EPSILON_SQ: f32 = 1.0e-5;
/// Minimum sphere-cast radius.
const MIN_SPHERE_CAST_RADIUS: f32 = 1.0e-4;

/// Casts a ray `(origin, direction)` up to `max_distance` against all colliders
/// matching `layer_mask`, returning the closest hit.
///
/// It meets the simulation, not the picture: colliders are where their
/// transforms put them, however far between two fixed steps the frame is drawn.
///
/// It looks only at what is near its way, so a large world costs no more than a
/// small one. A ray that goes on forever looks at every collider: give it the
/// distance that matters.
#[must_use]
pub fn physics_raycast(
	world: &World,
	origin: Vec3,
	direction: Vec3,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let sweep = Sweep::new(origin, direction.try_normalize()?, 0.0);
	first_touched(world, &sweep, max_distance, layer_mask)
}

/// Sweeps a sphere of `radius` along `(origin, direction)` up to `max_distance`
/// against all colliders matching `layer_mask`, returning the closest hit.
///
/// It meets the simulation, not the picture: colliders are where their
/// transforms put them, however far between two fixed steps the frame is drawn.
#[must_use]
pub fn physics_sphere_cast(
	world: &World,
	origin: Vec3,
	radius: f32,
	direction: Vec3,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let radius = radius.max(MIN_SPHERE_CAST_RADIUS);
	let sweep = Sweep::new(origin, direction.try_normalize()?, radius);
	let hit = first_touched(world, &sweep, max_distance, layer_mask)?;

	Some(PhysicsRaycastHit {
		point: hit.point - hit.normal * radius,
		..hit
	})
}

/// The first collider of `layer_mask` that `sweep` touches, and where its
/// middle is then. Of two at once, it is the one that queries come to first.
fn first_touched(
	world: &World,
	sweep: &Sweep,
	max_distance: f32,
	layer_mask: u32,
) -> Option<PhysicsRaycastHit> {
	let mut furthest = max_distance.max(0.0);
	let mut best: Option<PhysicsRaycastHit> = None;
	let mut first = None;

	world.colliders().along(sweep, furthest, |placed| {
		if placed.layer & layer_mask == 0 {
			return furthest;
		}

		let Some((distance, normal, triangle)) = touch(placed, sweep, furthest) else {
			return furthest;
		};
		let place = in_line(world, placed);
		let is_first = distance < furthest
			|| (distance == furthest && first.is_some_and(|first| place < first));

		if is_first {
			furthest = distance;
			first = Some(place);
			best = Some(PhysicsRaycastHit {
				entity: placed.whose.entity,
				distance,
				point: sweep.from + sweep.way * distance,
				normal,
				triangle,
			});
		}

		furthest
	});

	best
}

/// Queries come to colliders in this order.
pub(super) fn in_line(world: &World, placed: &Placed) -> impl Ord + Copy + use<> {
	(world.order(placed.whose.entity), placed.whose.kind)
}

/// How far on `sweep` touches `placed` within `furthest`, the normal there,
/// and the triangle index if it is a mesh.
pub(super) fn touch(
	placed: &Placed,
	sweep: &Sweep,
	furthest: f32,
) -> Option<(f32, Vec3, Option<u32>)> {
	let Placed { at, turn, form, .. } = placed;

	match form {
		Form::Shape(shape) => {
			let shape = grown(*shape, sweep.radius);
			let hit = ray_vs_shape(sweep.from, sweep.way, furthest, *at, *turn, shape);
			hit.map(|(distance, normal)| (distance, normal, None))
		}
		Form::Compound(parts) => {
			let mut limit = furthest;
			let mut best = None;

			for part in parts.iter() {
				let part_pos = *at + *turn * part.offset;
				let part_rot = (*turn * part.rotation).normalize();
				let shape = grown(part.shape, sweep.radius);

				if let Some((distance, normal)) =
					ray_vs_shape(sweep.from, sweep.way, limit, part_pos, part_rot, shape)
					&& (best.is_none() || distance < limit)
				{
					limit = distance;
					best = Some((distance, normal, None));
				}
			}

			best
		}
		Form::Mesh(mesh) => {
			let hit = mesh.first(&sweep.seen_from(*at, *turn), furthest)?;
			Some((hit.distance, *turn * hit.normal, Some(hit.triangle)))
		}
	}
}

/// What a character can bump into where it is, in the order queries come to it.
pub(super) struct Around {
	pub(super) entity: Entity,
	pub(super) lowest: Vec3,
	pub(super) highest: Vec3,
	pub(super) solids: Vec<Placed>,
}

impl Around {
	fn new(entity: Entity) -> Self {
		Self {
			entity,
			lowest: Vec3::INFINITY,
			highest: Vec3::NEG_INFINITY,
			solids: Vec::new(),
		}
	}

	fn reaching(
		&mut self,
		world: &World,
		lowest: Vec3,
		highest: Vec3,
	) -> impl Iterator<Item = &Placed> {
		if lowest.cmplt(self.lowest).any() || highest.cmpgt(self.highest).any() {
			self.look(world, lowest - AROUND_MARGIN, highest + AROUND_MARGIN);
		}

		self.solids.iter()
	}

	fn look(&mut self, world: &World, lowest: Vec3, highest: Vec3) {
		(self.lowest, self.highest) = (lowest, highest);
		self.solids.clear();
		world.colliders().near(lowest, highest, |placed| {
			if placed.is_sensor || placed.whose.entity == self.entity {
				return;
			}

			self.solids.push(Placed {
				turn: placed.turn.normalize(),
				..placed.clone()
			});
		});
		self.solids
			.sort_unstable_by_key(|solid| in_line(world, solid));
	}
}

fn way_out(at: Vec3, radius: f32, half_height: f32, solid: &Placed) -> Option<(Vec3, f32)> {
	let character = Posed {
		pos: at,
		rot: Quat::IDENTITY,
		shape: ColliderShape::Capsule {
			radius,
			half_height,
		},
	};

	match &solid.form {
		Form::Shape(shape) => {
			let posed = Posed {
				pos: solid.at,
				rot: solid.turn,
				shape: *shape,
			};
			let manifold = collide_shapes(&character, &posed)?;
			Some((-manifold.normal, manifold.deepest().depth))
		}
		Form::Compound(parts) => {
			let mut best: Option<(Vec3, f32)> = None;

			for part in parts.iter() {
				let posed = Posed {
					pos: solid.at + solid.turn * part.offset,
					rot: (solid.turn * part.rotation).normalize(),
					shape: part.shape,
				};

				if let Some(manifold) = collide_shapes(&character, &posed) {
					let depth = manifold.deepest().depth;

					if best.is_none_or(|(_, best_depth)| depth > best_depth) {
						best = Some((-manifold.normal, depth));
					}
				}
			}

			best
		}
		Form::Mesh(mesh) => {
			let ends = [-half_height, half_height]
				.map(|height| solid.turn.conjugate() * (at + Vec3::Y * height - solid.at));
			let contact = mesh.deepest(ends, radius)?;
			Some((solid.turn * contact.normal, contact.depth))
		}
	}
}

struct ResolveOutcome {
	pos: Vec3,
	grounded: bool,
	ground_normal: Vec3,
	hit_any: bool,
}

fn resolve_character_pos(
	world: &World,
	around: &mut Around,
	ctrl: &CharacterController,
	min_ground_dot: f32,
	initial_pos: Vec3,
) -> ResolveOutcome {
	let body_extent =
		Vec3::new(ctrl.radius, ctrl.half_height + ctrl.radius, ctrl.radius) + ctrl.skin_width;
	let mut pos = initial_pos;
	let mut hit_any = false;
	let mut grounded = false;
	let mut ground_normal = Vec3::Y;

	for _ in 0..MAX_DEPENETRATION_PASSES {
		let from = pos;
		let mut depenetrated = false;

		for solid in around.reaching(world, pos - body_extent, pos + body_extent) {
			let Some((push, depth)) =
				way_out(from, ctrl.radius + ctrl.skin_width, ctrl.half_height, solid)
			else {
				continue;
			};

			pos += push * depth;
			hit_any = true;
			depenetrated = true;

			if push.y >= min_ground_dot {
				grounded = true;
				ground_normal = push;
			}
		}

		if !depenetrated {
			break;
		}
	}

	ResolveOutcome {
		pos,
		grounded,
		ground_normal,
		hit_any,
	}
}

/// Moves a kinematic entity with [`CharacterController`] and [`Transform3d`] by
/// `desired_delta`, applying collide-and-slide, slope clamping, and automatic
/// step-up over low ledges.
pub fn move_character(
	world: &mut World,
	entity: Entity,
	desired_delta: Vec3,
) -> Option<CharacterMoveResult> {
	collide_and_slide(world, desired_delta, Around::new(entity))
}

pub(super) fn collide_and_slide(
	world: &mut World,
	desired_delta: Vec3,
	mut around: Around,
) -> Option<CharacterMoveResult> {
	let entity = around.entity;
	let mut ctrl = *world.get_component::<CharacterController>(entity)?;
	let start_pos = world.get_component::<Transform3d>(entity)?.translation;
	let min_ground_dot = ctrl
		.max_slope_angle
		.clamp(MIN_SLOPE_ANGLE, MAX_SLOPE_ANGLE)
		.cos();

	let direct = resolve_character_pos(
		world,
		&mut around,
		&ctrl,
		min_ground_dot,
		start_pos + desired_delta,
	);
	let mut final_outcome = direct;
	let mut stepped_up = false;

	if let Some(stepped) = try_step_up(
		world,
		&mut around,
		&ctrl,
		min_ground_dot,
		start_pos,
		desired_delta,
		&final_outcome,
	) {
		final_outcome = stepped;
		stepped_up = true;
	}

	ctrl.grounded = final_outcome.grounded;
	ctrl.ground_normal = final_outcome.ground_normal;

	if let Some(stored) = world.get_component_mut::<CharacterController>(entity) {
		*stored = ctrl;
	}

	if let Some(tf) = world.get_component_mut::<Transform3d>(entity) {
		tf.translation = final_outcome.pos;
	}

	Some(CharacterMoveResult {
		translation: final_outcome.pos - start_pos,
		grounded: final_outcome.grounded,
		stepped_up,
		ground_normal: final_outcome.ground_normal,
	})
}

fn try_step_up(
	world: &World,
	around: &mut Around,
	ctrl: &CharacterController,
	min_ground_dot: f32,
	start_pos: Vec3,
	desired_delta: Vec3,
	direct: &ResolveOutcome,
) -> Option<ResolveOutcome> {
	let horiz = Vec3::new(desired_delta.x, 0.0, desired_delta.z);
	let direct_horiz = Vec3::new(direct.pos.x - start_pos.x, 0.0, direct.pos.z - start_pos.z);

	if !direct.hit_any
		|| ctrl.step_height <= MIN_STEP_HEIGHT
		|| horiz.length_squared() <= HORIZ_EPSILON_SQ
		|| direct_horiz.length_squared() >= horiz.length_squared() * STEP_BLOCKED_RATIO
	{
		return None;
	}

	let lifted = start_pos + Vec3::Y * ctrl.step_height + horiz;
	let step_top = resolve_character_pos(world, around, ctrl, min_ground_dot, lifted);
	let step_horiz = Vec3::new(
		step_top.pos.x - start_pos.x,
		0.0,
		step_top.pos.z - start_pos.z,
	);

	if step_horiz.length_squared() <= direct_horiz.length_squared() + STEP_GAIN_EPSILON_SQ {
		return None;
	}

	let landed = resolve_character_pos(
		world,
		around,
		ctrl,
		min_ground_dot,
		step_top.pos - Vec3::Y * (ctrl.step_height + STEP_DROP_MARGIN),
	);
	landed.grounded.then_some(landed)
}
