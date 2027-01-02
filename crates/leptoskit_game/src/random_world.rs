//! Worlds full of colliders at random, in which things happen, for tests that
//! compare a quick search with a look at everything.

use std::sync::Arc;
use std::sync::LazyLock;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;

use crate::ecs::Entity;
use crate::hierarchy::Transform3d;
use crate::physics::CharacterController;
use crate::physics::Collider;
use crate::triangle_mesh::MeshCollider;
use crate::triangle_mesh::TriangleMesh;
use crate::world::World;

/// A pebble, a ring to step through, and a floor.
static MESHES: LazyLock<[Arc<TriangleMesh>; 3]> = LazyLock::new(|| {
	let plain = ProceduralMaterial::new;
	let models = [
		Asset::sphere(0.4, 8, 6, plain()),
		Asset::torus(3.0, 0.5, 16, 8, plain()),
		Asset::plane(40.0, 25.0, 12, plain()),
	];

	models.map(|model| Arc::new(TriangleMesh::new(model.pieces()).unwrap()))
});

/// Numbers that look random and are the same every time.
pub(crate) struct Dice {
	state: u64,
	/// How far away anything is at most, in metres.
	furthest: f32,
}

impl Dice {
	pub fn new(seed: u64, furthest: f32) -> Self {
		Self {
			state: seed,
			furthest,
		}
	}

	/// A number between the two.
	pub fn roll(&mut self, from: f32, to: f32) -> f32 {
		self.state = self
			.state
			.wrapping_mul(0x5851_f42d_4c95_7f2d)
			.wrapping_add(0x1405_7b7e_f767_814f);

		from + (to - from) * ((self.state >> 40) as f32 / (1_u64 << 24) as f32)
	}

	/// One of the first `count` numbers from 0.
	pub fn below(&mut self, count: usize) -> usize {
		self.roll(0.0, count as f32) as usize % count
	}

	/// Most are close together. Some are far off, or nowhere.
	pub fn point(&mut self) -> Vec3 {
		let far = [30.0, 30.0, 30.0, 30.0, 3.0e3, 3.0e7, f32::INFINITY][self.below(7)];
		let far = far.min(self.furthest);

		Vec3::new(
			self.roll(-1.0, 1.0),
			self.roll(-0.1, 0.1),
			self.roll(-1.0, 1.0),
		) * far
	}

	pub fn place(&mut self) -> Transform3d {
		let mut place = Transform3d::from_translation(self.point());
		place.rotation = Quat::from_rotation_y(self.roll(0.0, 6.0));

		if self.below(2) == 0 {
			place.rotation *= Quat::from_rotation_x(self.roll(-1.0, 1.0));
		}

		place
	}

	pub fn collider(&mut self) -> Collider {
		let size = [0.1, 1.0, 1.0, 1.0, 9.0, 70.0, 900.0][self.below(7)];
		let mut half = || self.roll(0.05, 1.0) * size;
		let half = Vec3::new(half(), half(), half());
		let mut collider = match self.below(8) {
			0 => Collider::plane(Vec3::Y, self.roll(-2.0, 2.0)),
			1 => Collider::sphere(half.x),
			2 => Collider::capsule(half.x, half.y),
			_ => Collider::cuboid(half),
		};
		collider.offset = half * self.roll(-0.5, 0.5);
		collider.is_sensor = self.below(6) == 0;
		collider.layer = [1, 1, 2, 6, 1 << 31, 0][self.below(6)];

		collider
	}

	pub fn mesh(&mut self) -> MeshCollider {
		let mesh = &MESHES[self.below(MESHES.len())];
		MeshCollider::new(Arc::clone(mesh)).on_layers([1, 1, 2, 6, 0][self.below(5)])
	}

	/// Puts something into the world that has a collider, or one of each kind.
	pub fn spawn(&mut self, world: &mut World) -> Entity {
		let place = self.place();

		match self.below(8) {
			0 | 1 => world.spawn((place, self.mesh())),
			2 => world.spawn((place, self.collider(), self.mesh())),
			_ => world.spawn((place, self.collider())),
		}
	}
}

/// Something that can happen to a world between two steps.
pub(crate) fn happen(world: &mut World, dice: &mut Dice, all: &mut Vec<Entity>) {
	let any = all.get(dice.below(all.len().max(1))).copied();
	let Some(entity) = any.filter(|_| dice.below(3) > 0) else {
		all.push(dice.spawn(world));
		return;
	};

	match dice.below(12) {
		0 => {
			world.despawn(entity);
		}
		1 | 2 => {
			let by = Vec3::new(dice.roll(-3.0, 3.0), 0.0, dice.roll(-3.0, 3.0));

			if let Some(place) = world.get_component_mut::<Transform3d>(entity) {
				place.translation += by;
			}
		}
		3 => {
			world.insert_component(entity, dice.place());
		}
		4 => {
			world.insert_component(entity, dice.collider());
		}
		5 => {
			world.remove_component::<Collider>(entity);
		}
		6 => {
			world.remove_component::<Transform3d>(entity);
		}
		7 => {
			world.insert_component(entity, CharacterController::default());
		}
		8 => {
			world.remove_component::<CharacterController>(entity);
		}
		9 => {
			world.insert_component(entity, dice.mesh());
		}
		10 => {
			world.remove_component::<MeshCollider>(entity);
		}
		_ => world.for_each::<(&mut Transform3d, &Collider)>(|(place, _)| {
			place.translation.x += 0.7;
		}),
	}
}
