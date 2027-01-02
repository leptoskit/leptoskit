//! One character in an app, moved by a test.

#![allow(dead_code)]

use glam::Quat;
use glam::Vec3;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Entity;
use leptoskit_game::GameApp;
use leptoskit_game::Stage;
use leptoskit_game::Transform3d;
use leptoskit_game::World;

pub const STEP: f32 = 1.0 / 60.0;

pub const JOINTS: [&str; 18] = [
	"pelvis",
	"spine_01",
	"spine_02",
	"head",
	"upperarm_l",
	"lowerarm_l",
	"hand_l",
	"upperarm_r",
	"lowerarm_r",
	"hand_r",
	"thigh_l",
	"calf_l",
	"foot_l",
	"ball_l",
	"thigh_r",
	"calf_r",
	"foot_r",
	"ball_r",
];

/// An app with one character, moved by `drive` in every fixed step.
pub struct Rig {
	pub app: GameApp,
	pub entity: Entity,
}

impl Rig {
	/// `drive` is how the test moves its character in one step.
	pub fn new(
		character: Character,
		drive: impl Fn(&mut Character, &mut Transform3d) + Send + Sync + 'static,
	) -> Self {
		let mut app = GameApp::new();
		// The plugin comes first, so that the character would lag by a step if
		// it ran along with the movement.
		app.add_plugin(CharacterPlugin).add_fn(
			Stage::FixedUpdate,
			"drive",
			move |world: &mut World| {
				world.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
					drive(character, place);
				});
			},
		);
		let entity = app.world_mut().spawn((Transform3d::IDENTITY, character));

		Self { app, entity }
	}

	pub fn steps(&mut self, count: usize) {
		for _ in 0..count {
			self.app.step_fixed();
		}
	}

	pub fn seconds(&mut self, seconds: f32) {
		self.steps((seconds / STEP).round() as usize);
	}

	pub fn character(&self) -> &Character {
		self.app
			.world()
			.get_component::<Character>(self.entity)
			.unwrap()
	}

	pub fn character_mut(&mut self) -> &mut Character {
		self.app
			.world_mut()
			.get_component_mut::<Character>(self.entity)
			.unwrap()
	}

	pub fn place(&self) -> Transform3d {
		*self
			.app
			.world()
			.get_component::<Transform3d>(self.entity)
			.unwrap()
	}

	/// A bone's place in the world.
	pub fn bone(&self, name: &str) -> Vec3 {
		self.on_bone(name, Vec3::ZERO)
	}

	/// Where a point that a bone carries is in the world.
	pub fn on_bone(&self, name: &str, point: Vec3) -> Vec3 {
		let bone = self.character().bone(name).unwrap();
		let place = self.place();
		let point = bone.translation + bone.rotation * (point * bone.scale);
		place.translation + place.rotation * (point * place.scale)
	}

	/// How a bone is turned in the world.
	pub fn turn(&self, name: &str) -> Quat {
		self.place().rotation * self.character().bone(name).unwrap().rotation
	}

	pub fn joints(&self) -> Vec<Vec3> {
		JOINTS.iter().map(|name| self.bone(name)).collect()
	}
}

pub fn still(_: &mut Character, _: &mut Transform3d) {}

pub fn follow_motion(character: &mut Character, place: &mut Transform3d) {
	*place = character.stride(STEP).from_place(place);
}
