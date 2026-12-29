//! Tries a character on a model of your own, without a game: how smoothly it
//! changes motion, and what it costs.
//!
//! ```text
//! cargo run --release -p leptoskit_game --example character -- person.glb \
//!     --loop stand=Take:7.0-8.1 --loop walk=Take:5.05-6.2 mash
//! ```
//!
//! `--loop` and `--once` name a motion, the clip it is in, and the seconds it
//! runs from and to. The first is what the character does at rest and the
//! second what `mash` changes to and from.
//!
//! - `mash` changes fifty times at random moments, cutting and fading, and
//!   prints how suddenly any joint moved.
//! - `cost` prints the microseconds a fixed step takes for 1, 24, 100,
//!   and 200 characters.
//! - `film <name> <file.mp4>` films `pace` or `changes` with the engine's
//!   renderer. It needs `ffmpeg`, and motions called `stand`, `start`, `walk`,
//!   `stop`, and `turn`. `--credit` puts a line under the picture.

mod film;

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use film::Film;
use film::Order;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::GameApp;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Transform3d;
use leptoskit_game::World;

pub const STEP: f32 = 1.0 / 60.0;
/// Steps that are not timed, so that memory and caches have settled.
const WARM_UP: usize = 200;
const TIMED: usize = 1800;

fn main() -> Result<(), Box<dyn Error>> {
	let mut arguments = std::env::args().skip(1);
	let model = arguments.next().ok_or("which model? give a .glb")?;
	let model = Arc::new(Asset::from_slice(&std::fs::read(model)?)?);
	let body = Arc::new(Body::new(&model)?);
	let mut motions = Motions::new();
	let mut commands = Vec::new();
	let mut credit = String::new();

	while let Some(argument) = arguments.next() {
		match argument.as_str() {
			"--loop" | "--once" => {
				let motion = parse_motion(&arguments.next().ok_or("which motion?")?)?;
				let motion = if argument == "--once" {
					motion.once()
				} else {
					motion
				};
				motions = motions.with(&body, &motion)?;
			}
			"--credit" => credit = arguments.next().ok_or("which credit?")?,
			_ => commands.push(argument),
		}
	}

	let stage = Cast {
		names: motions.names().map(str::to_owned).collect(),
		motions: Arc::new(motions),
		body,
	};

	let commands: Vec<&str> = commands.iter().map(String::as_str).collect();

	match commands[..] {
		["mash"] => stage.mash(),
		["cost"] => stage.cost(),
		["film", name, to] => film(name, credit)?.shoot(&stage, Path::new(to))?,
		_ => return Err(format!("{commands:?} is not a command").into()),
	}

	Ok(())
}

/// The films there are.
fn film(name: &str, credit: String) -> Result<Film, Box<dyn Error>> {
	let film = match name {
		"pace" => Film {
			caption: "Steps follow the distance: full pace, half, full, and a turn",
			actors: vec![(
				Vec3::ZERO,
				"",
				vec![
					Order::Wait(0.8),
					Order::Walk(2.4, 1.0),
					Order::Walk(2.6, 0.5),
					Order::Walk(1.2, 1.0),
					Order::Stop,
					Order::Wait(0.5),
					Order::Turn,
					Order::Wait(0.2),
					Order::Walk(1.5, 1.0),
					Order::Stop,
					Order::Wait(0.8),
				],
			)],
			camera: Vec3::new(2.7, 1.1, 0.9),
			credit,
		},
		"changes" => Film {
			caption: "Starting and stopping at random: cut, and inertial",
			actors: vec![
				(
					Vec3::new(-0.6, 0.0, 0.0),
					"cut (left): ",
					vec![Order::Wait(0.5), Order::Mash(10.0, 0.0)],
				),
				(
					Vec3::new(0.6, 0.0, 0.0),
					"inertial (right): ",
					vec![Order::Wait(0.5), Order::Mash(10.0, 0.25)],
				),
			],
			camera: Vec3::new(0.0, 1.2, 3.0),
			credit,
		},
		_ => return Err(format!("there is no film called `{name}`").into()),
	};

	Ok(film)
}

/// Reads `name=clip:from-to`.
fn parse_motion(text: &str) -> Result<Motion, Box<dyn Error>> {
	let (name, rest) = text.split_once('=').ok_or("write name=clip:from-to")?;
	let (clip, range) = rest.rsplit_once(':').ok_or("write name=clip:from-to")?;
	let (from, to) = range.split_once('-').ok_or("write name=clip:from-to")?;

	Ok(Motion::new(name.to_owned())
		.clip(clip.to_owned())
		.between(from.parse()?, to.parse()?))
}

pub struct Cast {
	names: Vec<String>,
	motions: Arc<Motions>,
	pub body: Arc<Body>,
}

impl Cast {
	pub fn character(&self) -> Character {
		Character::new(&self.body, &self.motions).playing(self.names[0].clone())
	}

	/// Changes motion at random moments and reports the most sudden movement of
	/// any joint in the character's own space.
	fn mash(&self) {
		for (what, fade) in [("cut", 0.0), ("faded over 0.25 s", 0.25)] {
			let mut dice = Dice(7);
			let mut watch = Watch::default();
			self.run(|step, character| {
				if step == 0 {
					let press = watch.presses;
					character.play(Cue::new(self.names[(press + 1) % 2].clone()).over(fade));
					watch.presses += 1;
				}

				watch.look(&self.body, character, step == 0);
				(watch.presses <= 50).then(|| step < (dice.roll() * 40.0) as usize)
			});
			watch.report(&format!("{what}, 50 changes"));
		}

		for name in &self.names {
			let mut watch = Watch::default();
			let mut steps = 0;
			self.run(|_, character| {
				if steps == 0 {
					character.play(Cue::new(name.clone()).over(0.0));
				} else if steps > 2 {
					watch.look(&self.body, character, false);
				}

				steps += 1;
				(steps < 300).then_some(true)
			});
			watch.report(&format!("{name}, on its own"));
		}
	}

	/// Steps one character that goes where its motion takes it. `each` is told
	/// how many steps it has been since it last said `false`, and ends the run
	/// with `None`.
	fn run(&self, mut each: impl FnMut(usize, &mut Character) -> Option<bool>) {
		let mut app = GameApp::new();
		app.add_plugin(CharacterPlugin);
		let person = app
			.world_mut()
			.spawn((Transform3d::IDENTITY, self.character()));
		let mut step = 0;

		loop {
			let mut go_on = None;
			app.world_mut()
				.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
					go_on = each(step, character);
					*place = character.stride(STEP).from_place(place);
				});

			match go_on {
				Some(true) => step += 1,
				Some(false) => step = 0,
				None => break,
			}

			app.step_fixed();
		}

		debug_assert!(app.world().is_alive(person));
	}

	/// Times a fixed step in which every character walks and one in ten has
	/// just changed motion.
	fn cost(&self) {
		println!(
			"{} bones, {} motions",
			self.body.bone_names().len(),
			self.names.len()
		);

		for people in [1, 24, 100, 200] {
			let times = self.time_steps(people);
			let after =
				|share: f32| times[(times.len() as f32 * share) as usize].as_secs_f64() * 1.0e6;
			println!(
				"{people:>3} characters: {:>7.1} µs a step, {:>5.2} µs each; 99th percentile {:.1} µs",
				after(0.5),
				after(0.5) / f64::from(people),
				after(0.99)
			);
		}
	}

	/// How long each fixed step of a crowd took, the shortest first.
	fn time_steps(&self, people: u16) -> Vec<Duration> {
		let mut app = GameApp::new();
		app.add_plugin(CharacterPlugin);

		for index in 0..people {
			let start = f32::from(index) / f32::from(people);
			let cue = Cue::new(self.names[1].clone()).from(start);
			let character = Character::new(&self.body, &self.motions).playing(cue);
			app.world_mut().spawn((Transform3d::IDENTITY, character));
		}

		let mut times = Vec::new();

		for step in 0..WARM_UP + TIMED {
			self.press(app.world_mut(), step);
			let start = Instant::now();
			app.step_fixed();
			times.push(start.elapsed());
		}

		times.drain(..WARM_UP);
		times.sort_unstable();

		times
	}

	/// Moves everyone where their motion takes them, and has each change motion
	/// once in a while.
	fn press(&self, world: &mut World, step: usize) {
		let mut index = 0;

		world.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
			if (step + index * 7).is_multiple_of(70) {
				let next = usize::from(character.motion() == Some(&*self.names[0]));
				character.play(self.names[next].clone());
			}

			*place = character.stride(STEP).from_place(place);
			index += 1;
		});
	}
}

/// Follows every bone from step to step.
#[derive(Default)]
struct Watch {
	presses: usize,
	last: Vec<Vec3>,
	now: Vec<Vec3>,
	moved: (f32, String),
	swerved: (f32, String),
	at_changes: f32,
}

impl Watch {
	/// Compares where every joint is with where it was a step ago, and with
	/// where it would be had it gone straight on. `changing` marks the step
	/// after which a new motion shows.
	fn look(&mut self, body: &Body, character: &Character, changing: bool) {
		let next: Vec<Vec3> = body
			.bone_names()
			.filter_map(|name| character.bone(name))
			.map(|bone| bone.translation)
			.collect();
		let last = std::mem::replace(&mut self.now, next);
		let before = std::mem::replace(&mut self.last, last);
		let steps = self.now.iter().zip(&self.last);
		note(
			&mut self.moved,
			body,
			steps.map(|(now, last)| now.distance(*last)),
		);

		let steps = self.now.iter().zip(&self.last).zip(&before);
		let swerved = steps.map(|((now, last), before)| now.distance(*last * 2.0 - *before));

		if changing {
			self.at_changes = swerved.clone().fold(self.at_changes, f32::max);
		}

		note(&mut self.swerved, body, swerved);
	}

	fn report(&self, what: &str) {
		println!(
			"{what}: a joint moved at most {:.1} mm in a step ({}) and swerved {:.1} mm ({}), {:.1} mm as a change began",
			self.moved.0 * 1000.0,
			self.moved.1,
			self.swerved.0 * 1000.0,
			self.swerved.1,
			self.at_changes * 1000.0,
		);
	}
}

/// Keeps the largest of `lengths`, one for each bone, and that bone's name.
fn note(most: &mut (f32, String), body: &Body, lengths: impl Iterator<Item = f32>) {
	for (length, name) in lengths.zip(body.bone_names()) {
		if length > most.0 {
			*most = (length, name.to_owned());
		}
	}
}

/// Numbers that look random and are the same every time.
pub struct Dice(pub u64);

impl Dice {
	pub fn roll(&mut self) -> f32 {
		self.0 = self
			.0
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1);
		(self.0 >> 40) as f32 / (1_u64 << 24) as f32
	}
}
