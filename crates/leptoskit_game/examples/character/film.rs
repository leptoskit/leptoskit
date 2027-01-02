//! Films a character through the engine's own renderer.

use std::collections::VecDeque;
use std::error::Error;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;

use glam::Quat;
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
use crate::give;
use crate::talk::Line;
use crate::terrain::Terrain;
use crate::touch::Scene;

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
/// How far from the middle two people stand, in metres.
const APART: f32 = 0.6;
/// How long someone stands between two things they do, in seconds.
const PAUSE: f32 = 0.5;
/// How long it takes to come past someone, in seconds, and at what share of
/// the pace of the walk.
const PASS: (f32, f32) = (5.5, 0.65);
/// Where the one who stands is, and where the one who comes past starts from.
const PASS_AT: [Vec3; 2] = [Vec3::ZERO, Vec3::new(2.7, 0.0, 1.2)];
/// How far the two are turned to the left, in degrees. The one who stands is
/// half turned to the other, or a blink would hide that the eyes are there
/// before the head.
const PASS_TURNED: [f32; 2] = [35.0, -90.0];
/// How long it takes to walk out of sight, in seconds.
const AWAY: f32 = 20.0;
/// How fast someone who comes back turns to the place, in radians a second.
const STEERS: f32 = 0.1;
/// When each of them notices the other, in seconds.
const PASS_NOTICES: [f32; 2] = [1.0, 1.4];
const PASS_SEEN_FROM: Vec3 = Vec3::new(-0.6, 1.5, 3.6);
/// How bright the sun and the sky are when they shine in a face.
const IN_THE_FACE: (f32, f32) = (5.0, 1.0);
/// Where the camera is from a face it is close to: to the right of it, over it,
/// and in front of it, in metres.
const CLOSE: Vec3 = Vec3::new(-0.5, 0.0, 1.1);
/// The share of its way from them that a camera which comes near keeps.
const NEAREST: f32 = 0.62;
/// How much of the picture's height that lens sees, in radians.
const LENS: f32 = 0.22;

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

/// Something in the air that everyone looks at while it is there.
struct Ball {
	/// Where it is after so many seconds, from the feet of the first actor.
	path: fn(f32) -> Option<Vec3>,
	since: f32,
}

/// Where the ball is: so many degrees to the left at first and at the end, and
/// whether it is close and low, as if in a hand.
struct Stop {
	seconds: f32,
	from: f32,
	to: f32,
	is_in_hand: bool,
}

impl Stop {
	const fn at(degrees: f32) -> Self {
		Self {
			seconds: 1.5,
			from: degrees,
			to: degrees,
			is_in_hand: false,
		}
	}
}

/// It goes from place to place, then slowly round from the left to behind, and
/// comes back on the right. In the first second there is none.
const STOPS: [Stop; 6] = [
	Stop::at(30.0),
	Stop::at(-60.0),
	Stop {
		is_in_hand: true,
		..Stop::at(0.0)
	},
	Stop::at(60.0),
	Stop {
		seconds: 6.0,
		to: 360.0,
		..Stop::at(60.0)
	},
	Stop::at(-10.0),
];
/// How far away the ball is, and how high, in metres.
const BALL: (f32, f32) = (1.2, 1.6);
const BALL_IN_HAND: (f32, f32) = (0.45, 1.2);

fn lure(time: f32) -> Option<Vec3> {
	let mut passed = time - 1.0;

	for stop in &STOPS {
		if (0.0..stop.seconds).contains(&passed) {
			let (away, height) = if stop.is_in_hand { BALL_IN_HAND } else { BALL };
			let degrees = stop.from + (stop.to - stop.from) * passed / stop.seconds;
			let (sine, cosine) = degrees.to_radians().sin_cos();

			return Some(Vec3::new(sine * away, height, cosine * away));
		}

		passed -= stop.seconds;
	}

	None
}

/// Someone in a film.
struct Role {
	at: Vec3,
	/// Which way they stand, in degrees to the left.
	turned: f32,
	/// Which of the others they look at.
	watches: Option<usize>,
	/// When they notice who they look at, in seconds.
	notices: f32,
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
	/// Whether it comes nearer as they come nearer to each other.
	comes_near: bool,
	/// Whether it stays where it is, and they walk away from it and come back.
	stays: bool,
	/// Whose face it stays close to instead.
	face: Option<usize>,
	sun: DirectionalLight3d,
	ball: Option<Ball>,
	/// The things their hands go to.
	scene: Option<Scene>,
}

impl Film {
	/// A film of one person on `ground`, seen from the side.
	fn of(caption: &'static str, ground: Terrain, orders: Vec<Order>) -> Self {
		let role = Role {
			at: Vec3::ZERO,
			turned: 0.0,
			watches: None,
			notices: 0.0,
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
			comes_near: false,
			stays: false,
			face: None,
			sun: DirectionalLight3d {
				intensity: 3.0,
				direction: [-0.5, -0.8, 0.35],
				ambient: 0.5,
				..DirectionalLight3d::default()
			},
			ball: None,
			scene: None,
		}
	}

	/// The same with two people side by side.
	fn beside(mut self, left: (&'static str, bool), right: (&'static str, bool)) -> Self {
		let orders = self.roles.remove(0).orders;
		self.roles = [(-APART, left), (APART, right)]
			.map(|(at, (label, holds_feet))| Role {
				at: Vec3::X * at,
				turned: 0.0,
				watches: None,
				notices: 0.0,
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

	/// The same film, close to the face of one of its people.
	pub const fn close_to(mut self, person: usize) -> Self {
		self.face = Some(person);
		self
	}
}

/// The film called `name`: `stand`, `pace`, `changes`, `walk`, `stop`, `turn`,
/// `away`, `gaze`, `watch`, `pass`, `post`, `shoulder`, `basket`, `carry`,
/// `give`, `slope`, `step`, `bank`, `course`, or `child`.
pub fn named(name: &str) -> Option<Film> {
	on_level_ground(name)
		.or_else(|| on_rough_ground(name))
		.or_else(|| of_looks(name))
		.or_else(|| of_hands(name))
}

fn of_hands(name: &str) -> Option<Film> {
	let film = |caption, orders| Film::of(caption, Terrain::Flat, orders);

	Some(match name {
		"post" => {
			let orders = vec![
				Order::Wait(PAUSE),
				Order::Walk(1.0, 1.0),
				Order::Stop,
				Order::Wait(3.0),
			];
			let mut film = film("A hand on a post on the way", orders)
				.seen_from(Vec3::new(-1.75, 1.45, 0.15), 1.15);
			film.scene = Some(Scene::Post);
			film.sun.direction = [0.6, -0.8, 0.35];

			film
		}
		"shoulder" => {
			let mut film = film("A hand on a shoulder", vec![Order::Wait(5.8)])
				.beside(("", true), ("", true))
				.seen_from(Vec3::new(-0.5, 1.4, 1.75), 1.1);
			film.roles[0].at = Vec3::new(-0.27, 0.0, -0.3);
			film.roles[1].at = Vec3::new(0.12, 0.0, 0.05);
			film.roles[0].turned = 15.0;
			film.scene = Some(Scene::Shoulder);
			film.sun.direction = [0.4, -0.8, -0.6];

			film
		}
		"basket" => {
			let mut film = film("Two hands on a basket", vec![Order::Wait(6.4)])
				.seen_from(Vec3::new(1.15, 1.6, 1.6), 1.05);
			film.scene = Some(Scene::Basket);
			film.sun.direction = [-0.6, -0.8, -0.5];

			film
		}
		"give" => {
			let mut film = film("A boy takes a mango to his father", Vec::new())
				.beside(("", true), ("", true))
				.seen_from(give::SEEN_FROM, give::LOOKS);
			let [boy, father] = &mut film.roles[..] else {
				return None;
			};
			(boy.at, boy.orders) = (Vec3::ZERO, give::orders());
			(father.at, father.turned) = (give::FATHER_AT, give::FATHER_TURNED);
			father.orders = vec![Order::Wait(give::SECONDS)];
			film.scene = Some(Scene::Give);
			film.comes_near = true;
			film.sun.direction = [-0.35, -0.7, -0.7];
			(film.sun.intensity, film.sun.ambient) = (4.5, 0.9);

			film
		}
		"carry" => {
			let orders = vec![
				Order::Wait(4.6),
				Order::Turn,
				Order::Walk(1.2, 1.0),
				Order::Stop,
				Order::Wait(PAUSE),
			];
			let mut film = film("A mango and a stone that go along", orders)
				.seen_from(Vec3::new(0.9, 1.55, 1.5), 1.05);
			film.scene = Some(Scene::Carry);
			film.sun.direction = [-0.6, -0.8, -0.5];

			film
		}
		_ => return None,
	})
}

fn of_looks(name: &str) -> Option<Film> {
	let film = |caption, orders| Film::of(caption, Terrain::Flat, orders);

	Some(match name {
		"gaze" => {
			let mut film = film("Eyes on the ball", vec![Order::Wait(16.0)])
				.seen_from(Vec3::new(0.25, 1.62, 0.95), 1.5);
			film.ball = Some(Ball {
				path: lure,
				since: 0.0,
			});

			film
		}
		"talk" => {
			let mut film = film("Saying a line", vec![Order::Wait(PAUSE)])
				.seen_from(Vec3::new(-0.45, 1.6, 1.3), 1.35);
			film.sun.direction = [0.35, -0.5, -0.8];
			(film.sun.intensity, film.sun.ambient) = IN_THE_FACE;
			// Whoever they talk to is beside the camera.
			film.ball = Some(Ball {
				path: |_| Some(Vec3::new(-0.9, 1.5, 1.4)),
				since: 0.0,
			});

			film
		}
		"watch" => {
			let mut film = film("Watching someone who walks past", walk_and_stop(4.0))
				.beside(("walks: ", true), ("watches: ", true))
				.seen_from(Vec3::new(-1.6, 1.5, 3.4), 1.15);
			let [walks, watches] = &mut film.roles[..] else {
				return None;
			};
			(walks.at, walks.watches) = (Vec3::new(0.0, 0.0, -2.0), Some(1));
			(watches.at, watches.turned) = (Vec3::new(1.1, 0.0, 0.6), -90.0);
			watches.watches = Some(0);
			watches.orders = vec![Order::Wait(7.0)];

			film
		}
		// Whoever walks has to be in the walk from the start.
		"pass" => {
			let mut film = film("Someone comes past", vec![Order::Wait(PASS.0)])
				.beside(("stands: ", true), ("comes past: ", true))
				.seen_from(PASS_SEEN_FROM, 1.0);
			film.sun.direction = [0.35, -0.5, -0.8];
			(film.sun.intensity, film.sun.ambient) = IN_THE_FACE;
			film.roles[1].orders = vec![Order::Walk(PASS.0, PASS.1)];

			for (person, role) in film.roles.iter_mut().enumerate() {
				role.at = PASS_AT[person];
				role.turned = PASS_TURNED[person];
				role.watches = Some(1 - person);
				role.notices = PASS_NOTICES[person];
			}

			film
		}
		_ => return None,
	})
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
		"away" => {
			let around = [Order::Turn, Order::Turn];
			let way = |seconds| [Order::Walk(seconds, 1.0), Order::Stop];
			let orders = [
				&[Order::Wait(1.0)],
				&around[..],
				&way(AWAY)[..],
				&around,
				&way(AWAY),
				&[Order::Wait(1.0)],
			];
			let mut film = film("From 1 m to 30 m, and back", orders.concat())
				.seen_from(Vec3::new(0.0, 1.5, 1.0), 1.3);
			film.stays = true;
			film.sun.direction = [-0.35, -0.6, -0.7];

			film
		}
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
	/// Films it with one of `casts` for each role, and the last for all that
	/// are left. If the first has a line to say, the film is as long as that.
	pub fn shoot(self, casts: &[Cast], credit: &str, to: &Path) -> Result<(), Box<dyn Error>> {
		let mut app = GameApp::new();
		let (ground, comes_back) = (self.ground, self.stays);
		app.add_plugin(CharacterPlugin).add_fn(
			Stage::FixedUpdate,
			"direct",
			move |world: &mut World| {
				world.for_each::<(&mut Character, &mut Actor)>(|(character, actor)| {
					actor.direct(character);
				});
				world.for_each::<(&mut Transform3d, &Actor)>(|(place, actor)| {
					*place = actor.stride.from_place(place);

					if comes_back && matches!(actor.orders.front(), Some(Order::Walk(..))) {
						steer(place);
					}

					place.translation.y = ground.height(place.translation);
				});
			},
		);
		app.add_fn(Stage::FixedUpdate, "ball", throw);
		let world = app.world_mut();
		light(world, self.sun);
		dress(world, ground, self.stays);

		let watches = self.roles.iter().map(|role| (role.watches, role.notices));
		let watches: Vec<_> = watches.collect();
		let last = casts.len() - 1;
		let line = casts[0].line.as_ref();
		let mut roles = self.roles;

		if let Some(line) = line {
			roles[0].orders = vec![Order::Wait(line.seconds())];
		}

		let people: Vec<Entity> = roles
			.into_iter()
			.enumerate()
			.map(|(index, role)| cast_role(world, &casts[index.min(last)], role))
			.collect();

		if let Some(ball) = self.ball {
			let paint = ProceduralMaterial::new().base_color([0.8, 0.1, 0.05, 1.0]);
			let mesh = Mesh3d::new(Arc::new(Asset::sphere(0.025, 24, 16, paint)));
			world.spawn((Transform3d::IDENTITY, mesh, ball));
		}

		let things = self.scene.map(|scene| scene.build(world));
		let things = things.unwrap_or_default();
		let mut target = middle(world, &people);
		let first = spread(world, &people);
		let lens = Camera3d {
			fov_y: self.face.map_or(Camera3d::default().fov_y, |_| LENS),
			..Camera3d::default()
		};
		let camera = world.spawn((lens, Transform3d::IDENTITY));
		let mut session = GameSession::new(app, WIDTH, HEIGHT);
		let mut film = Projector::open(to, line)?;
		let mut time = 0.0;

		while people.iter().any(|person| {
			let actor = session.app().world().get_component::<Actor>(*person);
			actor.is_some_and(|actor| !actor.orders.is_empty())
		}) {
			let world = session.app_mut().world_mut();

			notice(world, &people, &watches, time);

			if let Some(line) = line {
				line.direct(world, people[0], time);
			}

			if let Some(scene) = self.scene {
				scene.direct(world, &casts[0].clips, (&people, &things), time);
			}

			time += STEP;

			if !self.stays {
				target = target.lerp(middle(world, &people), 0.08);
			}

			let close = self
				.face
				.and_then(|person| close_up(world, *people.get(person)?));
			let away = if self.comes_near {
				(spread(world, &people) / first).max(NEAREST)
			} else {
				1.0
			};
			let from = target + self.camera * Vec3::new(away, 1.0, away);
			let (from, look) = close.unwrap_or((from, target + Vec3::Y * self.looks));

			if let Some(place) = world.get_component_mut::<Transform3d>(camera) {
				*place = Transform3d::from_translation(from).looking_at(look, Vec3::Y);
			}

			let (mut caption, credit) = (self.caption.to_owned(), credit.to_owned());

			if self.stays {
				let away = middle(world, &people).distance(from);
				caption = format!("{caption}: {away:.1} m");
			}

			// A face needs the room, and its feet are not in the picture.
			let has_feet = close.is_none() && self.scene.is_none();
			let people = if has_feet { &people[..] } else { &[] };
			let picture =
				session.step_and_render(STEP, |world| titles(world, people, caption, credit))?;
			film.show(&picture)?;
		}

		film.close()
	}
}

/// Takes the ball further, and has everyone look at it while it is there.
fn throw(world: &mut World) {
	let mut at = None;
	world.for_each::<(&mut Transform3d, &mut Ball)>(|(place, ball)| {
		ball.since += STEP;
		at = Some((ball.path)(ball.since));
		// Below the ground nobody sees it.
		place.translation = at.flatten().unwrap_or(Vec3::NEG_Y);
	});

	let Some(at) = at else {
		return;
	};

	world.for_each::<(&mut Character, &Actor)>(|(character, _)| match at {
		Some(at) => character.look_at(at),
		None => character.look_freely(),
	});
}

/// Has all of `people` look at who they watch, once it is time to notice them.
fn notice(world: &mut World, people: &[Entity], watches: &[(Option<usize>, f32)], time: f32) {
	for (person, (other, notices)) in people.iter().zip(watches) {
		let other = other.filter(|_| time >= *notices);
		let character = world.get_component_mut::<Character>(*person);

		if let (Some(character), Some(other)) = (character, other) {
			character.look_at(people[other]);
		}
	}
}

fn cast_role(world: &mut World, cast: &Cast, role: Role) -> Entity {
	let mut character = cast.character().hold_feet(role.holds_feet);
	character.set_idle_motion(role.idle);

	world.spawn((
		Transform3d {
			rotation: Quat::from_rotation_y(role.turned.to_radians()),
			..Transform3d::from_translation(role.at)
		},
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
fn titles(world: &World, people: &[Entity], caption: String, credit: String) -> Element {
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

/// Where the camera has to be for someone's face, and what it looks at. It goes
/// with them and does not turn with their head.
fn close_up(world: &World, person: Entity) -> Option<(Vec3, Vec3)> {
	let character = world.get_component::<Character>(person)?;
	let place = world.get_component::<Transform3d>(person)?;
	let [left, right] = ["eye_l", "eye_r"].map(|eye| character.bone(eye));
	let eyes = left?.translation.midpoint(right?.translation);
	let look = place.translation + place.rotation * eyes;

	Some((look + place.rotation * CLOSE, look))
}

/// How far the first actor is from the middle between all of them.
fn spread(world: &World, people: &[Entity]) -> f32 {
	let first = world.get_component::<Transform3d>(people[0]);
	first.map_or(0.0, |first| {
		first.translation.distance(middle(world, people))
	})
}

/// Turns someone who comes back a little further to where they started.
fn steer(place: &mut Transform3d) {
	let way = place.rotation.inverse() * -place.translation;
	let off = way.x.atan2(way.z);

	if way.length() > 1.0 && off.abs() < 1.0 {
		let most = STEERS * STEP;
		place.rotation *= Quat::from_rotation_y(off.clamp(-most, most));
	}
}

/// Where the actors are between them.
fn middle(world: &World, people: &[Entity]) -> Vec3 {
	let places = people
		.iter()
		.filter_map(|person| world.get_component::<Transform3d>(*person));
	places.map(|place| place.translation).sum::<Vec3>() / people.len() as f32
}

/// A sun, and a sky.
fn light(world: &mut World, sun: DirectionalLight3d) {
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
	world.spawn((sun,));
}

/// The ground, with a line every half metre, as `far` as someone walks away.
fn dress(world: &mut World, ground: Terrain, far: bool) {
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

	let ahead = if far { -80..=2 } else { -10..=20_i16 };

	for (x, z) in (-10..=10_i16).flat_map(|x| ahead.clone().map(move |z| (x, z))) {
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
	fn open(to: &Path, line: Option<&Line>) -> Result<Self, Box<dyn Error>> {
		let ffmpeg = Command::new("ffmpeg")
			.args(["-v", "error", "-y"])
			.args(["-f", "rawvideo", "-pix_fmt", "rgba"])
			.args(["-s", &format!("{WIDTH}x{HEIGHT}")])
			.args(["-r", "60", "-i", "-"])
			.args(line.map(Line::as_input).into_iter().flatten())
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
