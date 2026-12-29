//! When each foot of a motion is on the ground, and where it comes down.

use glam::Vec2;
use leptoskit_3d::ClipLabel;

/// Contacts closer together than this are one, in seconds: the foot rolls
/// from its heel to its ball without leaving the ground.
const SAME_STEP: f32 = 0.05;

/// Which parts of a foot are on the ground.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Contact {
	pub heel: bool,
	pub ball: bool,
}

impl Contact {
	pub const FLAT: Self = Self {
		heel: true,
		ball: true,
	};

	pub const fn any(self) -> bool {
		self.heel || self.ball
	}

	pub const fn flat(self) -> bool {
		self.heel && self.ball
	}
}

/// A stretch of a motion, in its own seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spell {
	start: f32,
	end: f32,
}

/// Where a foot comes down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Landing {
	/// The motion's own seconds until then.
	pub after: f32,
	/// The ball of the foot from where the body is then, in leg lengths: `x`
	/// across and `y` ahead.
	pub spot: Vec2,
}

/// The contacts of one foot through a motion.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Steps {
	heel: Vec<Spell>,
	ball: Vec<Spell>,
	/// When the foot comes down, and where.
	landings: Vec<(f32, Vec2)>,
	/// How long the motion is, when it loops.
	cycle: Option<f32>,
}

impl Steps {
	/// Cuts the contacts of the parts called `heel` and `ball` out of a clip's
	/// labels, from `start` to `end`. `spot` tells where the ball of the foot
	/// is at a time in the motion.
	pub fn cut(
		labels: &[ClipLabel],
		[heel, ball]: [&str; 2],
		(start, end): (f32, f32),
		looped: bool,
		spot: impl Fn(f32) -> Vec2,
	) -> Self {
		let cut = |name: &str| -> Vec<Spell> {
			let named = labels.iter().filter(|label| label.name == name);
			named
				.map(|label| Spell {
					start: label.start.max(start) - start,
					end: label.end.min(end) - start,
				})
				.filter(|spell| spell.end > spell.start)
				.collect()
		};
		let (heel, ball) = (cut(heel), cut(ball));
		let mut both: Vec<Spell> = heel.iter().chain(&ball).copied().collect();
		both.sort_by(|a, b| a.start.total_cmp(&b.start));

		let length = end - start;
		// A loop that ends on the ground goes on standing where it starts.
		let mut on_ground = if looped {
			both.iter().map(|spell| spell.end).fold(0.0, f32::max) - length
		} else {
			0.0
		};

		let mut landings = Vec::new();

		for spell in both {
			if spell.start > on_ground + SAME_STEP || (looped && on_ground < -SAME_STEP) {
				landings.push((spell.start, spot(spell.start)));
			}

			on_ground = on_ground.max(spell.end);
		}

		Self {
			heel,
			ball,
			landings,
			cycle: looped.then_some(length),
		}
	}

	/// What is on the ground at `time`.
	pub fn at(&self, time: f32) -> Contact {
		let on = |spells: &[Spell]| {
			spells
				.iter()
				.any(|spell| (spell.start..=spell.end).contains(&time))
		};

		Contact {
			heel: on(&self.heel),
			ball: on(&self.ball),
		}
	}

	/// The next time the foot comes down after `time`.
	pub fn next(&self, time: f32) -> Option<Landing> {
		let landings = self.landings.iter().map(|(start, spot)| Landing {
			after: self
				.cycle
				.map_or(start - time, |cycle| (start - time).rem_euclid(cycle)),
			spot: *spot,
		});

		landings
			.filter(|landing| landing.after >= 0.0)
			.min_by(|a, b| a.after.total_cmp(&b.after))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn label(name: &str, start: f32, end: f32) -> ClipLabel {
		ClipLabel {
			name: name.to_owned(),
			start,
			end,
		}
	}

	fn cut(labels: &[ClipLabel], range: (f32, f32), looped: bool) -> Steps {
		Steps::cut(labels, ["heel", "ball"], range, looped, |time| {
			Vec2::splat(time)
		})
	}

	#[test]
	fn a_foot_that_rolls_comes_down_once() {
		let labels = [
			label("heel", 1.2, 1.6),
			label("ball", 1.62, 1.8),
			label("heel", 2.4, 2.6),
			label("other", 1.0, 3.0),
		];
		let steps = cut(&labels, (1.0, 3.0), false);
		let on = |time| (steps.at(time).heel, steps.at(time).ball);
		assert_eq!(on(0.1), (false, false));
		assert_eq!(on(0.3), (true, false));
		assert_eq!(on(0.7), (false, true));
		assert!(!steps.at(0.61).any(), "a gap is a gap");

		let next = |time| steps.next(time).map(|landing| landing.spot.x);
		assert!((next(0.0).unwrap() - 0.2).abs() < 1.0e-5);
		assert!((next(0.3).unwrap() - 1.4).abs() < 1.0e-5, "not at 0.62");
		assert_eq!(next(1.5), None, "it does not loop");
	}

	#[test]
	fn a_loop_goes_on_standing_over_its_seam() {
		let labels = [label("heel", 0.0, 0.3), label("heel", 0.7, 1.0)];
		let steps = cut(&labels, (0.0, 1.0), true);
		let landing = steps.next(0.8).unwrap();
		assert!((landing.after - 0.9).abs() < 1.0e-5, "{landing:?}");
		let landing = steps.next(0.5).unwrap();
		assert!((landing.after - 0.2).abs() < 1.0e-5, "{landing:?}");

		// Standing all the way through, it never comes down.
		let steps = cut(&[label("heel", -1.0, 5.0)], (0.0, 1.0), true);
		assert!(steps.at(0.5).any());
		assert_eq!(steps.next(0.5), None);

		// In the air at the seam, it does right after it.
		let steps = cut(&[label("heel", 0.0, 0.6)], (0.0, 1.0), true);
		let landing = steps.next(0.8).unwrap();
		assert!((landing.after - 0.2).abs() < 1.0e-5, "{landing:?}");
	}
}
