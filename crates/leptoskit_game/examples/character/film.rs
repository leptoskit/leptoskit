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
use leptoskit_game::Collider;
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
use leptoskit_native::element::Element;

use crate::Cast;
use crate::Dice;
use crate::STEP;
use crate::terrain::Terrain;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
/// How far from the middle two people stand, in metres.
const APART: f32 = 0.6;
/// How long someone stands between two things they do, in seconds.
const PAUSE: f32 = 0.5;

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
	/// The furthest a heel or a ball slid while it stood, in metres.
	furthest: f32,
}

impl Actor {
	/// Carries out the current order for one step, and goes on to the next once
	/// it is done.
	fn direct(&mut self, character: &mut Character) {
		let slides = character
			.feet()
			.into_iter()
			.flatten()
			.map(|foot| foot.slide);
		self.furthest = slides.fold(self.furthest, f32::max);

		let Some(order) = self.orders.front().copied() else {
			self.stride = Stride::default();

			return;
		};
		self.since += STEP;

		let done = match order {
			Order::Wait(seconds) => {
				change(character, "stand", 0.4);
				self.since >= seconds
			}
			Order::Walk(seconds, _) => self.walk(character) && self.since >= seconds,
			Order::Stop => {
				let steps = character.motion() == Some("walk");

				if steps && character.phase() < 0.03 {
					character.play(Cue::new("stop").over(0.15));
				}

				!steps && character.is_finished()
			}
			Order::Turn => {
				if self.since == STEP {
					character.play(Cue::new("turn").over(0.3).again());
				}

				character.is_finished()
			}
			Order::Mash(seconds, fade) => {
				self.mash(character, fade);
				self.since >= seconds
			}
		};

		self.stride = character.stride(STEP);

		if let Order::Walk(_, share) = order {
			self.stride.travel *= share;
		}

		if done {
			self.orders.pop_front();
			self.since = 0.0;
		}
	}

	/// Gets the character walking, by way of its first steps. Whether it is.
	fn walk(&mut self, character: &mut Character) -> bool {
		if character.motion() == Some("walk") {
			return true;
		}

		self.since = 0.0;

		if character.motion() != Some("start") {
			change(character, "start", 0.3);
		} else if character.is_finished() {
			character.play(Cue::new("walk").from(0.7).over(0.2));
		}

		false
	}

	/// Starts or stops when the dice say so.
	fn mash(&mut self, character: &mut Character, fade: f32) {
		if self.since < self.next_press {
			return;
		}

		let walks = character.motion() == Some("walk");

		character.play(Cue::new(if walks { "stand" } else { "walk" }).over(fade));
		self.next_press += 0.1 + self.dice.roll() * 0.7;
	}
}

/// Changes to `motion` as soon as the one that plays has come to its end.
fn change(character: &mut Character, motion: &'static str, fade: f32) {
	let waits = character.motion() == Some("stand") || character.is_finished();

	if waits && character.motion() != Some(motion) {
		character.play(Cue::new(motion).over(fade));
	}
}

/// Someone in a film.
struct Role {
	at: Vec3,
	label: &'static str,
	holds_feet: bool,
	/// How much they move by themselves while they stand.
	idle: f32,
	orders: Vec<Order>,
}

/// One film: who is in it, where they are, and what it is called.
pub struct Film {
	caption: &'static str,
	ground: Terrain,
	roles: Vec<Role>,
	/// The camera's place from the actors', which it follows, and how high
	/// over their feet it looks.
	camera: Vec3,
	looks: f32,
}

impl Film {
	/// A film of one person on `ground`, seen from the side.
	fn of(caption: &'static str, ground: Terrain, orders: Vec<Order>) -> Self {
		let role = Role {
			at: Vec3::ZERO,
			label: "",
			holds_feet: true,
			idle: 1.0,
			orders,
		};

		Self {
			caption,
			ground,
			roles: vec![role],
			camera: Vec3::new(2.6, 1.0, 1.0),
			looks: 0.75,
		}
	}

	/// The same with two people side by side.
	fn beside(mut self, left: (&'static str, bool), right: (&'static str, bool)) -> Self {
		let orders = self.roles.remove(0).orders;
		self.roles = [(-APART, left), (APART, right)]
			.map(|(at, (label, holds_feet))| Role {
				at: Vec3::X * at,
				label,
				holds_feet,
				idle: 1.0,
				orders: orders.clone(),
			})
			.into();

		self
	}

	const fn seen_from(mut self, camera: Vec3, looks: f32) -> Self {
		self.camera = camera;
		self.looks = looks;
		self
	}
}

/// The film called `name`: `stand`, `pace`, `changes`, `walk`, `stop`, `turn`,
/// `slope`, `step`, `bank`, `course`, or `child`.
pub fn named(name: &str) -> Option<Film> {
	on_level_ground(name).or_else(|| on_rough_ground(name))
}

fn on_level_ground(name: &str) -> Option<Film> {
	let film = |caption, orders| Film::of(caption, Terrain::Flat, orders);

	Some(match name {
		"stand" => {
			let orders = [vec![Order::Wait(20.0)], walk_and_stop(1.5)].concat();
			let mut film = film("Standing: the motion alone, and with idle motion", orders)
				.beside(("alone (left): ", true), ("idle (right): ", true))
				.seen_from(Vec3::new(0.0, 1.25, 3.1), 1.0);
			film.roles[0].idle = 0.0;

			film
		}
		"pace" => film(
			"Steps follow the distance: full pace, half, full, and a turn",
			vec![
				Order::Wait(PAUSE),
				Order::Walk(2.4, 1.0),
				Order::Walk(2.6, 0.5),
				Order::Walk(1.2, 1.0),
				Order::Stop,
				Order::Wait(PAUSE),
				Order::Turn,
				Order::Wait(PAUSE),
				Order::Walk(1.5, 1.0),
				Order::Stop,
				Order::Wait(PAUSE),
			],
		),
		"changes" => {
			let mut film = film(
				"Starting and stopping at random: cut, and inertial",
				Vec::new(),
			)
			.beside(("cut (left): ", true), ("inertial (right): ", true))
			.seen_from(Vec3::new(0.0, 1.2, 3.0), 0.9);

			for (role, fade) in film.roles.iter_mut().zip([0.0, 0.25]) {
				role.orders = vec![Order::Wait(PAUSE), Order::Mash(10.0, fade)];
			}

			film
		}
		"walk" => film(
			"The same walk with its feet left alone, and held",
			walk_and_stop(3.6),
		)
		.beside(("left alone (left): ", false), ("held (right): ", true))
		.seen_from(Vec3::new(1.5, 0.9, 2.6), 0.6),
		"stop" => film("Three stops", [0.7, 1.3, 0.9].map(walk_and_stop).concat())
			.seen_from(Vec3::new(1.7, 0.6, 1.5), 0.5),
		"turn" => film(
			"Quarter turns on the spot, and out of a walk",
			vec![
				Order::Wait(PAUSE),
				Order::Turn,
				Order::Wait(PAUSE),
				Order::Turn,
				Order::Walk(0.6, 1.0),
				Order::Stop,
				Order::Turn,
				Order::Wait(PAUSE),
			],
		)
		.seen_from(Vec3::new(1.7, 0.8, 1.7), 0.5),
		_ => return None,
	})
}

fn on_rough_ground(name: &str) -> Option<Film> {
	let there_and_back = |caption, ground| {
		let way = walk_and_stop(3.0);
		let orders = [&way[..], &[Order::Turn, Order::Turn], &way[1..]].concat();
		Film::of(caption, ground, orders)
	};

	Some(match name {
		"slope" => there_and_back("Up a slope of 15 degrees and down", Terrain::Slope(15.0)),
		"step" => there_and_back(
			"Over a step of 18 cm and back",
			Terrain::Step {
				rise: 0.18,
				from: 1.1,
			},
		),
		"bank" => there_and_back(
			"A bank of 4 degrees with prints up to 4 cm deep",
			Terrain::Prints {
				depth: 0.04,
				slope: 4.0,
			},
		)
		.seen_from(Vec3::new(1.9, 0.7, 1.2), 0.5),
		"course" => Film::of(
			"Level ground, a slope of 12 degrees up and down, a step of 15 cm",
			Terrain::Course,
			walk_and_stop(6.6),
		)
		.seen_from(Vec3::new(1.9, 0.3, 0.15), 0.35),
		"child" => there_and_back(
			"The same walk on a child, over a step of 12 cm",
			Terrain::Step {
				rise: 0.12,
				from: 0.9,
			},
		)
		.seen_from(Vec3::new(1.9, 0.7, 0.8), 0.5),
		_ => return None,
	})
}

fn walk_and_stop(seconds: f32) -> Vec<Order> {
	vec![
		Order::Wait(PAUSE),
		Order::Walk(seconds, 1.0),
		Order::Stop,
		Order::Wait(PAUSE),
	]
}

impl Film {
	pub fn shoot(self, cast: &Cast, credit: &str, to: &Path) -> Result<(), Box<dyn Error>> {
		let mut app = GameApp::new();
		let ground = self.ground;
		app.add_plugin(CharacterPlugin).add_fn(
			Stage::FixedUpdate,
			"direct",
			move |world: &mut World| {
				world.for_each::<(&mut Character, &mut Actor)>(|(character, actor)| {
					actor.direct(character);
				});
				world.for_each::<(&mut Transform3d, &Actor)>(|(place, actor)| {
					*place = actor.stride.from_place(place);
					place.translation.y = ground.height(place.translation);
				});
			},
		);
		let world = app.world_mut();
		light(world);
		dress(world, ground);

		let people: Vec<Entity> = self
			.roles
			.into_iter()
			.map(|role| cast_role(world, cast, role))
			.collect();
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
			let look = target + Vec3::Y * self.looks;

			if let Some(place) = world.get_component_mut::<Transform3d>(camera) {
				*place =
					Transform3d::from_translation(target + self.camera).looking_at(look, Vec3::Y);
			}

			let (caption, credit) = (self.caption, credit.to_owned());
			let people = &people;
			let picture =
				session.step_and_render(STEP, |world| titles(world, people, caption, credit))?;
			film.show(&picture)?;
		}

		film.close()
	}
}

fn cast_role(world: &mut World, cast: &Cast, role: Role) -> Entity {
	let mut character = cast.character().hold_feet(role.holds_feet);
	character.set_idle_motion(role.idle);

	world.spawn((
		Transform3d::from_translation(role.at),
		Mesh3d::new(Arc::clone(cast.body.model())),
		character,
		Actor {
			label: role.label,
			orders: role.orders.into(),
			since: 0.0,
			dice: Dice(7),
			next_press: 0.5,
			stride: Stride::default(),
			furthest: 0.0,
		},
	))
}

/// What is written over the picture.
fn titles(world: &World, people: &[Entity], caption: &'static str, credit: String) -> Element {
	let mut lines = View()
		.class("flex-col px-6 py-4 gap-2 bg-[#0b1016]")
		.child(Text(caption).class("text-2xl text-white"));

	for person in people {
		let line = describe(world, *person).unwrap_or_default();
		lines = lines.child(Text(line).class("text-2xl text-[#ffd166]"));
	}

	let credit = View()
		.class("px-6 py-3 bg-[#0b1016]")
		.child(Text(credit).class("text-lg text-[#b9c4cf]"));

	View()
		.class("flex-col justify-between w-full h-full")
		.child(lines)
		.child(credit)
}

/// The motion someone plays, how far each foot slid since it came down, and
/// the furthest any has.
fn describe(world: &World, person: Entity) -> Option<String> {
	let character = world.get_component::<Character>(person)?;
	let Actor {
		label, furthest, ..
	} = world.get_component::<Actor>(person)?;
	let furthest = furthest * 1000.0;
	let motion = character.motion()?;
	let [left, right] = character.feet()?.map(|foot| {
		let stands = if foot.planted { "held" } else { "free" };
		format!("{stands} {:.1} mm", foot.slide * 1000.0)
	});

	Some(format!(
		"{label}{motion}, left {left}, right {right}, most {furthest:.1} mm"
	))
}

/// Where the actors are between them.
fn middle(world: &World, people: &[Entity]) -> Vec3 {
	let places = people
		.iter()
		.filter_map(|person| world.get_component::<Transform3d>(*person));
	places.map(|place| place.translation).sum::<Vec3>() / people.len() as f32
}

/// A sun, and a sky.
fn light(world: &mut World) {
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
}

/// The ground, with a line every half metre.
fn dress(world: &mut World, ground: Terrain) {
	let paint = |shade: f32| {
		ProceduralMaterial::new()
			.base_color([shade, shade, shade, 1.0])
			.roughness(0.9)
	};

	for (place, half) in ground.blocks() {
		let block = Asset::box_mesh((half * 2.0).to_array(), paint(0.42));
		world.spawn((place, Collider::cuboid(half), Mesh3d::new(Arc::new(block))));
	}

	let line = |size| Mesh3d::new(Arc::new(Asset::box_mesh(size, paint(0.16))));
	let across = line([0.5, 0.004, 0.012]);
	let along = line([0.012, 0.004, 0.5]);

	for (x, z) in (-10..=10_i16).flat_map(|x| (-10..=20_i16).map(move |z| (x, z))) {
		let at = Vec3::new(f32::from(x), 0.0, f32::from(z)) / 2.0;

		for (mesh, aside) in [(&across, Vec3::X), (&along, Vec3::Z)] {
			let at = at + aside * 0.25;
			let mut place = Transform3d::from_translation(at.with_y(ground.height(at)));
			place.rotation = ground.turn(at);
			world.spawn((mesh.clone(), place));
		}
	}
}

/// Sends frames to `ffmpeg`, which has to be installed.
struct Projector {
	ffmpeg: std::process::Child,
}

impl Projector {
	fn open(to: &Path) -> Result<Self, Box<dyn Error>> {
		let ffmpeg = Command::new("ffmpeg")
			.args(["-v", "error", "-y"])
			.args(["-f", "rawvideo", "-pix_fmt", "rgba"])
			.args(["-s", &format!("{WIDTH}x{HEIGHT}")])
			.args(["-r", "60", "-i", "-"])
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
