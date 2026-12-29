//! Hands each character's pose to the scene that draws its model.

use std::cell::RefCell;
use std::sync::Arc;

use leptoskit_3d::Asset;
use leptoskit_3d::NodeId;

use super::Character;
use crate::ecs::Entity;
use crate::ecs::hash::FastMap;
use crate::hierarchy::GlobalTransform;
use crate::interpolate::Interpolation;
use crate::interpolate::Placement;
use crate::render3d::Mesh3d;
use crate::world::World;

/// The scene node that draws each character. A resource, there once
/// [`CharacterPlugin`](super::CharacterPlugin) is.
///
/// The scene link does not tell which node it gave an entity, so this finds
/// it: the node that shows the character's model where the character is.
#[derive(Debug, Default)]
pub(super) struct DrawnCharacters(RefCell<Links>);

#[derive(Debug, Default)]
struct Links {
	by_entity: FastMap<Entity, Link>,
	/// Characters that need a node this frame, kept for its memory.
	lost: Vec<Entity>,
	frames: u64,
}

#[derive(Clone, Copy, Debug)]
struct Link {
	node: NodeId,
	/// Whether no other node could have been the one. Until it is, the search
	/// is made again each frame, as characters that share a place part.
	sure: bool,
	/// The frame that last saw the character.
	seen: u64,
}

/// Poses every drawn character's model in `scene`, which has just been brought
/// up to date with `world`.
pub(crate) fn pose_characters(world: &World, scene: &mut leptoskit_3d::World) {
	let Some(drawn) = world.get::<DrawnCharacters>() else {
		return;
	};
	let links = &mut *drawn.0.borrow_mut();
	links.frames += 1;
	let now = links.frames;
	let alpha = world
		.get::<Interpolation>()
		.map_or(1.0, Interpolation::alpha);

	world.for_each_read::<(Entity, &Character, &Mesh3d)>(|(entity, character, mesh)| {
		if let Some(link) = links.by_entity.get_mut(&entity)
			&& link.sure
			&& scene.pose_model(link.node, character.parts(alpha))
		{
			link.seen = now;
		} else if mesh.visible {
			links.by_entity.remove(&entity);
			links.lost.push(entity);
		}
	});

	if !links.lost.is_empty() {
		links.find_lost(world, scene, alpha);
	}

	// A model whose character is gone goes back to its own pose.
	links.by_entity.retain(|_, link| {
		if link.seen != now {
			scene.release_model(link.node);
		}

		link.seen == now
	});
}

impl Links {
	/// Finds the node of every character in [`Self::lost`] and poses it.
	fn find_lost(&mut self, world: &World, scene: &mut leptoskit_3d::World, alpha: f32) {
		let mut placement = Placement::new(world);
		let lost = std::mem::take(&mut self.lost);

		for entity in &lost {
			let Some(character) = world.get_component::<Character>(*entity) else {
				continue;
			};
			let place = GlobalTransform(placement.of(*entity)).to_3d_transform();

			if let Some(link) = self.link_to(scene, character.body().model(), &place) {
				scene.pose_model(link.node, character.parts(alpha));
				self.by_entity.insert(*entity, link);
			}
		}

		self.lost = lost;
		self.lost.clear();
	}

	/// A node that shows `model` at `place` and is nobody's yet.
	fn link_to(
		&self,
		scene: &leptoskit_3d::World,
		model: &Arc<Asset>,
		place: &leptoskit_3d::Transform,
	) -> Option<Link> {
		let holder = |node| self.by_entity.values().find(|link| link.node == node);
		// A node that someone else only guessed at may still be this one.
		let could_be = || {
			scene
				.models()
				.filter(|(_, shown, at)| *at == *place && Arc::ptr_eq(shown, model))
				.map(|(node, ..)| node)
				.filter(|node| holder(*node).is_none_or(|link| !link.sure))
		};
		let node = could_be().filter(|node| holder(*node).is_none()).min()?;

		Some(Link {
			node,
			sure: could_be().count() == 1,
			seen: self.frames,
		})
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
	use crate::scene_sync::SceneSync;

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
			pose_characters(world, &mut self.scene);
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
