//! Hands each character's pose and face to the scene that draws its model.

use std::cell::RefCell;
use std::sync::Arc;

use leptoskit_3d::NodeId;

use super::Body;
use super::Character;
use super::drawn_face::DrawnFace;
use super::drawn_face::Shows;
use super::drawn_face::most_shapes;
use crate::ecs::Entity;
use crate::ecs::Time;
use crate::ecs::hash::FastMap;
use crate::interpolate::Interpolation;
use crate::render3d::Mesh3d;
use crate::scene_sync::SceneSync;
use crate::world::World;

/// How high a face is, in legs.
const FACE_HEIGHT: f32 = 0.26;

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
	/// The faces of those near enough to see, and the clothes of all.
	faces: FastMap<NodeId, DrawnFace>,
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
	// Faces come closer and go away in a game that is paused, too.
	let seconds = world.get::<Time>().map_or(0.0, |time| time.unscaled_delta);

	world.for_each_read::<(Entity, &Character, &Mesh3d)>(|(entity, character, mesh)| {
		if let Some(node) = sync.model_node(entity)
			&& Arc::ptr_eq(&mesh.asset, character.body().model())
			&& scene.pose_model(node, character.parts(alpha))
		{
			held.now.push(node);
			let body = character.body();
			let height = body.leg_length() * FACE_HEIGHT;

			let most = if mesh.visible {
				most_shapes(scene.share_of_view(node, height))
			} else {
				0
			};

			let has_more = || body.shapes.iter().any(|shape| !shape.is_on_head);

			if most > 0 || (mesh.visible && has_more()) {
				held.faces.entry(node).or_insert_with(|| face_of(body));
			}

			let Some(face) = held.faces.get_mut(&node) else {
				return;
			};
			draw_face(character, (alpha, seconds), (node, face), most, scene);

			if most == 0 && (face.is_gone() || !mesh.visible) {
				held.faces.remove(&node);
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

/// The shapes of someone with this `body` before any of them is drawn.
fn face_of(body: &Body) -> DrawnFace {
	let blinks = body.lids.map(|lids| lids.blink);
	let shapes = body.shapes.iter().enumerate();

	DrawnFace::new(shapes.map(|(index, shape)| {
		let when = if !shape.is_on_head {
			Shows::Always
		} else if blinks.contains(&Some(index)) {
			Shows::First
		} else {
			Shows::Strongest
		};

		(shape.rest, when)
	}))
}

/// Goes on by `seconds` with the `face` of the model at a node. It is `mix` of
/// the way from the character's step before last to the last, and shows `most`
/// of its shapes. Returns how many it had to send to the `scene`.
fn draw_face(
	character: &Character,
	(mix, seconds): (f32, f32),
	(node, face): (NodeId, &mut DrawnFace),
	most: usize,
	scene: &mut leptoskit_3d::World,
) -> usize {
	let body = character.body();
	let mut sent = 0;

	face.step(
		|index| character.shape(index, mix),
		(body.faintest_shape, most),
		seconds,
		|index, weight| {
			let targets = &body.shapes[index].targets;
			scene.shape_model(node, targets.iter().map(|target| (*target, weight)));
			sent += 1;
		},
	);

	sent
}

#[cfg(test)]
#[path = "../../tests/support/figure.rs"]
pub(super) mod figure;

#[cfg(test)]
mod tests {
	use super::*;
	use crate::character::Body;
	use crate::character::BodyNames;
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

		/// Whether the cloth of the person at 0 is drawn `open` by so much.
		fn is_open(&self, open: f32) -> bool {
			let x = figure::SHAPED * open;
			let hits = self.scene.raycast([x, 50.0, 0.0], [0.0, -1.0, 0.0], 100.0);
			hits.iter().any(|hit| hit.part == "wrap")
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
			let mut face = drawn.0.borrow().faces[&node].clone();
			let character = world.get_component::<Character>(entity).unwrap();
			let all = usize::MAX;
			draw_face(
				character,
				(1.0, 0.0),
				(node, &mut face),
				all,
				&mut self.scene,
			)
		}

		/// The weight a shape of someone's face is drawn with.
		fn drawn_shape(&self, entity: Entity, name: &str) -> f32 {
			let world = self.app.world();
			let node = self.sync.model_node(entity).unwrap();
			let shape = world.get_component::<Character>(entity).unwrap();
			let shape = shape.body().shape_named(name).unwrap();
			let drawn = world.get::<DrawnCharacters>().unwrap();
			drawn.0.borrow().faces[&node].drawn(shape)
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
		two_people_named(motions, &BodyNames::default())
	}

	fn two_people_named(motions: [&'static str; 2], names: &BodyNames) -> (Rig, [Entity; 2]) {
		let model = figure::figure(1.0);
		let body = Arc::new(Body::with_names(&model, names).unwrap());
		let known = Arc::new(
			Motions::new()
				.with(&body, &Motion::new("stand"))
				.and_then(|known| known.with(&body, &Motion::new("wave").once()))
				.and_then(|known| known.with(&body, &Motion::new("sit")))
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
		rig.character(people[0]).set_idle_motion(0.0);
		rig.character(people[0]).set_face("jawOpen", 0.4, 0.0);
		let look = |rig: &mut Rig, away: f32, fov_y: f32| {
			let world = rig.app.world_mut();
			world
				.get_component_mut::<Transform3d>(camera)
				.unwrap()
				.translation
				.z = away;
			world.get_component_mut::<Camera3d>(camera).unwrap().fov_y = fov_y;
			// A face comes and goes softly.
			(0..30).for_each(|_| rig.frame());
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
	fn cloth_opens_for_the_knees_however_far_away_that_is() {
		let (mut rig, people) = two_people(["sit", "stand"]);
		rig.put(people[1], 9.0);
		let far_away = Transform3d::from_xyz(0.0, 1.5, 500.0);
		let world = rig.app.world_mut();
		world.spawn((far_away, Camera3d::default()));
		rig.character(people[0]).set_idle_motion(0.0);
		rig.character(people[0]).set_face("jawOpen", 0.4, 0.0);
		(0..30).for_each(|_| rig.frame());
		assert!(rig.is_open(figure::OPEN), "as far as the clip says");
		let mouth = rig.drawn_shape(people[0], "jawOpen");
		assert_eq!(mouth, 0.0, "nobody sees that from there");

		// Closed is closed, and it opens again in the same frame.
		rig.character(people[0]).play(Cue::new("stand").over(0.0));
		rig.frame();
		assert!(rig.is_open(0.0) && !rig.is_open(figure::OPEN));
		// Fainter than what a face shows.
		for open in [0.004, 1.0] {
			rig.character(people[0]).set_face(figure::WRAP, open, 0.0);
			rig.frame();
			assert_eq!(rig.drawn_shape(people[0], figure::WRAP), open);
		}

		let world = rig.app.world_mut();
		world.remove_component::<Character>(people[0]);
		rig.frame();
		assert!(rig.is_open(0.0), "the model has its own shape again");
	}

	#[test]
	fn a_model_says_how_faint_a_shape_may_be() {
		for (names, expected) in [
			(BodyNames::default(), 0.0),
			(
				BodyNames {
					faintest_shape: 0.001,
					..BodyNames::default()
				},
				0.004,
			),
		] {
			let (mut rig, people) = two_people_named(["stand", "stand"], &names);
			rig.put(people[1], 9.0);
			rig.character(people[0]).set_blinking(false);
			rig.character(people[0]).set_face("jawOpen", 0.004, 0.0);
			rig.frame();
			rig.frame();
			let entity = people[0];
			assert_eq!(rig.drawn_shape(entity, "jawOpen"), expected);
			let world = rig.app.world();
			let character = world.get_component::<Character>(entity).unwrap();
			assert_eq!(character.face("jawOpen"), Some(0.004));
		}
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
