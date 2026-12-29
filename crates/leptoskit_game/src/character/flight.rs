//! A foot's way through the air, from the ground it leaves to where it lands.

use glam::Vec3;

use super::ground::Spot;
use super::sole::Sole;
use super::stand::Stand;
use super::stand::between;
use super::stand::level;
use super::stand::share_in;
use super::stand::smooth;
use super::tread::Tread;

/// The share of the way by which a foot is as high as the step it goes up to.
const UP_BY: f32 = 0.5;
/// The share after which it goes down to a lower one.
const DOWN_FROM: f32 = 0.35;
/// The share by which a foot in the air asks nothing of the hips any more, and
/// the share from which it does again.
const LEAVES_BY: f32 = 0.35;
const LANDS_FROM: f32 = 0.6;
/// The fastest the ground under a foot rises or falls, in legs a second. More
/// is an edge the foot had not seen coming.
const FASTEST: f32 = 1.9;
/// Seconds in which a foot rises over something in its way.
const CLEAR: f32 = 0.03;
/// How far a sole that is under the ground comes up at once, in legs.
const LIFT_OUT: f32 = 0.04;
/// Shorter ways than this have no direction.
const NO_WAY: f32 = 0.05;

/// How far a foot is on its way.
#[derive(Clone, Copy, Debug)]
pub(super) struct Flight {
	/// The ground it left.
	left: Spot,
	/// How much of the time to the next one is over, from 0 to 1.
	progress: f32,
	/// The ground it is over, were its way a slope.
	ground: Spot,
	/// How much higher it goes to get over something.
	clearance: f32,
}

impl Default for Flight {
	fn default() -> Self {
		Self::from(Spot::level(Vec3::ZERO))
	}
}

impl From<Spot> for Flight {
	fn from(ground: Spot) -> Self {
		Self {
			left: ground,
			progress: 0.0,
			ground,
			clearance: 0.0,
		}
	}
}

impl Flight {
	/// The height of the ground the foot is over.
	pub const fn level(&self) -> f32 {
		self.ground.at.y
	}

	/// How much the hips have to come down for the foot, from 0 to 1: less and
	/// less as it leaves, and all it takes as it lands.
	pub fn weight(&self) -> f32 {
		let leaves = 1.0 - smooth(self.progress / LEAVES_BY);
		let lands = smooth((self.progress - LANDS_FROM) / (1.0 - LANDS_FROM));

		leaves.max(lands)
	}

	/// Gets a step nearer to `landing`, which is `after` seconds away. The
	/// motion has the foot like `plain`, over the ground `here`, and soon over
	/// the ground `ahead`. Where the foot is then.
	pub fn go(
		&mut self,
		tread: &Tread,
		sole: &Sole,
		plain: &Stand,
		landing: (Spot, f32),
		[here, ahead]: [Spot; 2],
	) -> Stand {
		let (landing, after) = landing;
		let passed = tread.passed.abs();
		self.progress += (1.0 - self.progress) * passed / (after + passed).max(tread.seconds);

		let most = FASTEST * tread.leg_length() * tread.seconds;
		let ground = self.under(&landing, plain.ankle);
		let in_the_way = (here.at.y.max(ahead.at.y) - ground.at.y).max(0.0);
		let rise = (in_the_way - self.clearance) * share_in(CLEAR, tread.seconds);
		self.clearance += rise.clamp(-most, most);

		// The level the foot was over a step ago, had it moved along here.
		let before = self.ground.height(ground.at);
		let rise = (ground.at.y - before).clamp(-most, most);
		self.ground = Spot {
			at: ground.at.with_y(before + rise),
			..ground
		};

		let mut stand = plain.laid_on(&self.ground, tread, sole);
		stand.ankle.y += self.clearance;
		let depth = stand.depth(&here, sole, tread.size());
		stand.ankle.y += depth.clamp(0.0, LIFT_OUT * tread.leg_length());

		stand
	}

	/// The ground under `at` on the way to `landing`. A slope is followed
	/// evenly, and a step taken early on the way up and late on the way down.
	fn under(&self, landing: &Spot, at: Vec3) -> Spot {
		let way = level(landing.at - self.left.at);
		let far = way.length();
		let gone = if far > NO_WAY {
			(level(at - self.left.at).dot(way) / (far * far)).clamp(0.0, 1.0)
		} else {
			self.progress
		};

		let rise = landing.at.y - self.left.at.y;
		let ahead = way / far.max(NO_WAY);
		let grade = f32::midpoint(self.left.grade(ahead), landing.grade(ahead));
		let slope = (grade * far).clamp(rise.min(0.0), rise.max(0.0));
		let step = rise - slope;
		let climbed = if step > 0.0 {
			smooth(self.progress / UP_BY)
		} else {
			smooth((self.progress - DOWN_FROM) / (1.0 - DOWN_FROM))
		};

		let normal = between(self.left.normal, landing.normal, smooth(self.progress));
		let height = self.left.at.y + gone * slope + climbed * step;
		let on_the_line = Spot {
			at: (self.left.at + way * gone).with_y(height),
			normal: normal.normalize_or(Vec3::Y),
		};

		// A foot swings around the other one, so it leaves the straight line.
		on_the_line.at(at)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn spot(z: f32, height: f32, grade: f32) -> Spot {
		Spot {
			at: Vec3::new(0.0, height, z),
			normal: Vec3::new(0.0, 1.0, -grade).normalize(),
		}
	}

	/// The ground under a foot after so much of its way from the origin.
	fn under(landing: &Spot, progress: f32, at: Vec3) -> f32 {
		let flight = Flight {
			progress,
			..Flight::from(spot(0.0, 0.0, landing.grade(Vec3::Z)))
		};

		flight.under(landing, at).at.y
	}

	#[test]
	fn a_slope_is_followed_wherever_the_foot_is() {
		let landing = spot(0.8, 0.2, 0.25);

		for progress in [0.0, 0.3, 1.0] {
			for at in [Vec3::ZERO, Vec3::new(0.3, 9.0, 0.5), Vec3::Z * 0.9] {
				let height = under(&landing, progress, at);
				assert!((height - at.z * 0.25).abs() < 1.0e-5, "{progress} {at}");
			}
		}
	}

	#[test]
	fn a_step_is_taken_early_up_and_late_down() {
		let half_way = Vec3::Z * 0.4;
		let up = under(&spot(0.8, 0.2, 0.0), UP_BY, half_way);
		assert!((up - 0.2).abs() < 1.0e-5, "{up}");
		let down = under(&spot(0.8, -0.2, 0.0), DOWN_FROM, half_way);
		assert!(down.abs() < 1.0e-5, "{down}");
		let landed = under(&spot(0.8, -0.2, 0.0), 1.0, Vec3::Z * 0.8);
		assert!((landed + 0.2).abs() < 1.0e-5, "{landed}");
	}

	#[test]
	fn the_hips_come_down_for_a_foot_at_both_ends_of_its_way() {
		let weight = |progress| {
			Flight {
				progress,
				..Flight::default()
			}
			.weight()
		};
		assert!((weight(0.0) - 1.0).abs() < 1.0e-6);
		assert!(weight(LEAVES_BY / 2.0) > 0.4);
		assert!(weight(0.5).abs() < 1.0e-6);
		assert!((weight(1.0) - 1.0).abs() < 1.0e-6);
	}
}
