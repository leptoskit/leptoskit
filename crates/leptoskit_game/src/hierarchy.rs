//! Full 3D transforms ([`Transform3d`], [`GlobalTransform`]) and parent–child
//! scene graph hierarchy ([`Parent`], [`Children`], [`TransformHierarchyPlugin`]).
//!
//! Works alongside the legacy position-only [`Transform`](crate::Transform)
//! component so quick-start cube demos keep working untouched while full 3D
//! games get full TRS (translation, quaternion rotation, scale) and arbitrary
//! parent–child transform propagation with cycle detection.

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::ecs::hash::FastMap;
use crate::ecs::hash::FastSet;
use crate::world::Transform;
use crate::world::World;

/// Full 3D local transform (translation, unit quaternion rotation, non-uniform scale).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform3d {
	/// Position relative to parent (or world origin if root).
	pub translation: Vec3,
	/// Orientation as a unit quaternion.
	pub rotation: Quat,
	/// Scale along local X, Y, Z axes.
	pub scale: Vec3,
}

impl Default for Transform3d {
	fn default() -> Self {
		Self::IDENTITY
	}
}

impl From<Transform> for Transform3d {
	fn from(value: Transform) -> Self {
		Self::from_translation(Vec3::from_array(value.position))
	}
}

impl Transform3d {
	/// Identity transform at the origin with zero rotation and unit scale.
	pub const IDENTITY: Self = Self {
		translation: Vec3::ZERO,
		rotation: Quat::IDENTITY,
		scale: Vec3::ONE,
	};

	/// Creates a transform at `(x, y, z)` with identity rotation and unit scale.
	#[must_use]
	pub const fn from_xyz(x: f32, y: f32, z: f32) -> Self {
		Self {
			translation: Vec3::new(x, y, z),
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		}
	}

	/// Creates a transform from a translation vector.
	#[must_use]
	pub const fn from_translation(translation: Vec3) -> Self {
		Self {
			translation,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
		}
	}

	/// Creates a transform from a rotation quaternion.
	#[must_use]
	pub fn from_rotation(rotation: Quat) -> Self {
		Self {
			translation: Vec3::ZERO,
			rotation: rotation.normalize(),
			scale: Vec3::ONE,
		}
	}

	/// Creates a transform with uniform or non-uniform scale.
	#[must_use]
	pub const fn from_scale(scale: Vec3) -> Self {
		Self {
			translation: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale,
		}
	}

	/// Returns a copy with `rotation` normalized.
	#[must_use]
	pub fn with_rotation(mut self, rotation: Quat) -> Self {
		self.rotation = if rotation.length_squared() > 0.0 {
			rotation.normalize()
		} else {
			Quat::IDENTITY
		};

		self
	}

	/// Returns a copy with `scale`.
	#[must_use]
	pub const fn with_scale(mut self, scale: Vec3) -> Self {
		self.scale = scale;
		self
	}

	/// Orients the local `-Z` forward axis toward `target` with reference `up`.
	#[must_use]
	pub fn looking_at(mut self, target: Vec3, up: Vec3) -> Self {
		let dir = (target - self.translation).normalize_or_zero();

		if dir.length_squared() > 1.0e-8 {
			let ref_up = if dir.dot(up.normalize_or(Vec3::Y)).abs() > 0.999 {
				Vec3::X
			} else {
				up.normalize_or(Vec3::Y)
			};

			let right = dir.cross(ref_up).normalize_or(Vec3::X);
			let ortho_up = right.cross(dir).normalize_or(Vec3::Y);

			let basis = glam::Mat3::from_cols(right, ortho_up, -dir);
			self.rotation = Quat::from_mat3(&basis).normalize();
		}

		self
	}

	/// Computes the local `4×4` column-major TRS affine matrix (`T * R * S`).
	#[inline]
	#[must_use]
	pub fn to_matrix(&self) -> Mat4 {
		let rot = if self.rotation.is_finite() && self.rotation.length_squared() > 0.0 {
			self.rotation.normalize()
		} else {
			Quat::IDENTITY
		};

		Mat4::from_scale_rotation_translation(self.scale, rot, self.translation)
	}

	/// Local forward direction (`-Z` in right-handed Y-up convention).
	#[inline]
	#[must_use]
	pub fn forward(&self) -> Vec3 {
		self.rotation * Vec3::NEG_Z
	}

	/// Local right direction (`+X`).
	#[inline]
	#[must_use]
	pub fn right(&self) -> Vec3 {
		self.rotation * Vec3::X
	}

	/// Local up direction (`+Y`).
	#[inline]
	#[must_use]
	pub fn up(&self) -> Vec3 {
		self.rotation * Vec3::Y
	}

	/// Converts into a [`leptoskit_3d::Transform`].
	#[must_use]
	pub fn to_3d_transform(&self) -> leptoskit_3d::Transform {
		let rot = self.rotation.normalize();
		leptoskit_3d::Transform {
			translation: self.translation.to_array(),
			rotation: rot.to_array(),
			scale: self.scale.to_array(),
		}
	}
}

/// World-space affine matrix computed by [`propagate_transforms`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform(pub Mat4);

impl Default for GlobalTransform {
	fn default() -> Self {
		Self(Mat4::IDENTITY)
	}
}

impl GlobalTransform {
	/// Identity world transform.
	pub const IDENTITY: Self = Self(Mat4::IDENTITY);

	/// World-space origin of this entity.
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

	/// Transforms a local-space point into world space.
	#[inline]
	#[must_use]
	pub fn transform_point(&self, point: Vec3) -> Vec3 {
		self.0.transform_point3(point)
	}

	/// World-space forward direction (`-Z`).
	#[inline]
	#[must_use]
	pub fn forward(&self) -> Vec3 {
		(self.0.transform_vector3(Vec3::NEG_Z)).normalize_or(Vec3::NEG_Z)
	}

	/// Converts into a [`leptoskit_3d::Transform`].
	#[must_use]
	pub fn to_3d_transform(&self) -> leptoskit_3d::Transform {
		let (scale, rotation, translation) = self.0.to_scale_rotation_translation();
		leptoskit_3d::Transform {
			translation: translation.to_array(),
			rotation: rotation.normalize().to_array(),
			scale: scale.to_array(),
		}
	}
}

/// Parent link in the 3D scene hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Parent(pub Entity);

/// Ordered child list maintained automatically by [`set_parent`] / [`detach_parent`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Children(pub Vec<Entity>);

/// Attaches `child` beneath `parent`, updating both [`Parent`] and [`Children`].
///
/// Returns `false` (leaving the hierarchy untouched) if either entity is dead,
/// `child == parent`, or parenting would introduce a cycle.
pub fn set_parent(world: &mut World, child: Entity, parent: Entity) -> bool {
	if child == parent || !world.is_alive(child) || !world.is_alive(parent) {
		return false;
	}

	// Walk ancestors of `parent` to prevent cycles.
	let mut cursor = Some(parent);
	let mut hops = 0_usize;

	while let Some(ancestor) = cursor {
		if ancestor == child || hops > 1024 {
			return false;
		}

		cursor = world.get_component::<Parent>(ancestor).map(|p| p.0);

		hops += 1;
	}

	detach_parent(world, child);
	world.insert_component(child, Parent(parent));

	if let Some(children) = world.get_component_mut::<Children>(parent) {
		if !children.0.contains(&child) {
			children.0.push(child);
		}
	} else {
		world.insert_component(parent, Children(vec![child]));
	}

	true
}

/// Detaches `child` from its current parent (if any).
pub fn detach_parent(world: &mut World, child: Entity) {
	if let Some(old_parent) = world.remove_component::<Parent>(child)
		&& let Some(children) = world.get_component_mut::<Children>(old_parent.0)
	{
		children.0.retain(|&e| e != child);
	}
}

/// Reusable scratch buffers for zero-allocation hierarchy propagation.
#[derive(Default)]
struct HierarchyScratch {
	locals: FastMap<Entity, Mat4>,
	parents: FastMap<Entity, Entity>,
	resolved: FastMap<Entity, Mat4>,
	visiting: FastSet<Entity>,
	order: Vec<Entity>,
}

/// Propagates local [`Transform3d`] (and legacy [`Transform`]) down [`Parent`]
/// chains into [`GlobalTransform`] components, inserting [`GlobalTransform`]
/// automatically on any entity that has a local transform.
pub fn propagate_transforms(world: &mut World) {
	let mut scratch = world
		.remove_resource::<HierarchyScratch>()
		.unwrap_or_default();
	scratch.locals.clear();
	scratch.parents.clear();
	scratch.resolved.clear();
	scratch.visiting.clear();
	scratch.order.clear();

	world.for_each_read::<(Entity, &Transform3d)>(|(entity, tf)| {
		scratch.locals.insert(entity, tf.to_matrix());
		scratch.order.push(entity);
	});
	// Also pick up legacy Transform entities that don't have Transform3d.
	world.for_each_read::<(Entity, &Transform)>(|(entity, tf)| {
		if let std::collections::hash_map::Entry::Vacant(entry) = scratch.locals.entry(entity) {
			entry.insert(Mat4::from_translation(Vec3::from_array(tf.position)));
			scratch.order.push(entity);
		}
	});
	world.for_each_read::<(Entity, &Parent)>(|(entity, parent)| {
		if world.is_alive(parent.0) {
			scratch.parents.insert(entity, parent.0);
		}
	});

	for i in 0..scratch.order.len() {
		let entity = scratch.order[i];
		resolve_entity_global(entity, &mut scratch);
	}

	for &entity in &scratch.order {
		if let Some(&mat) = scratch.resolved.get(&entity) {
			if let Some(global) = world.get_component_mut::<GlobalTransform>(entity) {
				global.0 = mat;
			} else {
				world.insert_component(entity, GlobalTransform(mat));
			}
		}
	}

	world.insert(scratch);
}

fn resolve_entity_global(entity: Entity, scratch: &mut HierarchyScratch) -> Mat4 {
	if let Some(&cached) = scratch.resolved.get(&entity) {
		return cached;
	}

	if !scratch.visiting.insert(entity) {
		// Cycle guard: break cycles cleanly with local matrix.
		return scratch
			.locals
			.get(&entity)
			.copied()
			.unwrap_or(Mat4::IDENTITY);
	}

	let local = scratch
		.locals
		.get(&entity)
		.copied()
		.unwrap_or(Mat4::IDENTITY);
	let global = if let Some(&parent) = scratch.parents.get(&entity) {
		let parent_global = resolve_entity_global(parent, scratch);
		parent_global * local
	} else {
		local
	};

	scratch.visiting.remove(&entity);
	scratch.resolved.insert(entity, global);
	global
}

/// Plugin that runs [`propagate_transforms`] every frame in [`Stage::PostUpdate`].
#[derive(Debug, Default, Clone, Copy)]
pub struct TransformHierarchyPlugin;

impl GamePlugin for TransformHierarchyPlugin {
	fn build(&self, app: &mut GameApp) {
		app.add_system(
			Stage::PostUpdate,
			SystemConfig::new("transform_hierarchy_propagate", propagate_transforms),
		);
	}
}

#[cfg(test)]
mod tests {
	use std::f32::consts::FRAC_PI_2;

	use super::*;

	#[test]
	fn parent_child_transforms_compose_and_reject_cycles() {
		let mut app = GameApp::new();
		app.add_plugin(TransformHierarchyPlugin);

		let root =
			app.world_mut().spawn((Transform3d::from_xyz(10.0, 0.0, 0.0)
				.with_rotation(Quat::from_rotation_y(FRAC_PI_2)),));
		let child = app
			.world_mut()
			.spawn((Transform3d::from_xyz(0.0, 0.0, 2.0),));
		let grandchild = app
			.world_mut()
			.spawn((Transform3d::from_xyz(0.0, 3.0, 0.0),));

		assert!(set_parent(app.world_mut(), child, root));
		assert!(set_parent(app.world_mut(), grandchild, child));
		// Direct & indirect cycles are rejected cleanly.
		assert!(!set_parent(app.world_mut(), root, root));
		assert!(!set_parent(app.world_mut(), root, grandchild));

		app.step_fixed();

		// Rotating (0, 0, 2) by +90° around Y gives (+2, 0, 0), translated by (10, 0, 0) => (12, 0, 0).
		let child_pos = app
			.world()
			.get_component::<GlobalTransform>(child)
			.unwrap()
			.translation();
		assert!((child_pos - Vec3::new(12.0, 0.0, 0.0)).length() < 1.0e-4);

		let grand_pos = app
			.world()
			.get_component::<GlobalTransform>(grandchild)
			.unwrap()
			.translation();
		assert!((grand_pos - Vec3::new(12.0, 3.0, 0.0)).length() < 1.0e-4);

		// Detaching reverts child to local space.
		detach_parent(app.world_mut(), child);
		app.step_fixed();
		let detached_pos = app
			.world()
			.get_component::<GlobalTransform>(child)
			.unwrap()
			.translation();
		assert!((detached_pos - Vec3::new(0.0, 0.0, 2.0)).length() < 1.0e-4);
	}
}
