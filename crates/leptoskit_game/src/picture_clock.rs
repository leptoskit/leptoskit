//! What is only worked out for a picture goes by the game's clock as well: how
//! far the clips of [`Animation3d`] are, and where the waves are.
//!
//! A game does not draw every step it makes. It draws none on the way to a
//! moment, and the same one again and again while it is paused. So what a
//! picture shows depends on the step it shows alone, and never on how many
//! pictures there were before it.

use leptoskit_3d::Play;

use crate::ecs::Entity;
use crate::ecs::Time;
use crate::ecs::With;
use crate::ecs::hash::FastMap;
use crate::ecs::history::Seen;
use crate::ecs::history::for_each_new;
use crate::render3d::Animation3d;
use crate::render3d::Mesh3d;
use crate::scene_sync::SceneSync;
use crate::world::World;
use crate::world::WorldId;

/// Looks at the game's clock now and then, and at first when it began.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Follower {
	/// What the clock showed, in seconds.
	at: f64,
}

impl Follower {
	/// How long ago the last look was, in seconds.
	///
	/// A game that pauses may drop what it had of its next step. That is no time
	/// at all, and is not made up for later. One that sets its clock back goes on
	/// from there.
	pub(crate) fn look(&mut self, time: &Time) -> f64 {
		let passed = time.now() - self.at;

		if passed < 0.0 && -passed <= f64::from(time.fixed_dt) {
			return 0.0;
		}

		self.at = time.now();
		passed.max(0.0)
	}
}

/// How much of a game's time one renderer has shown. With its first picture, that
/// is all there was.
#[derive(Debug, Default)]
pub(crate) struct PictureClock {
	follower: Follower,
	/// What it has seen of which world.
	seen: Option<(WorldId, Seen)>,
}

impl PictureClock {
	/// Goes on to the picture of `world` as it is now, for which `sync` has
	/// brought `scene` up to date. Returns the seconds since the last picture,
	/// for the scene to [catch up](leptoskit_3d::World::catch_up) with.
	pub(crate) fn go_on(
		&mut self,
		world: &mut World,
		sync: &SceneSync,
		scene: &mut leptoskit_3d::World,
	) -> f64 {
		let time = world.get::<Time>().copied().unwrap_or_default();
		let passed = self.follower.look(&time);
		let now = self.follower.at;
		ClipStarts::note(world, time.now());

		let seen = self.seen.filter(|(id, _)| *id == world.id());
		let seen = seen.map(|(_, seen)| seen);
		self.seen = Some((world.id(), Seen::all(world)));

		if let Some(starts) = world.get::<ClipStarts>() {
			let mut tell = |entity| {
				let node = sync.model_node(entity);

				if let (Some(node), Some((_, start))) = (node, starts.clips.get(&entity)) {
					scene.backdate(node, now - start);
				}
			};
			for_each_new::<Animation3d, With<Mesh3d>>(world, seen, |entity, _| tell(entity));
			// Another model has another node, whose clip starts anew.
			for_each_new::<Mesh3d, With<Animation3d>>(world, seen, |entity, _| tell(entity));
		}

		passed
	}
}

/// When the clip of each [`Animation3d`] began, by the game's clock. A resource
/// of a world that has one.
#[derive(Debug, Default)]
pub(crate) struct ClipStarts {
	clips: FastMap<Entity, (Play, f64)>,
	seen: Option<Seen>,
}

impl ClipStarts {
	/// Has every clip that was asked for since the last call begin at `start`, in
	/// seconds.
	pub(crate) fn note(world: &mut World, start: f64) {
		let mut starts = world
			.get_mut::<Self>()
			.map(std::mem::take)
			.unwrap_or_default();
		let losses = starts.seen.and_then(|seen| seen.losses(world));

		match losses {
			Some(lost) => {
				for entity in lost {
					if !world.has_component::<Animation3d>(*entity) {
						starts.clips.remove(entity);
					}
				}
			}
			// Too many were lost to say which.
			None => starts
				.clips
				.retain(|entity, _| world.has_component::<Animation3d>(*entity)),
		}

		let seen = losses.and(starts.seen);
		for_each_new::<Animation3d, ()>(world, seen, |entity, Animation3d(play)| {
			let known = starts.clips.get(&entity);

			if known.is_none_or(|(known, _)| known != play) {
				starts.clips.insert(entity, (play.clone(), start));
			}
		});
		starts.seen = Some(Seen::all(world));
		world.insert(starts);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;

	fn time(ticks: u64, accumulator: f32) -> Time {
		Time {
			fixed_ticks: ticks,
			accumulator,
			..Time::with_fixed_hz(50)
		}
	}

	#[test]
	fn a_follower_makes_up_for_what_it_missed_and_for_nothing_else() {
		let mut follower = Follower::default();
		let mut look = |ticks, accumulator| {
			let passed = follower.look(&time(ticks, accumulator));
			(passed * 1.0e4).round() / 10.0
		};
		// In thousandths of a second. A step takes 20.
		assert_eq!(look(1000, 0.0), 20_000.0);
		assert_eq!(look(1000, 0.0), 0.0);
		assert_eq!(look(1002, 0.015), 55.0);
		// The game pauses, and drops what it had of the next step.
		assert_eq!(look(1002, 0.0), 0.0);
		assert_eq!(look(1002, 0.01), 0.0);
		assert_eq!(look(1003, 0.0), 5.0);
		// It sets the clock back.
		assert_eq!(look(500, 0.0), 0.0);
		assert_eq!(look(501, 0.0), 20.0);
	}

	/// When each clip that is known began, in steps.
	fn starts(app: &GameApp) -> Vec<(String, f64)> {
		let starts = app.world().get::<ClipStarts>().unwrap();
		let mut starts: Vec<_> = starts
			.clips
			.values()
			.map(|(play, start)| (play.clip.clone(), (start * 60.0).round()))
			.collect();
		starts.sort_by(|one, other| one.0.cmp(&other.0));
		starts
	}

	#[test]
	fn a_clip_begins_with_the_step_that_asks_for_it() {
		let clip = |name: &str| (Animation3d(Play::new(name)),);
		let mut app = GameApp::new().starting_at(10);
		let door = app.world_mut().spawn(clip("a"));
		app.add_fn(Stage::FixedUpdate, "mill", |world| {
			if world.tick() == 13 {
				world.spawn((Animation3d(Play::new("b")),));
			}
		});
		(0..6).for_each(|_| app.step_fixed());
		let mill = ("b".to_owned(), 13.0);
		assert_eq!(starts(&app), [("a".to_owned(), 10.0), mill.clone()]);

		// The same once more is the same one.
		app.world_mut().insert_component(door, clip("a").0);
		app.step_fixed();
		assert_eq!(starts(&app), [("a".to_owned(), 10.0), mill.clone()]);
		app.world_mut().insert_component(door, clip("c").0);
		app.step_fixed();
		assert_eq!(starts(&app), [mill.clone(), ("c".to_owned(), 17.0)]);

		// Nothing is left of what has none.
		app.world_mut().remove_component::<Animation3d>(door);
		app.step_fixed();
		assert_eq!(starts(&app), [mill]);
	}

	#[test]
	fn nothing_is_left_of_clips_when_too_many_are_lost_to_say_which() {
		let mut app = GameApp::new();
		let world = app.world_mut();
		let crowd: Vec<_> = (0..5000)
			.map(|_| world.spawn((Animation3d(Play::new("a")),)))
			.collect();
		world.spawn((Animation3d(Play::new("b")),));
		app.step_fixed();
		assert_eq!(starts(&app).len(), 5001);
		let world = app.world_mut();

		for entity in crowd {
			world.despawn(entity);
		}

		app.step_fixed();
		assert_eq!(starts(&app), [("b".to_owned(), 0.0)]);
	}
}
