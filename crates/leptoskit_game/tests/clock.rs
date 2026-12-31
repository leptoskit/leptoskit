//! A game counts time in its own fixed steps. Two that are at the same step look
//! the same, whenever each of them was started, from which step, and how much of
//! the way there was drawn. The figure is made in code; see `support/figure.rs`.
#![cfg(not(target_arch = "wasm32"))]

#[path = "support/figure.rs"]
mod figure;

use std::sync::Arc;

use glam::Vec3;
use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_game::Animation3d;
use leptoskit_game::Body;
use leptoskit_game::Camera3d;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::Entity;
use leptoskit_game::GameApp;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Mesh3d;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Render3dSettings;
use leptoskit_game::Stage;
use leptoskit_game::Time;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::leptoskit_3d::Asset;
use leptoskit_game::leptoskit_3d::Play;
use leptoskit_game::leptoskit_3d::ProceduralMaterial;
use leptoskit_game::leptoskit_3d::Sky;
use leptoskit_game::leptoskit_3d::water::Water;
use leptoskit_game::propagate_transforms;

/// The step that one of two games starts at, ten minutes in. The other starts at
/// the first.
const LATER: u64 = 36_000;
/// Steps after which nothing is left of how somebody came into the game: their
/// eyes and their head are after the moth as if they had always been.
const SETTLES: u64 = 600;
const PICTURE: (u32, u32) = (320, 180);

/// What goes round, for somebody to look at.
struct Moth;

/// Two people on the bank of a creek. One of them waves, and the other looks at a
/// moth.
struct Bank {
	app: GameApp,
	people: [Entity; 2],
}

/// Where the moth is after so many steps.
fn flight(tick: u64) -> Vec3 {
	let turn = tick as f32 / 60.0;
	Vec3::new(turn.sin() * 1.2, 1.7 + (turn * 0.7).sin() * 0.3, 1.5)
}

fn fly(world: &mut World) {
	let tick = world.get::<Time>().map_or(0, |time| time.fixed_ticks);
	world.for_each::<(&mut Transform3d, &Moth)>(|(place, _)| place.translation = flight(tick));
}

impl Bank {
	/// The game as it is at step `tick`.
	fn at(tick: u64) -> Self {
		let mut app = GameApp::new().starting_at(tick);
		app.add_plugin(CharacterPlugin)
			.add_fn(Stage::FixedUpdate, "moth", fly);
		let model = figure::figure(1.0);
		let body = Arc::new(Body::new(&model).unwrap());
		let motions = ["stand", "wave", "walk", "dance"].into_iter();
		let motions = motions.fold(Motions::new(), |motions, name| {
			motions.with(&body, &Motion::new(name)).unwrap()
		});
		let person = Character::new(&body, &Arc::new(motions));
		let world = app.world_mut();
		let pebble = Asset::sphere(0.05, 8, 6, ProceduralMaterial::new());
		let moth = world.spawn((
			Transform3d::from_translation(flight(tick)),
			Mesh3d::new(Arc::new(pebble)),
			Moth,
		));
		let people = [-0.5, 0.5].map(|aside| {
			let looks = aside > 0.0;
			let motion = if looks { "stand" } else { "wave" };
			let cue = Cue::new(motion).speed(0.9).by_clock();
			let mut person = person.clone().playing(cue);

			if looks {
				person.look_at(moth);
			}

			world.spawn((
				Transform3d::from_xyz(aside, 0.0, 0.0),
				Mesh3d::new(Arc::clone(&model)),
				person,
			))
		});

		Self { app, people }
	}

	fn steps(&mut self, count: u64) {
		(0..count).for_each(|_| self.app.step_fixed());
	}

	/// Every bone of everybody, and how far the lids of their left eye are shut.
	fn poses(&self) -> Vec<(Vec<Transform3d>, f32)> {
		let people = self.people.iter();
		let people = people.map(|who| self.app.world().get_component::<Character>(*who).unwrap());

		people
			.map(|person| {
				let bones = person.body().bone_names();
				(
					bones.map(|bone| person.bone(bone).unwrap()).collect(),
					person.face("eyeBlinkLeft").unwrap(),
				)
			})
			.collect()
	}
}

#[test]
fn people_do_the_same_at_the_same_step_of_the_game() {
	let mut games = [Bank::at(0), Bank::at(LATER)];
	games[0].steps(LATER + SETTLES);
	games[1].steps(SETTLES);
	let mut blinks = 0;

	for step in 0..1200 {
		let [one, other] = games.each_ref().map(Bank::poses);
		blinks += usize::from(one.iter().any(|(_, shut)| *shut > 0.9));

		for (person, (one, other)) in one.iter().zip(&other).enumerate() {
			let apart = one.0.iter().zip(&other.0);
			let apart = apart.map(|(one, other)| one.translation.distance(other.translation));
			let apart = apart.fold(0.0, f32::max);
			assert!(
				apart < 1.0e-5 && (one.1 - other.1).abs() < 1.0e-5,
				"person {person}, {step} steps on: {} mm, lids {} and {}",
				apart * 1000.0,
				one.1,
				other.1
			);
		}

		for game in &mut games {
			game.steps(1);
		}
	}

	assert!(blinks > 10, "{blinks}");
}

/// A bank with a creek in the sun, and somebody whose clip plays by itself.
struct View {
	bank: Bank,
	dancer: Entity,
	renderer: GameRenderer3d,
}

impl View {
	/// `None` where there is no GPU.
	fn at(tick: u64) -> Option<Self> {
		if GpuHub::global().device(None).is_err() {
			eprintln!("skipping: no GPU");

			return None;
		}

		let mut bank = Bank::at(tick);
		let world = bank.app.world_mut();
		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.sky = Some(Sky::default());
		settings.shadows.enabled = true;
		settings.post_process.hdr = true;
		world.insert(Water::default());
		// `dance` takes a second. It has gone on since the first step, and a game
		// that starts later says how far it is by then.
		let step = f64::from(world.get::<Time>().unwrap().fixed_dt);
		let phase = (tick as f64 * step).fract() as f32;
		let dancer = world.spawn((
			Transform3d::from_xyz(1.6, 0.0, 0.0),
			Mesh3d::new(figure::figure(1.0)),
			Animation3d(Play::new("dance").phase(phase)),
		));
		world.spawn((
			Transform3d::from_xyz(0.4, 1.6, 4.0).looking_at(Vec3::Y * 0.8, Vec3::Y),
			Camera3d::default(),
		));

		Some(Self {
			bank,
			dancer,
			renderer: GameRenderer3d::new().unwrap(),
		})
	}

	fn dance(&mut self, play: Play) {
		let world = self.bank.app.world_mut();
		*world.get_component_mut::<Animation3d>(self.dancer).unwrap() = Animation3d(play);
	}

	fn picture(&mut self) -> Vec<u8> {
		let world = self.bank.app.world_mut();
		propagate_transforms(world);
		let (width, height) = PICTURE;
		self.renderer
			.render_frame(world, None, width, height)
			.unwrap()
	}
}

/// How many pixels are not the same, and the most that any is off.
fn apart(one: &[u8], other: &[u8]) -> (usize, u8) {
	let off = one.chunks(4).zip(other.chunks(4));
	let off = off.map(|(one, other)| {
		let off = one.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
		off.max().unwrap_or_default()
	});

	off.fold((0, 0), |(count, most), off| {
		(count + usize::from(off > 0), most.max(off))
	})
}

#[test]
fn a_game_that_starts_in_the_middle_shows_the_same_pictures() {
	let (Some(mut whole), Some(mut part)) = (View::at(0), View::at(LATER)) else {
		return;
	};
	whole.bank.steps(LATER + SETTLES);
	part.bank.steps(SETTLES);

	for step in 0..60 {
		let [one, other] = [&mut whole, &mut part].map(View::picture);
		assert_eq!(apart(&one, &other), (0, 0), "{step} steps on");
		whole.bank.steps(1);
		part.bank.steps(1);
	}
}

#[test]
fn what_nobody_draws_goes_on_all_the_same() {
	let (Some(mut always), Some(mut seldom)) = (View::at(0), View::at(0)) else {
		return;
	};

	for step in 1..=240 {
		always.bank.steps(1);
		seldom.bank.steps(1);
		let one = always.picture();

		// Half way to a picture of the other, and over before the next.
		if step == 100 {
			for view in [&mut always, &mut seldom] {
				view.dance(Play::new("wave").speed(0.7).phase(0.2).fade(0.5));
			}
		}

		if step % 40 == 0 {
			assert_eq!(apart(&one, &seldom.picture()), (0, 0), "after {step} steps");
		}
	}
}

#[test]
fn a_moment_can_be_drawn_again() {
	let Some(mut view) = View::at(0) else {
		return;
	};
	view.bank.steps(90);
	let first = view.picture();
	assert_eq!(apart(&first, &view.picture()), (0, 0));

	// A game that pauses may give up what it had of the next step.
	view.bank.app.update(0.01);
	view.picture();
	let world = view.bank.app.world_mut();
	let time = world.get_mut::<Time>().unwrap();
	(time.time_scale, time.accumulator) = (0.0, 0.0);
	let paused = view.picture();

	for _ in 0..3 {
		view.bank.app.update(1.0 / 60.0);
		assert_eq!(apart(&paused, &view.picture()), (0, 0));
	}

	let world = view.bank.app.world_mut();
	world.get_mut::<Time>().unwrap().time_scale = 1.0;
	view.bank.steps(1);
	assert_ne!(apart(&paused, &view.picture()), (0, 0));
}

#[test]
fn a_creek_that_comes_later_has_the_same_waves() {
	let (Some(mut always), Some(mut later)) = (View::at(0), View::at(0)) else {
		return;
	};

	for step in 1..=120 {
		let world = later.bank.app.world_mut();

		match step {
			20 => {
				world.remove_resource::<Water>();
			}
			70 => world.insert(Water::default()),
			_ => {}
		}

		let [one, other] = [&mut always, &mut later].map(|view| {
			view.bank.steps(1);
			view.picture()
		});
		let is_dry = (20..70).contains(&step);
		assert_eq!(apart(&one, &other) != (0, 0), is_dry, "{step} steps on");
	}
}

#[test]
fn the_clock_starts_where_it_is_told_to_at_any_rate() {
	let slow = || GameApp::new().starting_at(100).with_fixed_hz(50);
	let same = GameApp::new().with_fixed_hz(50).starting_at(100);

	for mut app in [slow(), same] {
		let mut other = slow();
		app.step_fixed();
		other.step_fixed();
		let world = app.world();
		let time = world.get::<Time>().unwrap();
		assert_eq!(Some(time), other.world().get::<Time>());
		assert_eq!((time.fixed_ticks, world.tick()), (101, 101));
		assert!((time.elapsed - 2.02).abs() < 1.0e-6, "{}", time.elapsed);
	}
}

#[test]
fn another_model_of_somebody_goes_on_in_the_same_clip() {
	let (Some(mut same), Some(mut other)) = (View::at(0), View::at(0)) else {
		return;
	};

	for step in 0..90 {
		if step == 40 {
			let world = other.bank.app.world_mut();
			let mesh = world.get_component_mut::<Mesh3d>(other.dancer).unwrap();
			*mesh = Mesh3d::new(figure::figure(1.0));
		}

		let [one, other] = [&mut same, &mut other].map(|view| {
			view.bank.steps(1);
			view.picture()
		});
		assert_eq!(apart(&one, &other), (0, 0), "{step} steps on");
	}
}

/// How far the bones of the first of them moved in each of so many steps.
fn moved(bank: &mut Bank, steps: usize) -> Vec<f32> {
	let mut before = bank.poses().swap_remove(0).0;

	(0..steps)
		.map(|_| {
			bank.steps(1);
			let after = bank.poses().swap_remove(0).0;
			let moved = before.iter().zip(&after);
			let moved = moved.map(|(from, to)| from.translation.distance(to.translation));
			let most = moved.fold(0.0, f32::max);
			before = after;
			most
		})
		.collect()
}

#[test]
fn a_loop_that_goes_by_the_clock_is_where_the_clock_has_it() {
	let mut bank = Bank::at(90);
	let who = bank.people[0];
	let phase = |bank: &mut Bank, cue: Cue| {
		let world = bank.app.world_mut();
		world.get_component_mut::<Character>(who).unwrap().play(cue);
		bank.steps(1);
		let world = bank.app.world();
		world.get_component::<Character>(who).unwrap().phase()
	};
	let time = |bank: &Bank| {
		let time = bank.app.world().get::<Time>().unwrap();
		time.fixed_ticks as f32 * time.fixed_dt
	};
	let assert_near = |at: f32, expected: f32| {
		let away = (at - expected).rem_euclid(1.0);
		assert!(away.min(1.0 - away) < 1.0e-4, "{at} for {expected}");
	};
	// The clip takes a second.
	let wave = Cue::new("wave").by_clock();
	let at = phase(&mut bank, wave.clone().speed(0.9));
	assert_near(at, time(&bank) * 0.9);
	let at = phase(&mut bank, wave.clone().from(0.25));
	assert_near(at, time(&bank) + 0.25);
	let at = phase(&mut bank, wave.clone().speed(-0.5));
	assert_near(at, time(&bank) * -0.5);

	// Without it, a loop goes on from where it is, at any speed.
	let at = phase(&mut bank, wave.clone());
	let then = phase(&mut bank, Cue::new("wave").speed(2.0));
	assert_near(then, at + 2.0 / 60.0);

	// Somebody who walks goes by their steps, and starts with the first.
	let at = phase(&mut bank, Cue::new("walk").by_clock());
	assert!(at < 0.01, "{at}");
}

#[test]
fn a_loop_that_goes_by_the_clock_does_not_jump_to_another_speed() {
	let dance = |speed: f32| Cue::new("dance").speed(speed).over(0.5).by_clock();
	let mut banks = [(); 2].map(|()| Bank::at(LATER + 40));
	let who = banks[0].people[0];
	let play = |bank: &mut Bank, cue: Cue| {
		let world = bank.app.world_mut();
		world.get_component_mut::<Character>(who).unwrap().play(cue);
	};

	for bank in &mut banks {
		play(bank, dance(0.9));
		bank.steps(60);
	}

	let [bank, other] = &mut banks;
	let most = |moved: Vec<f32>| moved.into_iter().fold(0.0, f32::max);
	let dances = most(moved(bank, 60));
	other.steps(60);
	// At this speed it is two minutes and half a turn further into the clip.
	let faster = dance(1.1);
	play(bank, faster.clone());
	let changes = most(moved(bank, 40));
	assert!(
		changes < dances * 3.0,
		"{changes} m in a step, and {dances}"
	);

	// Asking for the same again on every step changes nothing.
	for step in 0..80 {
		play(other, faster.clone());
		other.steps(1);

		if step == 39 {
			assert_eq!(other.poses(), bank.poses());
		}
	}

	bank.steps(40);
	assert_eq!(other.poses(), bank.poses());
}
