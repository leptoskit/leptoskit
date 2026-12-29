//! Models as something solid: people walk on them, and rays and balls stop at
//! them. The models are made in code.

use std::sync::Arc;

use glam::Quat;
use glam::Vec2;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::CharacterController;
use leptoskit_game::CharacterMoveResult;
use leptoskit_game::Collider;
use leptoskit_game::Entity;
use leptoskit_game::MeshCollider;
use leptoskit_game::Transform3d;
use leptoskit_game::TriangleMesh;
use leptoskit_game::World;
use leptoskit_game::move_character;
use leptoskit_game::physics_raycast;
use leptoskit_game::physics_sphere_cast;

/// How far from the middle of the hills their edges are, in metres.
const HALF: f32 = 20.0;
/// How many squares the hills have to each side.
const SQUARES: u32 = 160;

fn material(name: &str) -> ProceduralMaterial {
	ProceduralMaterial::new().named(name)
}

fn height(x: f32, z: f32) -> f32 {
	(x * 0.5).sin() * 0.6 + (z * 0.8 + x).sin() * 0.25 + (x * 7.0).sin() * (z * 6.0).cos() * 0.02
}

/// Hills with small bumps on them.
fn hills() -> Asset {
	let row = SQUARES + 1;
	let at = |index: u32| index as f32 / SQUARES as f32 * HALF * 2.0 - HALF;
	let points: Vec<Vec3> = (0..row * row)
		.map(|index| (at(index % row), at(index / row)))
		.map(|(x, z)| Vec3::new(x, height(x, z), z))
		.collect();
	let corners: Vec<u32> = (0..row * row)
		.filter(|index| index % row < SQUARES && index / row < SQUARES)
		.flat_map(|index| [0, row, row + 1, 0, row + 1, 1].map(|by| index + by))
		.collect();
	let up = vec![Vec3::Y; points.len()];
	let uvs = vec![Vec2::ZERO; points.len()];

	Asset::from_mesh_data("hills", &points, &up, &uvs, &corners, material("grass"))
}

fn solid(models: &[Asset]) -> MeshCollider {
	let mesh = TriangleMesh::new(models.iter().flat_map(Asset::pieces));
	MeshCollider::new(Arc::new(mesh.unwrap()))
}

fn at(point: Vec3) -> Transform3d {
	Transform3d::from_translation(point)
}

fn place_of(world: &World, entity: Entity) -> Vec3 {
	world
		.get_component::<Transform3d>(entity)
		.unwrap()
		.translation
}

/// How high the middle of a character is over its lowest point.
fn middle(controller: &CharacterController) -> f32 {
	controller.radius + controller.half_height
}

/// Someone whose feet are at `point`.
fn walker(world: &mut World, point: Vec3, controller: CharacterController) -> Entity {
	world.spawn((at(point + Vec3::Y * middle(&controller)), controller))
}

/// Walks `count` steps of `by`, and falls a little with each.
fn walk(world: &mut World, walker: Entity, by: Vec3, count: usize) -> Vec<CharacterMoveResult> {
	(0..count)
		.map(|_| move_character(world, walker, by - Vec3::Y * 0.03).unwrap())
		.collect()
}

fn down(world: &World, from: Vec3) -> Option<f32> {
	physics_raycast(world, from, Vec3::NEG_Y, 50.0, u32::MAX).map(|hit| hit.point.y)
}

#[test]
fn someone_walks_over_hills_and_stays_on_top() {
	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, solid(&[hills()])));

	for turn in 0..12 {
		let way = Quat::from_rotation_y(turn as f32 * 0.52) * Vec3::X;
		let controller = CharacterController::default();
		let start = Vec3::new(0.3, height(0.3, 0.2) + 0.1, 0.2);
		let entity = walker(&mut world, start, controller);
		let mut on_ground = 0;

		for step in 0..600 {
			let moved = walk(&mut world, entity, way * 0.025, 1)[0];
			on_ground += usize::from(moved.grounded);
			let place = place_of(&world, entity);
			let sole = place.y - middle(&controller) - height(place.x, place.z);
			// On a slope, a round end touches beside its lowest point.
			assert!(
				(-0.02..0.12).contains(&sole),
				"{sole} over the ground, {step}"
			);
		}

		assert!(on_ground > 570, "on the ground in {on_ground} steps of 600");
		let went = place_of(&world, entity) - start;
		assert!(went.dot(way) > 11.0, "it got {went} along {way}");
		world.despawn(entity);
	}
}

#[test]
fn a_wall_stops_someone_and_a_step_lifts_them() {
	// A floor, a step of a quarter of a metre at 1 m, and a wall at 3 m.
	let floor = Asset::plane(20.0, 20.0, 4, material("mud"));
	let mut world = World::new();
	world.spawn((Transform3d::IDENTITY, solid(&[floor])));
	let step = solid(&[Asset::box_mesh([4.0, 0.5, 4.0], material("stone"))]);
	world.spawn((at(Vec3::X * 3.0), step));
	let wall = solid(&[Asset::plane(4.0, 4.0, 1, material("plaster"))]);
	let mut upright = at(Vec3::new(3.0, 1.0, 0.0));
	upright.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
	world.spawn((upright, wall));

	let controller = CharacterController::default();
	let entity = walker(&mut world, Vec3::ZERO, controller);
	let steps = walk(&mut world, entity, Vec3::X * 0.15, 30);
	assert!(steps.iter().any(|step| step.stepped_up));
	let place = place_of(&world, entity);
	let sole = place.y - middle(&controller);
	assert!((sole - 0.25).abs() < 0.03, "it stands at {sole}");
	let to_wall = 3.0 - place.x;
	let reach = controller.radius + controller.skin_width;
	assert!((to_wall - reach).abs() < 0.03, "{to_wall} from the wall");
}

#[test]
fn someone_who_falls_or_sinks_ends_up_on_top() {
	let mut world = World::new();
	let ground = world.spawn((Transform3d::IDENTITY, solid(&[hills()])));
	let controller = CharacterController::default();
	let entity = walker(&mut world, Vec3::new(1.0, 9.0, 2.0), controller);

	// Half a metre a step is thirty metres a second.
	for _ in 0..40 {
		let _ = move_character(&mut world, entity, Vec3::NEG_Y * 0.5);
	}

	let sole = |world: &World| {
		let place = place_of(world, entity);
		place.y - middle(&controller) - height(place.x, place.z)
	};
	assert!((-0.02..0.12).contains(&sole(&world)), "{}", sole(&world));

	// The ground comes up to its knees at once.
	let lift = 0.5;
	let place = world.get_component_mut::<Transform3d>(ground).unwrap();
	place.translation.y = lift;
	walk(&mut world, entity, Vec3::ZERO, 2);
	let sole = sole(&world) - lift;
	assert!((-0.02..0.12).contains(&sole), "{sole}");
}

#[test]
fn a_hit_says_which_triangle_and_what_it_is_made_of() {
	let mut world = World::new();
	let models = [
		Asset::plane(20.0, 20.0, 9, material("mud")),
		Asset::sphere(1.0, 24, 12, material("wood")),
	];
	let collider = solid(&models);
	let mesh = Arc::clone(&collider.mesh);
	let mut place = at(Vec3::new(5.0, 1.0, 0.0));
	place.rotation = Quat::from_rotation_y(0.6);
	let ground = world.spawn((place, collider));
	world.spawn((at(Vec3::new(9.0, 1.0, 0.0)), Collider::sphere(1.0)));

	let look = |world: &World, x: f32| {
		let from = Vec3::new(x, 5.0, 0.3);
		let ray = physics_raycast(world, from, Vec3::NEG_Y, 9.0, u32::MAX).unwrap();
		let ball = physics_sphere_cast(world, from, 0.2, Vec3::NEG_Y, 9.0, u32::MAX).unwrap();
		[ray, ball]
	};

	for (x, name) in [(2.0, "mud"), (5.0, "wood")] {
		for hit in look(&world, x) {
			assert_eq!((hit.entity, hit.material(&world)), (ground, Some(name)));
			let corners = mesh.triangle(hit.triangle.unwrap()).unwrap();
			let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
			let local = place.rotation.conjugate() * (hit.point - place.translation);
			let above = (local - corners[0]).dot(normal.normalize());
			assert!(above.abs() < 0.01, "the hit is {above} off its triangle");
			assert!(hit.normal.y > 0.9);
		}
	}

	// A collider without triangles has neither.
	for hit in look(&world, 9.0) {
		assert_eq!((hit.triangle, hit.material(&world)), (None, None));
	}
}

#[test]
fn it_is_where_its_entity_is_and_on_its_layers() {
	let mut world = World::new();
	let floor = solid(&[Asset::plane(4.0, 4.0, 1, material("deck"))]);
	let deck = world.spawn((Transform3d::IDENTITY, floor.on_layers(0b10)));
	let over = Vec3::new(1.0, 3.0, 1.0);
	assert_eq!(down(&world, over), Some(0.0));
	let on_layers = |layers| physics_raycast(&world, over, Vec3::NEG_Y, 9.0, layers).is_some();
	assert!(on_layers(0b110) && !on_layers(0b101));

	// A deck that rises, and leans.
	world
		.get_component_mut::<Transform3d>(deck)
		.unwrap()
		.translation
		.y = 0.5;
	assert_eq!(down(&world, over), Some(0.5));
	world
		.get_component_mut::<Transform3d>(deck)
		.unwrap()
		.rotation = Quat::from_rotation_z(0.2);
	let leans = 0.5 + 0.2_f32.tan();
	assert!((down(&world, over).unwrap() - leans).abs() < 1.0e-4);
	let hit = physics_raycast(&world, over, Vec3::NEG_Y, 9.0, u32::MAX).unwrap();
	let up = Quat::from_rotation_z(0.2) * Vec3::Y;
	assert!(hit.normal.distance(up) < 1.0e-5, "it faces where it leans");

	// It can have a plain collider as well, and either can go.
	world.insert_component(deck, Collider::sphere(1.5));
	assert!(down(&world, Vec3::Y * 9.0).unwrap() > 1.9);
	world.remove_component::<MeshCollider>(deck);
	assert_eq!(down(&world, Vec3::new(1.8, 3.0, 1.0)), None);
	world.despawn(deck);
	assert_eq!(down(&world, Vec3::Y * 9.0), None);
}
