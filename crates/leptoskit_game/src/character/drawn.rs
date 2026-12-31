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
		let body = character.body();
		let Some(node) = sync
			.model_node(entity)
			.filter(|_| Arc::ptr_eq(&mesh.asset, body.model()))
		else {
			return;
		};
		let Some(size) = resize(body, node, scene) else {
			return;
		};

		if held.before.binary_search(&node).is_err() {
			// All in the frame that is slow in any case, and none when they come
			// closer.
			body.all_models()
				.for_each(|model| scene.prepare_model(model));
		}

		scene.pose_model(node, character.parts(size.level, alpha));
		held.now.push(node);

		if size.is_new
			&& let Some(face) = held.faces.get_mut(&node)
		{
			face.go_on(|shape| body.shape_in(size.level, shape).1);
		}

		let seen = if mesh.visible {
			most_shapes(scene.share_of_view(node, body.leg_length() * FACE_HEIGHT))
		} else {
			0
		};
		let has_more = || body.shapes.iter().any(|shape| !shape.is_on_head);

		if seen > 0 || (mesh.visible && has_more()) {
			held.faces
				.entry(node)
				.or_insert_with(|| face_of(body, size.level));
		}

		let Some(face) = held.faces.get_mut(&node) else {
			return;
		};
		let most = if size.shows_face { seen } else { 0 };
		draw_face(
			character,
			(alpha, seconds),
			(node, size.level, face),
			most,
			scene,
		);

		if seen == 0 && (face.is_gone() || !mesh.visible) {
			held.faces.remove(&node);
			scene.release_shapes(node);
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

/// How someone is drawn at the size they have.
#[derive(Clone, Copy, Debug)]
struct Size {
	level: usize,
	/// Whether that is another one than in the last frame.
	is_new: bool,
	shows_face: bool,
}

/// Has the model at `node` be the level of `body` that suits its size. `None`
/// while there is no model.
fn resize(body: &Body, node: NodeId, scene: &mut leptoskit_3d::World) -> Option<Size> {
	let shown = scene.model(node)?;
	// Nobody has to measure a body without levels.
	let share = if body.levels.is_empty() {
		f32::INFINITY
	} else {
		scene.share_of_model(node, body.height)
	};
	let level = body.level_for(share, shown);
	let model = body.model_of(level);
	let is_new = !Arc::ptr_eq(shown, model);

	if is_new {
		scene.swap_model(node, model);
	}

	Some(Size {
		level,
		is_new,
		shows_face: body.shows_face(level, share),
	})
}

/// The shapes of someone with this `body` before any of them is drawn on the
/// model of its `level`.
fn face_of(body: &Body, level: usize) -> DrawnFace {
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

		(body.shape_in(level, index).1, when)
	}))
}

/// Goes on by `seconds` with the `face` of the model at a node, which is that of
/// a level of the body. It is `mix` of the way from the character's step before
/// last to the last, and shows `most` of its shapes. Returns how many it had to
/// send to the `scene`.
fn draw_face(
	character: &Character,
	(mix, seconds): (f32, f32),
	(node, level, face): (NodeId, usize, &mut DrawnFace),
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
			let (targets, _) = body.shape_in(level, index);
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
	use glam::Vec3;

	use super::*;
	use crate::character::Body;
	use crate::character::BodyNames;
	use crate::character::CharacterPlugin;
	use crate::character::Cue;
	use crate::character::Hand;
	use crate::character::Motion;
	use crate::character::Motions;
	use crate::character::Reach;
	use crate::character::Touch;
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
				(node, 0, &mut face),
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

	/// From where someone fills the picture, a third of it, and a tenth, as high as
	/// the figure is.
	const LEVELS: [f32; 2] = [0.5, 0.1];
	/// How far away someone is who is drawn in each level.
	const AWAY: [f32; 3] = [2.0, 6.0, 30.0];

	/// The figure, and two levels of it: one with one shape of the face, and one
	/// with none and without fingers. The cloth has its shape in both.
	fn in_levels(model: &Arc<leptoskit_3d::Asset>) -> Arc<Body> {
		let wrap: &[&str] = &[figure::WRAP];
		let near = figure::level([&["jawOpen"], wrap], |_| {});
		let far = figure::level([&[], wrap], |bones| {
			bones.retain(|bone| !figure::is_in_finger(bone.name));
		});
		let body = Body::new(model).unwrap();
		let body = body.with_level(&near, LEVELS[0]).unwrap();

		Arc::new(body.with_level(&far, LEVELS[1]).unwrap())
	}

	/// Someone with this body before a camera, with something for their hand.
	struct Alone {
		rig: Rig,
		person: Entity,
		thing: Entity,
		camera: Entity,
	}

	impl Alone {
		fn new(body: &Arc<Body>) -> Self {
			let motions = [
				Motion::new("stand"),
				Motion::new("sit"),
				Motion::new("walk").between(1.0, 2.0),
				Motion::new(figure::CARRY),
			];
			let known = motions.iter().fold(Motions::new(), |known, motion| {
				known.with(body, motion).unwrap()
			});
			let mut character = Character::new(body, &Arc::new(known)).seed(4);
			character.set_blinking(false);
			let mut app = GameApp::new();
			app.add_plugin(CharacterPlugin);
			let world = app.world_mut();
			let mesh = Mesh3d::new(Arc::clone(body.model()));
			let person = world.spawn((Transform3d::IDENTITY, mesh, character.playing("stand")));
			let thing = world.spawn((Transform3d::from_xyz(-0.25, 1.1, 0.3),));
			let camera = world.spawn((Transform3d::IDENTITY, Camera3d::default()));
			let rig = Rig {
				app,
				scene: SceneSync::scene(),
				sync: SceneSync::default(),
			};

			Self {
				rig,
				person,
				thing,
				camera,
			}
		}

		/// Draws a frame from so far away, at the height of the chest.
		fn frame(&mut self, away: f32) {
			let world = self.rig.app.world_mut();
			let place = world.get_component_mut::<Transform3d>(self.camera);
			*place.unwrap() = Transform3d::from_xyz(0.0, 1.2, away);
			self.rig.frame();
		}

		fn character(&mut self) -> &mut Character {
			self.rig.character(self.person)
		}

		/// The level that is drawn.
		fn level(&mut self) -> usize {
			let node = self.rig.sync.model_node(self.person).unwrap();
			let shown = Arc::clone(self.rig.scene.model(node).unwrap());
			let body = Arc::clone(self.character().body());
			(0..=2)
				.find(|level| Arc::ptr_eq(body.model_of(*level), &shown))
				.unwrap()
		}

		/// All that is known of the bones and of the thing.
		fn state(&mut self) -> String {
			let character = self.character();
			let names: Vec<String> = character.body().bone_names().map(str::to_owned).collect();
			let bones: Vec<_> = names.iter().map(|name| character.bone(name)).collect();
			let hands = [Hand::Left, Hand::Right].map(|hand| character.hand(hand));
			let world = self.rig.app.world();
			let thing = world.get_component::<Transform3d>(self.thing);
			format!("{bones:?} {hands:?} {thing:?}")
		}

		/// Every point at which rays from above meet a part, but for the fingers and
		/// for the face, whose eyes no other level has.
		fn seen(&self) -> Vec<(String, [u32; 3])> {
			let rows = (-5..=5_i8).flat_map(|x| (-5..=5_i8).map(move |z| (x, z)));
			let hits = rows.flat_map(|(x, z)| {
				let [x, z] = [x, z].map(|at| f32::from(at) * 0.08);
				let down = [0.0, -1.0, 0.0];
				self.rig.scene.raycast([x, 5.0, z], down, 10.0)
			});
			let mut hits: Vec<_> = hits
				.filter(|hit| !figure::is_in_finger(&hit.part))
				.filter(|hit| !["head", "eyelashes"].contains(&&*hit.part))
				.map(|hit| (hit.part, hit.point.map(f32::to_bits)))
				.collect();
			hits.sort_unstable();

			hits
		}
	}

	/// Goes through a step, a blend, a layer, a reach, and a hold, and changes the
	/// level in the middle of each of them. Whoever has no levels does the same.
	#[test]
	fn a_change_of_level_disturbs_nothing_that_goes_on() {
		let model = figure::layered();
		let plain = Arc::new(Body::new(&model).unwrap());
		let mut runs = [plain, in_levels(&model)].map(|body| Alone::new(&body));
		let mut seen = [0; 3];
		let mut met = Vec::new();

		for frame in 0..420 {
			for run in &mut runs {
				let thing = run.thing;
				let character = run.character();

				match frame {
					30 => character.play(Cue::new("walk").over(0.5)),
					90 => character.set_layer(figure::CARRY, 1.0, 0.5),
					150 => character.reach_for(Hand::Right, Touch::at(thing).grip(0.02)),
					240 => character.hold(Hand::Right, Touch::at(thing).grip(0.02)),
					300 => character.play(Cue::new("stand").over(0.5)),
					360 => character.set_layer(figure::CARRY, 0.0, 0.5),
					_ => {}
				}

				if frame > 60 && frame < 300 {
					character.look_at(Vec3::new(1.0, 1.5, 2.0));
				}

				run.frame(AWAY[frame / 7 % 3]);
			}

			let [plain, levels] = &mut runs;
			assert_eq!(plain.level(), 0);
			assert_eq!(levels.level(), frame / 7 % 3, "in frame {frame}");
			assert_eq!(plain.state(), levels.state(), "in frame {frame}");
			assert!(plain.seen() == levels.seen(), "in frame {frame}");
			seen[levels.level()] += 1;
			met.push(levels.character().hand(Hand::Right));
		}

		assert_eq!(seen, [140; 3]);
		assert!(met.contains(&Reach::There));
		let held = runs[1].character().held(Hand::Right);
		assert_eq!(held, Some(runs[1].thing));
	}

	#[test]
	fn the_first_frame_has_the_level_that_suits_the_size() {
		for (level, away) in AWAY.into_iter().enumerate() {
			let body = in_levels(&figure::layered());
			let asked_for = || body.all_models().map(Arc::weak_count).collect::<Vec<_>>();
			let mut one = Alone::new(&body);
			assert_eq!(asked_for(), [0; 3]);
			one.frame(away);
			assert_eq!(one.level(), level);
			assert_eq!(asked_for(), [1; 3], "the GPU gets all of them at once");
		}

		// A telescope makes someone large, and a hair more is not enough.
		let mut one = Alone::new(&in_levels(&figure::layered()));
		let lens = |one: &mut Alone, fov_y: f32| {
			let world = one.rig.app.world_mut();
			world
				.get_component_mut::<Camera3d>(one.camera)
				.unwrap()
				.fov_y = fov_y;
			one.frame(30.0);
			one.level()
		};
		assert_eq!(lens(&mut one, 0.85), 2);
		assert_eq!(lens(&mut one, 0.5), 2);
		assert_eq!(lens(&mut one, 0.45), 1);
		assert_eq!(lens(&mut one, 0.05), 0);
	}

	#[test]
	fn a_face_and_clothes_go_on_in_the_next_level_by_name() {
		let mut one = Alone::new(&in_levels(&figure::layered()));
		one.character().set_idle_motion(0.0);
		one.character().set_face("jawOpen", 0.4, 0.0);
		// Only the figure itself has this one.
		one.character().set_face("mouthSmileLeft", 0.5, 0.0);
		one.character().set_face(figure::WRAP, 0.7, 0.0);

		for level in [0, 1, 0, 1] {
			one.frame(AWAY[level]);
			assert_eq!(one.level(), level);
			assert!(one.rig.is_open(0.7), "in the frame that changes it");
			let shaped = if level == 0 { 0.9 } else { 0.4 };
			let x = figure::SHAPED * shaped;
			let hits = one
				.rig
				.scene
				.raycast([x, 50.0, 0.0], [0.0, -1.0, 0.0], 48.5);
			assert!(hits.iter().any(|hit| hit.part == "head"), "in {level}");
		}

		// At rest a shape does not go to the next level as something it left behind.
		one.character().set_face("jawOpen", 0.0, 0.0);
		one.frame(AWAY[0]);
		one.frame(AWAY[1]);
		assert!(one.rig.is_shaped(0.0) && !one.rig.is_shaped(0.4));
	}

	#[test]
	fn a_face_fades_before_a_level_that_has_none() {
		let mut one = Alone::new(&in_levels(&figure::layered()));
		one.character().set_idle_motion(0.0);
		one.character().set_face("jawOpen", 0.4, 0.0);
		one.character().set_face(figure::WRAP, 0.7, 0.0);
		let (mut before, mut faded) = (0.4, false);
		one.frame(12.0);

		// 15 cm a frame, back and forth.
		for frame in 0..80 {
			let away = 12.0 + 0.15 * f32::from(40_i16 - (frame - 40_i16).abs());
			one.frame(away);
			let drawn = one.rig.drawn_shape(one.person, "jawOpen");
			// The fade takes a little more than a quarter of what is left.
			assert!((drawn - before).abs() < 0.12, "{before} to {drawn}");
			assert!(one.level() == 1 || drawn == 0.0, "{drawn} at {away} m");
			assert!(one.rig.is_open(0.7), "clothes do not fade");
			faded |= one.level() == 2;
			before = drawn;
		}

		assert!(faded && before > 0.39, "it has come back");
	}

	#[test]
	fn a_model_has_its_own_level_again_without_its_character() {
		let mut one = Alone::new(&in_levels(&figure::layered()));
		one.frame(AWAY[2]);
		assert_eq!(one.level(), 2);
		let node = one.rig.sync.model_node(one.person).unwrap();
		let own = Arc::clone(one.character().body().model());
		let world = one.rig.app.world_mut();
		world.remove_component::<Character>(one.person);
		one.frame(AWAY[2]);
		assert!(Arc::ptr_eq(one.rig.scene.model(node).unwrap(), &own));
	}
}
