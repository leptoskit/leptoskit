//! Hands each character's pose to the scene that draws its model.

use std::cell::RefCell;
use std::sync::Arc;

use leptoskit_3d::NodeId;

use super::Character;
use crate::ecs::Entity;
use crate::interpolate::Interpolation;
use crate::render3d::Mesh3d;
use crate::scene_sync::SceneSync;
use crate::world::World;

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
		}
	});
	held.now.sort_unstable();

	// A model whose character is gone goes back to its own pose.
	for node in &held.before {
		if held.now.binary_search(node).is_err() {
			scene.release_model(*node);
		}
	}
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
