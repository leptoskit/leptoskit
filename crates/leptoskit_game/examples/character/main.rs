//! Tries a character on a model of your own, without a game: how smoothly it
//! changes motion, and what it costs.
//!
//! ```text
//! cargo run --release -p leptoskit_game --example character -- person.glb \
//!     --loop stand=Take:7.0-8.1 --loop walk=Take:4.8-6.2 mash stand walk
//! ```
//!
//! `--loop` and `--once` name a motion, the clip it is in, and the seconds it
//! runs from and to. A name alone is the whole clip of that name. `--layer` is a
//! loop that lies over the others. After `--from clips.glb` they come from that
//! file instead of the model.
//!
//! A model can come in up to four levels of detail, with commas between their
//! files, the finest first: `person.glb,far.glb`. The normals of its cloth follow
//! the folds where a file names it: `person.glb+Skirt+Shawl,far.glb`.
//!
//! - `label <clip> <to.glb>` works out when each foot stands, and writes a copy
//!   of the model that says so. Feet are only held in clips that do.
//! - `feet <clip> <grounds…>` walks a whole clip over `flat`, `slope:15`,
//!   `step:0.18`, `prints:0.04`, or `bank:4`, with the feet left alone and
//!   held, and prints how far they slid.
//! - `mash <one> <other>` changes between two motions fifty times at random
//!   moments, cutting and fading, and prints how suddenly any joint moved.
//! - `cost <one> <other> <grounds…>` prints the microseconds a fixed step takes
//!   for 1, 24, 100, and 200 characters that change between two motions and
//!   look at something on each kind of ground, with their hands free, with both
//!   on something, with something in both, and with every `--layer` over it.
//! - `crowd <motion>` prints how long a whole frame takes with 20 people at 10 to
//!   30 m, in the levels that suit them and all in the finest.
//! - `film <name> <file.mp4>` films one of [`film::named`] with the engine's
//!   renderer. It needs `ffmpeg`, and motions called `stand`, `start`, `walk`,
//!   `stop`, and `turn`. `--credit` puts a line under the picture.
//!
//!   `give` also needs `give`, `take`, and `carry_right`.
//!
//!   `talk` needs `--say voice.mp3 letters.tsv` as well: a recorded line, and when
//!   each letter is said. [`Line::read`] has more about that.
//!
//!   `<name>:0` stays close to the face of the first person in it, and `:1` to
//!   that of the second. `--and other.glb` gives the second a model of their
//!   own, with the motions that come after it.

mod crowd;
mod film;
mod give;
mod soles;
mod talk;
mod terrain;
mod touch;

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use film::Film;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::GameApp;
use leptoskit_game::Hand;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use talk::Line;
use terrain::Terrain;

pub const STEP: f32 = 1.0 / 60.0;
/// Steps that are not timed, so that memory and caches have settled.
const WARM_UP: usize = 200;
const TIMED: usize = 1800;
/// What share of the picture's height someone takes at most in each level after
/// the finest: a grown person from 2, 6, and 20 m.
const LEVELS: [f32; 3] = [1.0, 1.0 / 3.0, 0.1];
/// How fast a character whose cost is measured walks round, in radians a
/// second.
const CIRCLE: f32 = 0.5;
/// What it looks at, and the left side of what it carries in front of it.
const FAR_AWAY: Vec3 = Vec3::new(0.0, 1.0, 30.0);
const TRAY: Vec3 = Vec3::new(0.2, 1.15, 0.4);

/// What the hands of characters whose cost is measured do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hands {
	Free,
	Busy,
	Full,
	/// Free, with every layer over what they do.
	Layered,
}

/// Options may stand anywhere, and everything else is the command. Motions are
/// read as they come, so the body they fit has to be there first.
fn main() -> Result<(), Box<dyn Error>> {
	let mut arguments = std::env::args().skip(1);
	let model = arguments.next().ok_or("which model? give a .glb")?;
	let mut casts = Vec::new();
	let mut body = read_body(&model)?;
	let mut clips = Arc::clone(&body);
	let (mut motions, mut layers) = (Motions::new(), Vec::new());
	let mut commands = Vec::new();
	let mut credit = String::new();
	let mut says = None;

	while let Some(argument) = arguments.next() {
		match argument.as_str() {
			"--loop" | "--once" | "--layer" => {
				let text = arguments.next().ok_or("which motion?")?;
				let motion = parse_motion(&text)?;
				let once = argument == "--once";
				motions = motions.with(&clips, &if once { motion.once() } else { motion })?;

				if argument == "--layer" {
					layers.extend(motions.names().last().map(str::to_owned));
				}
			}
			"--from" => {
				let file = arguments.next().ok_or("from which file?")?;
				clips = read_body(&file)?;
			}
			"--and" => {
				let other = arguments.next().ok_or("which other model?")?;
				casts.push(Cast::new(body, &clips, motions, layers));
				body = read_body(&other)?;
				clips = Arc::clone(&body);
				(motions, layers) = (Motions::new(), Vec::new());
			}
			"--say" => {
				let voice = arguments.next().ok_or("which recording?")?;
				let letters = arguments.next().ok_or("which letters?")?;
				says = Some(Line::read(&voice, &letters)?);
			}
			"--credit" => credit = arguments.next().ok_or("which credit?")?,
			_ => commands.push(argument),
		}
	}

	casts.push(Cast::new(body, &clips, motions, layers));
	casts[0].line = says;
	let stage = &casts[0];
	let commands: Vec<&str> = commands.iter().map(String::as_str).collect();

	match commands[..] {
		["label", clip, to] => {
			let labels = stage.body.find_contacts(clip)?;

			for label in &labels {
				println!("{:7} {:6.3} to {:6.3}", label.name, label.start, label.end);
			}

			let file = std::fs::read(&model)?;
			std::fs::write(to, Asset::label_clip(&file, clip, &labels)?)?;
		}
		["feet", clip, ref grounds @ ..] => stage.feet(clip, grounds)?,
		["mash", one, other] => stage.mash([one, other]),
		["cost", one, other, ref grounds @ ..] => stage.cost([one, other], grounds)?,
		["crowd", motion] => crowd::time(stage, motion)?,
		["film", name, to] => find_film(name)?.shoot(&casts, &credit, Path::new(to))?,
		_ => return Err(format!("{commands:?} is not a command").into()),
	}

	Ok(())
}

/// Reads a model, and its coarser levels if there are commas between them.
fn read_body(files: &str) -> Result<Arc<Body>, Box<dyn Error>> {
	let mut models = files.split(',').map(read_model);
	let finest = models.next().ok_or("which model?")??;
	let mut body = Body::new(&finest)?;

	for (model, share) in models.zip(LEVELS) {
		body = body.with_level(&model?, share)?;
	}

	Ok(Arc::new(body))
}

/// Reads a file, whose name the names of its cloth may follow.
fn read_model(file: &str) -> Result<Arc<Asset>, Box<dyn Error>> {
	let mut names = file.split('+');
	let file = std::fs::read(names.next().unwrap_or_default())?;
	let model = Asset::from_slice(&file)?.with_surface_normals(names)?;

	Ok(Arc::new(model))
}

/// The film with this name, or `name:person` for a face in it.
fn find_film(text: &str) -> Result<Film, Box<dyn Error>> {
	let (name, person) = text.split_once(':').unwrap_or((text, ""));
	let film = film::named(name).ok_or_else(|| format!("there is no film called `{name}`"))?;

	Ok(if person.is_empty() {
		film
	} else {
		film.close_to(person.parse()?)
	})
}

/// Reads `name=clip:from-to`, or only a name.
fn parse_motion(text: &str) -> Result<Motion, Box<dyn Error>> {
	let Some((name, rest)) = text.split_once('=') else {
		return Ok(Motion::new(text.to_owned()));
	};
	let (clip, range) = rest.rsplit_once(':').ok_or("write name=clip:from-to")?;
	let (from, to) = range.split_once('-').ok_or("write name=clip:from-to")?;

	Ok(Motion::new(name.to_owned())
		.clip(clip.to_owned())
		.between(from.parse()?, to.parse()?))
}

pub struct Cast {
	names: Vec<String>,
	motions: Arc<Motions>,
	/// Those of them that lie over the others.
	layers: Vec<String>,
	pub body: Arc<Body>,
	/// The file that its clips are in, for their labels.
	pub clips: Arc<Asset>,
	/// What it says in a film.
	pub line: Option<Line>,
}

impl Cast {
	fn new(body: Arc<Body>, clips: &Body, motions: Motions, layers: Vec<String>) -> Self {
		Self {
			names: motions.names().map(str::to_owned).collect(),
			motions: Arc::new(motions),
			layers,
			body,
			clips: Arc::clone(clips.model()),
			line: None,
		}
	}

	pub const fn motions(&self) -> &Arc<Motions> {
		&self.motions
	}

	pub fn character(&self) -> Character {
		Character::new(&self.body, &self.motions).playing(self.names[0].clone())
	}

	/// Walks a whole clip over each kind of ground, with the feet left alone
	/// and with them held.
	fn feet(&self, clip: &str, grounds: &[&str]) -> Result<(), Box<dyn Error>> {
		for ground in grounds {
			let terrain =
				Terrain::parse(ground).ok_or_else(|| format!("`{ground}` is no ground"))?;

			for (what, hold) in [("left alone", false), ("held", true)] {
				let tally = soles::walk(&self.body, clip, terrain, hold)?;
				tally.report(&format!("{ground} {what}"));
			}
		}

		Ok(())
	}

	/// Changes motion at random moments and reports the most sudden movement of
	/// any joint in the character's own space.
	fn mash(&self, between: [&str; 2]) {
		for (what, fade) in [("cut", 0.0), ("faded over 0.25 s", 0.25)] {
			let watch = self.change_at_random(between, fade);
			watch.report(&format!("{what}, 50 changes"));
		}

		for name in &self.names {
			self.play_alone(name).report(&format!("{name}, on its own"));
		}
	}

	fn change_at_random(&self, between: [&str; 2], fade: f32) -> Watch {
		let mut dice = Dice(7);
		let mut watch = Watch::default();

		self.run(|step, character| {
			if step == 0 {
				let next = between[watch.presses % 2].to_owned();
				character.play(Cue::new(next).over(fade));
				watch.presses += 1;
			}

			watch.look(&self.body, character, &Transform3d::IDENTITY, step == 0);
			(watch.presses <= 50).then(|| step < (dice.roll() * 40.0) as usize)
		});

		watch
	}

	fn play_alone(&self, name: &str) -> Watch {
		let mut watch = Watch::default();

		self.run(|step, character| {
			if step == 0 {
				character.play(Cue::new(name.to_owned()).over(0.0));
			}

			// The cut to it is not part of the motion.
			if step > 2 {
				watch.look(&self.body, character, &Transform3d::IDENTITY, false);
			}

			(step < 300).then_some(true)
		});

		watch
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

	/// Times a fixed step in which every character plays one of two motions and
	/// some have just changed.
	fn cost(&self, between: [&str; 2], grounds: &[&str]) -> Result<(), Box<dyn Error>> {
		println!(
			"{} bones, {} motions",
			self.body.bone_names().len(),
			self.names.len()
		);

		for ground in grounds {
			let terrain =
				Terrain::parse(ground).ok_or_else(|| format!("`{ground}` is no ground"))?;
			println!("{ground}, {} colliders", terrain.blocks().len());

			let all = [Hands::Free, Hands::Busy, Hands::Full, Hands::Layered];
			let some = &all[..all.len() - usize::from(self.layers.is_empty())];

			for (people, hands) in [1, 24, 100, 200]
				.into_iter()
				.flat_map(|people| some.iter().map(move |hands| (people, *hands)))
			{
				let times = self.time_steps(between, terrain, people, hands);
				let after =
					|share: f32| times[(times.len() as f32 * share) as usize].as_secs_f64() * 1.0e6;
				println!(
					"{people:>3} characters, hands {hands:?}: {:>7.1} µs a step, {:>5.2} µs each; 99th percentile {:.1} µs",
					after(0.5),
					after(0.5) / f64::from(people),
					after(0.99)
				);
			}
		}

		Ok(())
	}

	/// How long each fixed step of a crowd took, the shortest first. Hands that
	/// are busy are on something that goes along with them.
	fn time_steps(
		&self,
		between: [&str; 2],
		terrain: Terrain,
		people: u16,
		hands: Hands,
	) -> Vec<Duration> {
		let mut app = GameApp::new();
		app.add_plugin(CharacterPlugin);
		terrain.build(app.world_mut());

		for index in 0..people {
			let start = f32::from(index) / f32::from(people);
			let cue = Cue::new(between[1].to_owned()).from(start);
			let mut character = Character::new(&self.body, &self.motions).playing(cue);
			character.look_at(FAR_AWAY);

			for layer in self.layers.iter().filter(|_| hands == Hands::Layered) {
				character.set_layer(layer, 1.0, 0.0);
			}

			let person = app.world_mut().spawn((Transform3d::IDENTITY, character));

			for (hand, side) in [(Hand::Left, 1.0), (Hand::Right, -1.0)] {
				let thing =
					(hands == Hands::Full).then(|| app.world_mut().spawn((Transform3d::IDENTITY,)));
				let side = Vec3::new(side, 1.0, 1.0) * TRAY;
				let Some(character) = app.world_mut().get_component_mut::<Character>(person) else {
					continue;
				};

				if let Some(thing) = thing {
					character.hold(hand, Touch::at(thing).grip(0.02));
				} else if hands == Hands::Busy {
					let side = Touch::at(person).offset(side).facing(Vec3::Y);
					character.reach_for(hand, side);
				}
			}
		}

		let mut times = Vec::new();

		for step in 0..WARM_UP + TIMED {
			press(app.world_mut(), between, terrain, step);
			let start = Instant::now();
			app.step_fixed();
			times.push(start.elapsed());
		}

		times.drain(..WARM_UP);
		times.sort_unstable();

		times
	}
}

/// Moves everyone where their motion takes them, in a circle so that they stay
/// on the ground, and has each change motion once in a while.
fn press(world: &mut World, [one, other]: [&str; 2], terrain: Terrain, step: usize) {
	let mut index = 0;

	world.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
		if (step + index * 7).is_multiple_of(70) {
			let next = if character.motion() == Some(one) {
				other
			} else {
				one
			};

			character.play(next.to_owned());
		}

		let mut stride = character.stride(STEP);
		stride.turn += CIRCLE * STEP;
		*place = stride.from_place(place);
		place.translation.y = terrain.height(place.translation);
		index += 1;
	});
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
	/// How far a foot slid while it stood, in metres.
	slid: f32,
}

impl Watch {
	/// Compares where every joint is with where it was a step ago, and with
	/// where it would be had it gone straight on. `changing` marks the step
	/// after which a new motion shows.
	fn look(&mut self, body: &Body, character: &Character, place: &Transform3d, changing: bool) {
		let next: Vec<Vec3> = body
			.bone_names()
			.filter_map(|name| character.bone(name))
			.map(|bone| place.translation + place.rotation * (bone.translation * place.scale))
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
		let feet = character.feet().unwrap_or_default();
		self.slid = feet
			.map(|foot| foot.slide)
			.into_iter()
			.fold(self.slid, f32::max);
	}

	fn report(&self, what: &str) {
		println!(
			"{what}: a joint moved at most {:.1} mm in a step ({}) and swerved {:.1} mm ({}), {:.1} mm as a change began; a foot that stood slid {:.1} mm",
			self.moved.0 * 1000.0,
			self.moved.1,
			self.swerved.0 * 1000.0,
			self.swerved.1,
			self.at_changes * 1000.0,
			self.slid * 1000.0,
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
