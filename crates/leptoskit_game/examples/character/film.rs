//! Films a character through the engine's own renderer.

use std::collections::VecDeque;
use std::error::Error;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::Backdrop;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_3d::ShadowConfig;
use leptoskit_game::Camera3d;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::DirectionalLight3d;
use leptoskit_game::Entity;
use leptoskit_game::GameApp;
use leptoskit_game::GameSession;
use leptoskit_game::Mesh3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::Stage;
use leptoskit_game::Stride;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::Cast;
use crate::Dice;
use crate::STEP;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

/// What an actor is to do next.
#[derive(Clone, Copy, Debug)]
pub enum Order {
	/// Stand for some seconds.
	Wait(f32),
	/// Walk for some seconds, at a share of the motion's own pace.
	Walk(f32, f32),
	/// Come to a stop at the next left step.
	Stop,
	/// Turn a quarter to the left.
	Turn,
	/// Start and stop at random moments for some seconds, each change taking
	/// so long.
	Mash(f32, f32),
}

/// Plays a list of orders on a character that has the motions `stand`,
/// `start`, `walk`, `stop`, and `turn`.
struct Actor {
	label: &'static str,
	orders: VecDeque<Order>,
	/// Seconds the current order has been carried out for.
	since: f32,
	dice: Dice,
	next_press: f32,
	/// How far to go in this step.
	stride: Stride,
}

impl Actor {
	fn direct(&mut self, character: &mut Character) {
		let Some(order) = self.orders.front().copied() else {
			self.stride = Stride::default();
			return;
		};
		let motion = character.motion().unwrap_or_default().to_owned();
		let walking = motion == "walk";
		let ended = motion == "stand" || character.is_finished();
		let mut share = 1.0;
		let done = match order {
			Order::Wait(seconds) => {
				if ended {
					character.play(Cue::new("stand").over(0.4));
				}

				self.since += STEP;
				self.since >= seconds
			}
			Order::Walk(seconds, pace) => {
				if walking {
					share = pace;
					self.since += STEP;
				} else if motion == "start" && ended {
					character.play(Cue::new("walk").from(0.5).over(0.2));
				} else if ended {
					character.play(Cue::new("start").over(0.3));
				}

				self.since >= seconds
			}
			Order::Stop => {
				if walking && character.phase() < 0.03 {
					character.play(Cue::new("stop").over(0.15));
				}

				motion == "stop" && ended
			}
			Order::Turn => {
				if motion != "turn" && ended {
					character.play(Cue::new("turn").over(0.3));
				}

				motion == "turn" && ended
			}
			Order::Mash(seconds, fade) => {
				if self.since >= self.next_press {
					let motion = if walking { "stand" } else { "walk" };
					character.play(Cue::new(motion).over(fade));
					self.next_press += 0.1 + self.dice.roll() * 0.7;
				}

				self.since += STEP;
				self.since >= seconds
			}
		};

		if done {
			self.orders.pop_front();
			self.since = 0.0;
		}

		self.stride = character.stride(STEP);
		self.stride.travel *= share;
	}
}

/// One film: who is in it, where the camera is, and what it is called.
pub struct Film {
	pub caption: &'static str,
	pub actors: Vec<(Vec3, &'static str, Vec<Order>)>,
	/// The camera's place from the actors', which it follows.
	pub camera: Vec3,
	pub credit: String,
}

impl Film {
	pub fn shoot(self, cast: &Cast, to: &Path) -> Result<(), Box<dyn Error>> {
		let mut app = GameApp::new();
		app.add_plugin(CharacterPlugin).add_fn(
			Stage::FixedUpdate,
			"direct",
			|world: &mut World| {
				world.for_each::<(&mut Character, &mut Actor)>(|(character, actor)| {
					actor.direct(character);
				});
				world.for_each::<(&mut Transform3d, &Actor)>(|(place, actor)| {
					*place = actor.stride.from_place(place);
				});
			},
		);
		let world = app.world_mut();
		dress(world);
		let mut people = Vec::new();

		for (at, label, orders) in self.actors {
			people.push(world.spawn((
				Transform3d::from_translation(at),
				Mesh3d::new(Arc::clone(cast.body.model())),
				cast.character(),
				Actor {
					label,
					orders: orders.into(),
					since: 0.0,
					dice: Dice(7),
					next_press: 0.5,
					stride: Stride::default(),
				},
			)));
		}

		let mut target = middle(world, &people);
		let camera = world.spawn((Camera3d::default(), Transform3d::IDENTITY));
		let mut session = GameSession::new(app, WIDTH, HEIGHT);
		let mut film = Projector::open(to)?;

		while people.iter().any(|person| {
			let actor = session.app().world().get_component::<Actor>(*person);
			actor.is_some_and(|actor| !actor.orders.is_empty())
		}) {
			let world = session.app_mut().world_mut();
			target = target.lerp(middle(world, &people), 0.08);
			let look = target + Vec3::Y * 0.9;

			if let Some(place) = world.get_component_mut::<Transform3d>(camera) {
				*place =
					Transform3d::from_translation(target + self.camera).looking_at(look, Vec3::Y);
			}

			let (caption, credit) = (self.caption, self.credit.clone());
			let people = &people;
			let picture = session.step_and_render(STEP, |world| {
				let mut lines = View()
					.class("flex-col px-6 py-4 gap-2 bg-[#0b1016]")
					.child(Text(caption).class("text-2xl text-white"));

				for person in people {
					lines = lines
						.child(Text(describe(world, *person)).class("text-2xl text-[#ffd166]"));
				}

				View()
					.class("flex-col justify-between w-full h-full")
					.child(lines)
					.child(
						View()
							.class("px-6 py-3 bg-[#0b1016]")
							.child(Text(credit).class("text-lg text-[#b9c4cf]")),
					)
			})?;
			film.show(&picture)?;
		}

		film.close()
	}
}

fn describe(world: &World, person: Entity) -> String {
	let character = world.get_component::<Character>(person);
	let label = world
		.get_component::<Actor>(person)
		.map_or("", |actor| actor.label);

	character.map_or_else(String::new, |character| {
		format!(
			"{label}{} {:.2}",
			character.motion().unwrap_or("nothing"),
			character.phase()
		)
	})
}

/// Where the actors are between them.
fn middle(world: &World, people: &[Entity]) -> Vec3 {
	let places = people
		.iter()
		.filter_map(|person| world.get_component::<Transform3d>(*person));
	places.map(|place| place.translation).sum::<Vec3>() / people.len() as f32
}

/// A floor with a line every half metre, a sun, and a sky.
fn dress(world: &mut World) {
	world.insert(Render3dSettings {
		backdrop: Backdrop::Color([0.32, 0.36, 0.4, 1.0]),
		shadows: ShadowConfig {
			enabled: true,
			max_distance: 20.0,
			resolution: 2048,
			..ShadowConfig::default()
		},
		..Render3dSettings::default()
	});
	world.spawn((DirectionalLight3d {
		intensity: 3.0,
		direction: [-0.5, -0.8, 0.35],
		ambient: 0.5,
		..DirectionalLight3d::default()
	},));
	let paint = |shade: f32| {
		ProceduralMaterial::new()
			.base_color([shade, shade, shade, 1.0])
			.roughness(0.9)
	};
	let floor = Arc::new(Asset::box_mesh([60.0, 0.1, 60.0], paint(0.42)));
	world.spawn((Mesh3d::new(floor), Transform3d::from_xyz(0.0, -0.05, 0.0)));
	let across = Arc::new(Asset::box_mesh([60.0, 0.002, 0.012], paint(0.16)));
	let along = Arc::new(Asset::box_mesh([0.012, 0.002, 60.0], paint(0.16)));

	for line in -40..=40_i16 {
		let at = f32::from(line) * 0.5;
		world.spawn((
			Mesh3d::new(Arc::clone(&across)),
			Transform3d::from_xyz(0.0, 0.001, at),
		));
		world.spawn((
			Mesh3d::new(Arc::clone(&along)),
			Transform3d::from_xyz(at, 0.001, 0.0),
		));
	}
}

/// Sends frames to `ffmpeg`, which has to be installed.
struct Projector {
	ffmpeg: std::process::Child,
}

impl Projector {
	fn open(to: &Path) -> Result<Self, Box<dyn Error>> {
		let ffmpeg = Command::new("ffmpeg")
			.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
			.args(["-s", &format!("{WIDTH}x{HEIGHT}"), "-r", "60", "-i", "-"])
			.args(["-c:v", "libx264", "-preset", "fast", "-crf", "18"])
			.args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
			.arg(to)
			.stdin(Stdio::piped())
			.spawn()?;

		Ok(Self { ffmpeg })
	}

	fn show(&mut self, picture: &[u8]) -> Result<(), Box<dyn Error>> {
		let pipe = self.ffmpeg.stdin.as_mut().ok_or("ffmpeg takes no frames")?;
		pipe.write_all(picture)?;
		Ok(())
	}

	fn close(mut self) -> Result<(), Box<dyn Error>> {
		drop(self.ffmpeg.stdin.take());

		if self.ffmpeg.wait()?.success() {
			Ok(())
		} else {
			Err("ffmpeg could not write the film".into())
		}
	}
}
