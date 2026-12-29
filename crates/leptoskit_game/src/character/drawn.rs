//! Hands each character's pose and face to the scene that draws its model.

use std::cell::RefCell;
use std::sync::Arc;

use leptoskit_3d::NodeId;

use super::Character;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::interpolate::Interpolation;
use crate::render3d::Mesh3d;
use crate::scene_sync::SceneSync;
use crate::world::World;

/// How high a face is, in legs.
const FACE_HEIGHT: f32 = 0.26;
/// A face that takes less of the picture's height than this is left alone. On a
/// screen 1080 pixels high that is eleven, and an eye is one of them.
const FACE_SEEN: f32 = 0.01;

/// The scene nodes held in a pose, so that they can be let go when their
/// characters are. A resource, there once
/// [`CharacterPlugin`](super::CharacterPlugin) is.
#[derive(Debug, Default)]
pub(super) struct DrawnCharacters(RefCell<Held>);

#[derive(Debug, Default)]
struct Held {
	now: Vec<NodeId>,
	/// Those of the frame before.
	before: Vec<NodeId>,
	/// The face each of them was last given, for those near enough to have one.
	faces: FastMap<NodeId, Vec<f32>>,
}

/// Poses every drawn character's model in `scene`, which `sync` has just
/// brought up to date with `world`.
pub(crate) fn pose_characters(world: &World, sync: &SceneSync, scene: &mut leptoskit_3d::World) {
	let Some(drawn) = world.get::<DrawnCharacters>() else {
		return;
	};
	let held = &mut *drawn.0.borrow_mut();
	std::mem::swap(&mut held.now, &mut held.before);
	held.now.clear();
	let alpha = world
		.get::<Interpolation>()
		.map_or(1.0, Interpolation::alpha);

	world.for_each_read::<(Entity, &Character, &Mesh3d)>(|(entity, character, mesh)| {
		if let Some(node) = sync.model_node(entity)
			&& Arc::ptr_eq(&mesh.asset, character.body().model())
			&& scene.pose_model(node, character.parts(alpha))
		{
			held.now.push(node);
			let height = character.body().leg_length() * FACE_HEIGHT;

			if mesh.visible && scene.share_of_view(node, height) >= FACE_SEEN {
				let sent = held.faces.entry(node).or_default();
				send_face(character, alpha, (node, sent), scene);
			} else if held.faces.remove(&node).is_some() {
				scene.release_shapes(node);
			}
		}
	});
	held.now.sort_unstable();

	// A model whose character is gone goes back to its own pose.
	for node in &held.before {
		if held.now.binary_search(node).is_err() {
			scene.release_model(*node);
			held.faces.remove(node);
		}
	}
}

/// Gives the model at a node what is new in its character's face since it was
/// last `sent`, and returns how many shapes that was.
fn send_face(
	character: &Character,
	mix: f32,
	(node, sent): (NodeId, &mut Vec<f32>),
	scene: &mut leptoskit_3d::World,
) -> usize {
	let shapes = &character.body().shapes;

	if sent.is_empty() {
		sent.extend(shapes.iter().map(|shape| shape.rest));
	}

	let mut changed = 0;

	for (index, (shape, sent)) in shapes.iter().zip(sent).enumerate() {
		let weight = character.shape(index, mix);

		if weight != *sent {
			*sent = weight;
			changed += 1;
			scene.shape_model(node, shape.targets.iter().map(|target| (*target, weight)));
		}
	}

	changed
}

#[cfg(test)]
#[path = "../../tests/support/figure.rs"]
mod figure;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::character::Body;
	use crate::character::CharacterPlugin;
	use crate::character::Cue;
	use crate::character::Motion;
	use crate::character::Motions;
	use crate::ecs::GameApp;
	use crate::hierarchy::Transform3d;
	use crate::hierarchy::propagate_transforms;
	use crate::render3d::Camera3d;

	/// A game, the scene it is drawn in, and two people in the same place.
	struct Rig {
		app: GameApp,
		scene: leptoskit_3d::World,
		sync: SceneSync,
	}

	impl Rig {
		fn frame(&mut self) {
			self.app.step_fixed();
			let world = self.app.world_mut();
			propagate_transforms(world);
			self.sync
				.sync(world, &mut self.scene, &mut |_, width, height| {
					vec![255; (width * height * 4) as usize]
				})
				.unwrap();
			pose_characters(world, &self.sync, &mut self.scene);
			self.scene.advance(1.0 / 60.0);
		}

		fn put(&mut self, entity: Entity, x: f32) {
			*self
				.app
				.world_mut()
				.get_component_mut::<Transform3d>(entity)
				.unwrap() = Transform3d::from_xyz(x, 0.0, 0.0);
		}

		/// Whether a person at `x` is drawn with their right hand up.
		fn waves(&self, x: f32) -> bool {
			let hits = self
				.scene
				.raycast([x - 0.38, 50.0, 0.0], [0.0, -1.0, 0.0], 100.0);
			!hits.is_empty()
		}

		/// Whether the face of the person at 0 is drawn with a shape at `weight`,
		/// in both of its meshes.
		fn is_shaped(&self, weight: f32) -> bool {
			let x = figure::SHAPED * weight;
			let hits = self.scene.raycast([x, 50.0, 0.0], [0.0, -1.0, 0.0], 48.5);
			let has = |part: &str| hits.iter().any(|hit| hit.part == part);
			has("head") && has("eyelashes")
		}

		fn character(&mut self, entity: Entity) -> &mut Character {
			self.app
				.world_mut()
				.get_component_mut::<Character>(entity)
				.unwrap()
		}

		/// How many shapes of a face a frame would send.
		fn unsent(&mut self, entity: Entity) -> usize {
			let node = self.sync.model_node(entity).unwrap();
			let world = self.app.world();
			let drawn = world.get::<DrawnCharacters>().unwrap();
			let mut sent = drawn.0.borrow().faces[&node].clone();
			let character = world.get_component::<Character>(entity).unwrap();
			send_face(character, 1.0, (node, &mut sent), &mut self.scene)
		}

		/// Whether anyone is drawn at `x`.
		fn stands(&self, x: f32) -> bool {
			!self
				.scene
				.raycast([x, 50.0, 0.0], [0.0, -1.0, 0.0], 100.0)
				.is_empty()
		}
	}

	fn two_people(motions: [&'static str; 2]) -> (Rig, [Entity; 2]) {
		let model = figure::figure(1.0);
		let body = Arc::new(Body::new(&model).unwrap());
		let known = Arc::new(
			Motions::new()
				.with(&body, &Motion::new("stand"))
				.and_then(|known| known.with(&body, &Motion::new("wave").once()))
				.unwrap(),
		);
		let mut app = GameApp::new();
		app.add_plugin(CharacterPlugin);
		let entities = motions.map(|motion| {
			app.world_mut().spawn((
				Transform3d::IDENTITY,
				Mesh3d::new(Arc::clone(&model)),
				Character::new(&body, &known).playing(Cue::new(motion).from(1.0)),
			))
		});
		let rig = Rig {
			app,
			scene: SceneSync::scene(),
			sync: SceneSync::default(),
		};

		(rig, entities)
	}

	#[test]
	fn people_who_start_in_one_place_are_told_apart_once_they_part() {
		for motions in [["wave", "stand"], ["stand", "wave"]] {
			let (mut rig, people) = two_people(motions);
			rig.frame();
			assert!(rig.waves(0.0));

			rig.put(people[0], -3.0);
			rig.put(people[1], 3.0);
			rig.frame();
			assert_eq!(rig.waves(-3.0), motions[0] == "wave");
			assert_eq!(rig.waves(3.0), motions[1] == "wave");
			assert!(rig.stands(-3.0) && rig.stands(3.0));

			// Passing through each other later changes nothing.
			rig.put(people[0], 0.0);
			rig.put(people[1], 0.0);
			rig.frame();
			rig.put(people[0], -3.0);
			rig.put(people[1], 3.0);
			rig.frame();
			assert_eq!(rig.waves(-3.0), motions[0] == "wave");
			assert_eq!(rig.waves(3.0), motions[1] == "wave");
		}
	}

	#[test]
	fn a_model_without_its_character_goes_back_to_its_own_pose() {
		let (mut rig, people) = two_people(["wave", "stand"]);
		rig.put(people[1], 3.0);
		rig.frame();
		assert!(rig.waves(0.0));
		rig.app.world_mut().remove_component::<Character>(people[0]);
		rig.frame();
		assert!(!rig.waves(0.0) && rig.stands(0.0));
		rig.app.world_mut().despawn(people[1]);
		rig.frame();
		assert!(!rig.stands(3.0));
	}

	#[test]
	fn a_face_is_drawn_and_sent_only_when_it_changes() {
		let (mut rig, people) = two_people(["stand", "stand"]);
		rig.put(people[1], 9.0);
		rig.character(people[0]).set_blinking(false);
		rig.frame();
		assert!(rig.is_shaped(0.0));
		assert_eq!(rig.unsent(people[0]), 0);

		rig.character(people[0])
			.set_face("mouthSmileLeft", 0.4, 0.0);
		rig.app.step_fixed();
		assert_eq!(rig.unsent(people[0]), 1);
		rig.frame();
		assert!(rig.is_shaped(0.4) && !rig.is_shaped(0.0));
		assert_eq!(rig.unsent(people[0]), 0);

		rig.app.world_mut().remove_component::<Character>(people[0]);
		rig.frame();
		assert!(rig.is_shaped(0.0), "the model has its own face again");
	}

	#[test]
	fn a_face_too_far_away_to_see_is_left_alone() {
		let (mut rig, people) = two_people(["stand", "stand"]);
		rig.put(people[1], 9.0);
		let camera = rig
			.app
			.world_mut()
			.spawn((Transform3d::from_xyz(0.0, 1.5, 5.0), Camera3d::default()));
		rig.character(people[0]).set_blinking(false);
		rig.character(people[0]).set_face("jawOpen", 0.4, 0.0);
		let look = |rig: &mut Rig, away: f32, fov_y: f32| {
			let world = rig.app.world_mut();
			world
				.get_component_mut::<Transform3d>(camera)
				.unwrap()
				.translation
				.z = away;
			world.get_component_mut::<Camera3d>(camera).unwrap().fov_y = fov_y;
			rig.frame();
			rig.is_shaped(0.4)
		};
		// The first frame puts the people where they are.
		look(&mut rig, 5.0, 0.85);
		assert!(look(&mut rig, 5.0, 0.85));
		assert!(look(&mut rig, 20.0, 0.85));
		assert!(!look(&mut rig, 30.0, 0.85));
		assert!(rig.is_shaped(0.0), "far away it has the model's own face");
		assert!(look(&mut rig, 30.0, 0.2), "a telescope brings it back");
		assert!(!look(&mut rig, 200.0, 0.2));
	}

	#[test]
	fn a_hidden_person_is_posed_when_they_are_shown() {
		let (mut rig, people) = two_people(["wave", "stand"]);
		rig.put(people[1], 3.0);
		let show = |rig: &mut Rig, visible| {
			let world = rig.app.world_mut();
			world
				.get_component_mut::<Mesh3d>(people[0])
				.unwrap()
				.visible = visible;
			rig.frame();
		};
		show(&mut rig, false);
		assert!(!rig.stands(0.0));
		show(&mut rig, true);
		assert!(rig.waves(0.0));
		show(&mut rig, false);
		show(&mut rig, true);
		assert!(rig.waves(0.0));
	}
}
