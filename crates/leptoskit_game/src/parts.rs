//! [`Parts3d`]: the parts of a model that a game moves, turns, and hides.

use std::collections::BTreeMap;

use glam::Mat3;
use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use glam::Vec4;
use leptoskit_3d::Asset;
use leptoskit_3d::NodeId;
use leptoskit_3d::Op;
use leptoskit_3d::PartPose;

/// Moves, turns, and hides named parts of the model that an entity's
/// [`Mesh3d`](crate::Mesh3d) draws: the lid of a chest, or a cup that someone
/// has taken from a table.
///
/// It maps the name a part has in the model's file to a [`Part3d`]. A part that
/// is not in it is where the file has it. [`Asset::node_names`] lists them.
///
/// # Which way is up
///
/// A [`Part3d`] is in the **model's** frame: along the axes of the model as a
/// whole, in its metres, however the part itself is turned or scaled in the
/// file. `Vec3::Y * 0.5` lifts any part by half a metre. The entity's
/// [`Transform3d`](crate::Transform3d) comes after that, so in a model that is
/// turned round the part is moved the other way, and in one that is twice as
/// large it is moved twice as far.
///
/// A part turns about its own origin, and takes along every part that hangs
/// from it, which can be moved within that. While a clip plays, all this is on
/// top of the clip: if the clip turns the part, it turns the change with it.
///
/// This changes the picture and its shadow. What the physics is told of the
/// model, such as a [`MeshCollider`](crate::MeshCollider), stays as it is.
///
/// # What it costs
///
/// Only what changed is sent to the scene, and a model without this component
/// costs nothing. The parts are drawn where they are in each frame, not between
/// two steps, so move them in [`Stage::Update`](crate::Stage::Update).
///
/// A name that the model does not have is an [`Error::Part`](crate::Error::Part)
/// from the frame that would draw it, and from every one until it is put right.
///
/// ```
/// use leptoskit_game::Part3d;
/// use leptoskit_game::Parts3d;
/// use leptoskit_game::World;
/// use leptoskit_game::glam::Quat;
/// use leptoskit_game::glam::Vec3;
///
/// let mut world = World::new();
/// let chest = world.spawn((Parts3d::default().with("key", Part3d::HIDDEN),));
///
/// // Later, the lid swings open and rises a little.
/// let parts = world.get_component_mut::<Parts3d>(chest).unwrap();
/// let lid = parts.part("lid");
/// lid.rotation = Quat::from_rotation_x(-1.2);
/// lid.translation = Vec3::Y * 0.05;
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts3d(pub BTreeMap<String, Part3d>);

impl Parts3d {
	/// The same, with `part` in place of what was said of the part `name`.
	#[must_use]
	pub fn with(mut self, name: &str, part: Part3d) -> Self {
		*self.part(name) = part;
		self
	}

	/// The part `name`, to change. It is at rest until then.
	pub fn part(&mut self, name: &str) -> &mut Part3d {
		self.0.entry(name.to_owned()).or_default()
	}
}

/// How a part of a model differs from the model's file. See [`Parts3d`] for the
/// frame it is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part3d {
	/// How far it is from its place, in metres along the model's axes.
	pub translation: Vec3,
	/// How it is turned about its own origin, by the model's axes.
	pub rotation: Quat,
	/// Whether it is drawn, with all that hangs from it.
	pub visible: bool,
}

impl Part3d {
	/// Where and how the model's file has it.
	pub const REST: Self = Self {
		translation: Vec3::ZERO,
		rotation: Quat::IDENTITY,
		visible: true,
	};
	/// Not drawn.
	pub const HIDDEN: Self = Self {
		visible: false,
		..Self::REST
	};

	/// A part moved by `translation`.
	#[must_use]
	pub const fn from_translation(translation: Vec3) -> Self {
		Self {
			translation,
			..Self::REST
		}
	}

	/// A part turned by `rotation`.
	#[must_use]
	pub const fn from_rotation(rotation: Quat) -> Self {
		Self {
			rotation,
			..Self::REST
		}
	}
}

impl Default for Part3d {
	fn default() -> Self {
		Self::REST
	}
}

/// A part that cannot be as a game asks, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
	pub(crate) part: String,
	pub(crate) why: &'static str,
}

/// What a node of the scene was last told about its model's parts.
#[derive(Debug, Default)]
pub(crate) struct HeldParts(BTreeMap<String, Held>);

#[derive(Debug)]
struct Held {
	rest: Rest,
	part: Part3d,
}

impl HeldParts {
	/// Brings `node`, which shows `asset`, to what `wanted` says. A part that is
	/// refused stays as it was, and keeps no other from changing.
	pub(crate) fn follow(
		&mut self,
		wanted: &Parts3d,
		node: NodeId,
		asset: &Asset,
		ops: &mut Vec<Op>,
	) -> Result<(), Refused> {
		self.release(node, ops, |name| !wanted.0.contains_key(name));
		let mut outcome = Ok(());

		for (name, part) in &wanted.0 {
			if let Err(why) = self.change(name, part, node, asset, ops) {
				outcome = outcome.and(Err(Refused {
					part: name.clone(),
					why,
				}));
			}
		}

		outcome
	}

	/// Puts the parts of `node` whose names are `free` back as the file has them.
	pub(crate) fn release(&mut self, node: NodeId, ops: &mut Vec<Op>, free: impl Fn(&str) -> bool) {
		for (name, held) in self.0.extract_if(.., |name, _| free(name)) {
			if held.part.visible != Part3d::REST.visible {
				ops.push(show_op(node, name.clone(), true));
			}

			if !held.part.is_in_place() {
				ops.push(move_op(node, name, leptoskit_3d::Transform::IDENTITY));
			}
		}
	}

	fn change(
		&mut self,
		name: &str,
		part: &Part3d,
		node: NodeId,
		asset: &Asset,
		ops: &mut Vec<Op>,
	) -> Result<(), &'static str> {
		let held = match self.0.get_mut(name) {
			Some(held) => held,
			None => self.0.entry(name.to_owned()).or_insert(Held {
				rest: Rest::of(name, asset)
					.ok_or("the model has no part of that name (`Asset::node_names` lists them)")?,
				part: Part3d::REST,
			}),
		};

		if (held.part.translation, held.part.rotation) != (part.translation, part.rotation) {
			ops.push(move_op(node, name.to_owned(), held.rest.offset(part)?));
		}

		if held.part.visible != part.visible {
			ops.push(show_op(node, name.to_owned(), part.visible));
		}

		held.part = *part;

		Ok(())
	}
}

impl Part3d {
	fn is_in_place(&self) -> bool {
		(self.translation, self.rotation) == (Self::REST.translation, Self::REST.rotation)
	}
}

/// How a part lies in its model at rest, to say in the part's own frame what a
/// game says in the model's.
#[derive(Debug)]
struct Rest {
	/// The part's axes in the model, each of length one. Three axes at right
	/// angles, unless a part above it is stretched one way and turned another.
	axes: Mat3,
	/// From metres along the model's axes to the part's units along its own.
	/// `None` when the part has no size along one of them.
	inward: Option<Mat3>,
}

impl Rest {
	/// How the part `name` of `asset` lies, if there is one.
	fn of(name: &str, asset: &Asset) -> Option<Self> {
		let part = asset.parts().find(|part| part.name == name)?;
		let mut above = Mat3::IDENTITY;
		let mut next = part.parent;

		while let Some(parent) = next.and_then(|parent| asset.parts().nth(parent)) {
			above = turn_and_scale(&parent.rest) * above;
			next = parent.parent;
		}

		let turned = above * Mat3::from_quat(part.rest.rotation);
		let outward = turned * Mat3::from_diagonal(part.rest.scale);

		Some(Self {
			axes: Mat3::from_cols(
				turned.x_axis.normalize_or_zero(),
				turned.y_axis.normalize_or_zero(),
				turned.z_axis.normalize_or_zero(),
			),
			inward: (outward.determinant() != 0.0).then(|| outward.inverse()),
		})
	}

	/// What [`Op::SetPartOffset`] has to be told for the part to be as `part`
	/// says.
	fn offset(&self, part: &Part3d) -> Result<leptoskit_3d::Transform, &'static str> {
		let moved = match &self.inward {
			Some(inward) => *inward * part.translation,
			None if part.translation == Vec3::ZERO => Vec3::ZERO,
			None => return Err("it has a scale of zero in the model, so it cannot be moved"),
		};
		// In a mirror a turn goes the other way round.
		let hand = self.axes.determinant().signum();
		let axis = hand * (self.axes.transpose() * part.rotation.xyz());
		let turned = Quat::from_vec4(Vec4::from((axis, part.rotation.w)));

		Ok(leptoskit_3d::Transform {
			translation: moved.to_array(),
			rotation: turned.normalize().to_array(),
			..leptoskit_3d::Transform::IDENTITY
		})
	}
}

fn turn_and_scale(place: &PartPose) -> Mat3 {
	Mat3::from_quat(place.rotation) * Mat3::from_diagonal(place.scale)
}

fn move_op(node: NodeId, part: String, offset: leptoskit_3d::Transform) -> Op {
	Op::SetPartOffset {
		node,
		part,
		offset,
		seconds: 0.0,
	}
}

fn show_op(node: NodeId, part: String, visible: bool) -> Op {
	Op::SetPartVisible {
		node,
		part,
		visible,
	}
}

/// Every node index of `asset` ordered with parents strictly before children,
/// preserving deterministic file order among siblings.
pub(crate) fn topological_node_order(asset: &Asset) -> Vec<usize> {
	let parts: Vec<Option<usize>> = asset.parts().map(|part| part.parent).collect();
	let count = parts.len();
	let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
	let mut roots = Vec::new();

	for (index, parent) in parts.iter().copied().enumerate() {
		match parent {
			Some(parent_idx) if parent_idx < count && parent_idx != index => {
				children[parent_idx].push(index);
			}
			_ => roots.push(index),
		}
	}

	let mut order = Vec::with_capacity(count);
	let mut visited = vec![false; count];
	let mut stack: Vec<usize> = roots.into_iter().rev().collect();

	while let Some(node) = stack.pop() {
		if visited[node] {
			continue;
		}

		visited[node] = true;
		order.push(node);
		push_unvisited_children(&children[node], &visited, &mut stack);
	}

	// Include any detached cycle nodes deterministically if a malformed asset exists.
	for (index, &was_visited) in visited.iter().enumerate() {
		if !was_visited {
			order.push(index);
		}
	}

	order
}

fn push_unvisited_children(children: &[usize], visited: &[bool], stack: &mut Vec<usize>) {
	for &child in children.iter().rev() {
		if !visited[child] {
			stack.push(child);
		}
	}
}

/// Cumulative rest-pose matrix from each node's local space to model space.
pub(crate) fn rest_model_matrices(asset: &Asset) -> Vec<Mat4> {
	let parts: Vec<(Option<usize>, PartPose)> =
		asset.parts().map(|part| (part.parent, part.rest)).collect();
	let mut matrices = vec![Mat4::IDENTITY; parts.len()];

	for index in topological_node_order(asset) {
		let (parent, rest) = parts[index];
		let above = parent
			.and_then(|parent_idx| matrices.get(parent_idx).copied())
			.unwrap_or(Mat4::IDENTITY);
		matrices[index] = above * rest.to_matrix();
	}

	matrices
}

#[cfg(test)]
#[path = "../tests/support/cart.rs"]
pub(crate) mod cart;

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use glam::Mat4;
	use leptoskit_3d::ProceduralMaterial;

	use super::cart::boxes;
	use super::cart::cart;
	use super::*;
	use crate::Error;
	use crate::dice::Dice;
	use crate::ecs::Entity;
	use crate::hierarchy::Transform3d;
	use crate::hierarchy::propagate_transforms;
	use crate::render3d::Mesh3d;
	use crate::scene_sync::SceneSync;
	use crate::world::World;

	/// A cart that has been turned round, and the scene it is drawn in.
	struct Yard {
		world: World,
		scene: leptoskit_3d::World,
		sync: SceneSync,
		cart: Entity,
	}

	impl Yard {
		fn new(parts: Parts3d) -> Self {
			let mut world = World::new();
			let place = Transform3d {
				rotation: Quat::from_rotation_y(2.0),
				..Transform3d::from_xyz(3.0, 1.0, -2.0)
			};
			let cart = world.spawn((place, Mesh3d::new(cart()), parts));
			Self {
				world,
				scene: SceneSync::scene(),
				sync: SceneSync::default(),
				cart,
			}
		}

		fn frame(&mut self) -> Result<(), Error> {
			propagate_transforms(&mut self.world);
			let answer = self
				.sync
				.sync(&mut self.world, &mut self.scene, &mut |_, _, _| Vec::new());
			self.scene.advance(0.0);
			answer
		}

		fn parts(&mut self) -> &mut Parts3d {
			self.world.get_component_mut(self.cart).unwrap()
		}

		/// Asserts that a ray at the middle of each side of each box meets that
		/// box there, or nothing of it when it is hidden.
		fn assert_shows(&self, parts: &Parts3d) {
			let place = self.world.get_component::<Transform3d>(self.cart).unwrap();
			let to_world = Mat4::from_scale_rotation_translation(
				place.scale,
				place.rotation,
				place.translation,
			);
			let is_hidden = |name| parts.0.get(name).is_some_and(|part| !part.visible);
			// Everything hangs from this one, which has no box of its own.
			let mut hidden = is_hidden("upright");

			for part in boxes(|name, origin| moved(parts, name, origin)) {
				hidden |= is_hidden(part.name);

				for side in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
					let to_world = to_world * part.to_model;
					let at = to_world.transform_point3(side * part.half);
					let out = to_world.transform_vector3(side).normalize();
					let found = self.finds(part.name, at + out * 0.01, -out);
					assert_eq!(found, !hidden, "{} {side}, {parts:?}", part.name);
				}
			}
		}

		/// Whether a ray from `eye` meets the box `name` after a centimetre.
		fn finds(&self, name: &str, eye: Vec3, forwards: Vec3) -> bool {
			let hits = self
				.scene
				.raycast(eye.to_array(), forwards.to_array(), 0.02);
			hits.iter()
				.any(|hit| hit.part == name && (hit.distance - 0.01).abs() < 1.0e-3)
		}
	}

	/// What `parts` does to the part `name`, which rests at `origin`, and to all
	/// that hangs from it, in the frame of the model.
	fn moved(parts: &Parts3d, name: &str, origin: Vec3) -> Mat4 {
		let part = parts.0.get(name).copied().unwrap_or_default();
		Mat4::from_translation(origin + part.translation)
			* Mat4::from_quat(part.rotation)
			* Mat4::from_translation(-origin)
	}

	fn tilted(x: f32, y: f32, z: f32) -> Part3d {
		Part3d {
			translation: Vec3::new(x, y, z),
			rotation: Quat::from_euler(glam::EulerRot::XYZ, z, x * 2.0, y),
			visible: true,
		}
	}

	#[test]
	fn a_part_moves_along_the_axes_of_the_model() {
		let parts = Parts3d::default();
		let mut yard = Yard::new(parts.clone());
		yard.frame().unwrap();
		yard.assert_shows(&parts);

		for name in ["cart", "lid", "handle"] {
			for part in [
				Part3d::from_translation(Vec3::Y * 0.5),
				Part3d::from_rotation(Quat::from_rotation_x(0.8)),
				tilted(0.3, -0.7, 0.4),
				Part3d::HIDDEN,
			] {
				let parts = Parts3d::default().with(name, part);
				*yard.parts() = parts.clone();
				yard.frame().unwrap();
				yard.assert_shows(&parts);
			}
		}
	}

	#[test]
	fn a_part_goes_along_with_the_one_it_hangs_from() {
		let parts = Parts3d::default()
			.with("upright", tilted(0.0, 0.1, 0.2))
			.with("cart", tilted(0.2, 0.5, -0.3))
			.with("handle", tilted(-0.4, 0.3, 0.9));
		let mut yard = Yard::new(parts.clone());
		yard.frame().unwrap();
		yard.assert_shows(&parts);
	}

	/// Changes the parts, the model, or whether it is drawn, as a game might.
	fn meddle(yard: &mut Yard, dice: &mut Dice) {
		let name = ["upright", "cart", "lid", "handle"][dice.roll(4)];
		let mut roll = || dice.roll(5) as f32 * 0.2 - 0.4;
		let part = tilted(roll(), roll(), roll());

		match dice.roll(8) {
			0..3 => *yard.parts().part(name) = part,
			3 => yard.parts().part(name).visible = false,
			4 => {
				yard.parts().0.remove(name);
			}
			5 => {
				yard.world.remove_component::<Parts3d>(yard.cart);
				yard.frame().unwrap();
				yard.assert_shows(&Parts3d::default());
				yard.world.insert_component(yard.cart, Parts3d::default());
			}
			6 => yard.mesh().asset = cart(),
			_ => {
				yard.mesh().visible = false;
				yard.frame().unwrap();
				yard.mesh().visible = true;
			}
		}
	}

	impl Yard {
		fn mesh(&mut self) -> &mut Mesh3d {
			self.world.get_component_mut(self.cart).unwrap()
		}
	}

	#[test]
	fn the_scene_shows_what_the_component_says_however_it_got_there() {
		for seed in 0..10 {
			let mut dice = Dice::new(seed);
			let mut yard = Yard::new(Parts3d::default());

			for _ in 0..60 {
				meddle(&mut yard, &mut dice);
				yard.frame().unwrap();
				let parts = yard.parts().clone();
				yard.assert_shows(&parts);
			}
		}
	}

	#[test]
	fn a_part_the_model_lacks_is_an_error_until_it_is_put_right() {
		let raised = Part3d::from_translation(Vec3::Y);
		let parts = Parts3d::default().with("lid", raised);
		let mut yard = Yard::new(parts.clone().with("lod", Part3d::REST));

		for _ in 0..2 {
			let error = yard.frame().unwrap_err();
			assert!(
				matches!(&error, Error::Part { entity, part, .. } if *entity == yard.cart && part == "lod"),
				"{error}"
			);
			// The rest of the scene is brought up to date all the same.
			yard.assert_shows(&parts);
		}

		yard.parts().0.remove("lod");
		yard.frame().unwrap();
		yard.assert_shows(&parts);

		// Another model may have what this one lacks, and lack what it has.
		yard.mesh().asset = Arc::new(Asset::box_mesh([1.0; 3], ProceduralMaterial::new()));
		assert!(matches!(yard.frame(), Err(Error::Part { part, .. }) if part == "lid"));
		yard.mesh().asset = cart();
		yard.frame().unwrap();
		yard.parts().part("lod");
		yard.frame().unwrap_err();
		yard.world.despawn(yard.cart);
		yard.frame().unwrap();
	}

	#[test]
	fn a_flat_part_can_be_turned_and_hidden_but_not_moved() {
		let flat = Rest {
			axes: Mat3::IDENTITY,
			inward: None,
		};
		assert!(flat.offset(&Part3d::HIDDEN).is_ok());
		assert!(
			flat.offset(&Part3d::from_rotation(Quat::from_rotation_z(0.5)))
				.is_ok()
		);
		assert!(flat.offset(&tilted(0.0, 0.1, 0.0)).is_err());
	}
}
