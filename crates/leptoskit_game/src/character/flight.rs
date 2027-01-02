//! A foot's way through the air, from the ground it leaves to where it lands.

use glam::Vec3;

use super::ground::Obstacle;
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
/// Air gap kept between the lowest part of a swinging sole and an obstacle's
/// top, in leg lengths.
const CLEAR_MARGIN: f32 = 0.03;
/// Toe tip reach ahead of the ball joint, in leg lengths.
const TOE_TIP: f32 = 0.08;
/// Minimum horizontal reach ahead of and behind the ankle, in leg lengths.
const FOOT_PADDING: (f32, f32) = (0.22, 0.10);
/// Minimum stride share over which obstacle clearance ramps smoothly up or down.
const MIN_RAMP: f32 = 0.08;
/// Responsive vertical clearance smoothing time, in seconds.
const OBSTACLE_CLEAR: f32 = 0.02;
/// Upward and downward vertical clearance rates when stepping over an obstacle,
/// in leg lengths a second.
const OBSTACLE_SPEEDS: (f32, f32) = (5.5, 3.5);
/// Surface height protrusion above baseline ground before local clearance
/// engages, in metres.
const SURFACE_EPS: f32 = 1.0e-3;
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
		let first_frame = self.progress == 0.0;
		let passed = tread.passed.abs();
		self.progress += (1.0 - self.progress) * passed / (after + passed).max(tread.seconds);

		let leg = tread.leg_length();
		let most = FASTEST * leg * tread.seconds;
		let ground = self.under(&landing, plain.ankle);

		// The level the foot was over a step ago, had it moved along here.
		let before = self.ground.height(ground.at);
		let rise = (ground.at.y - before).clamp(-most, most);
		self.ground = Spot {
			at: ground.at.with_y(before + rise),
			..ground
		};

		let mut stand = plain.laid_on(&self.ground, tread, sole);
		let obstacle = (!first_frame)
			.then(|| tread.obstacle_along(&self.left, &landing))
			.flatten();
		let surface = here.at.y.max(ahead.at.y);

		self.step_clearance(
			tread,
			(sole, &landing, &stand),
			(ground.at.y, surface),
			obstacle,
		);

		stand.ankle.y += self.clearance;
		let depth = stand.depth(&here, sole, tread.size());
		stand.ankle.y += depth.clamp(0.0, LIFT_OUT * leg);

		stand
	}

	/// Advances vertical swing clearance, using the obstacle corridor envelope
	/// when an obstacle protrudes between lift-off and landing.
	fn step_clearance(
		&mut self,
		tread: &Tread,
		(sole, landing, stand): (&Sole, &Spot, &Stand),
		(baseline, surface): (f32, f32),
		obstacle: Option<Obstacle>,
	) {
		let leg = tread.leg_length();

		let Some(obstacle) = obstacle else {
			let most = FASTEST * leg * tread.seconds;
			let in_the_way = (surface - baseline).max(0.0);
			let rise = (in_the_way - self.clearance) * share_in(CLEAR, tread.seconds);
			self.clearance += rise.clamp(-most, most);
			return;
		};

		let sole_low = lowest_sole_y(stand, sole, tread.size(), leg);
		let arc = self.obstacle_clearance((landing, stand, sole), tread, obstacle, sole_low);
		let local = local_clearance(surface, baseline, sole_low, leg);
		let target = arc.max(local);
		let up = OBSTACLE_SPEEDS.0 * leg * tread.seconds;
		let down = OBSTACLE_SPEEDS.1 * leg * tread.seconds;

		if target > self.clearance {
			// `arc` already eases smoothly from lift-off; track upward
			// without lag so early obstacles never catch the toe.
			self.clearance = (self.clearance + up).min(target);
		} else {
			let step = (target - self.clearance) * share_in(OBSTACLE_CLEAR, tread.seconds);
			self.clearance += step.max(-down);
		}
	}

	/// Extra vertical clearance needed at this moment in the swing to carry
	/// the entire sole cleanly over `obstacle`.
	fn obstacle_clearance(
		&self,
		(landing, stand, sole): (&Spot, &Stand, &Sole),
		tread: &Tread,
		obstacle: Obstacle,
		sole_low: f32,
	) -> f32 {
		let way = level(landing.at - self.left.at);
		let far = way.length().max(NO_WAY);
		let gone = (level(stand.ankle - self.left.at).dot(way) / (far * far)).clamp(0.0, 1.0);

		let leg = tread.leg_length();
		let size = tread.size();
		let front = ((sole.flat * sole.joint).dot(sole.ahead) * size + TOE_TIP * leg)
			.max(FOOT_PADDING.0 * leg);
		let back = (-(sole.flat * sole.heel).dot(sole.ahead) * size).max(FOOT_PADDING.1 * leg);

		let hold_start = (obstacle.enter - front / far).clamp(0.0, 1.0);
		let hold_end = (obstacle.exit + back / far).clamp(0.0, 1.0);
		let envelope = clearance_envelope(self.progress, gone, hold_start, hold_end);

		if envelope <= 0.0 {
			return 0.0;
		}

		let desired = obstacle.top + CLEAR_MARGIN * leg;
		(desired - sole_low).max(0.0) * envelope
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
			whose: None,
		};

		// A foot swings around the other one, so it leaves the straight line.
		on_the_line.at(at)
	}
}

/// Local clearance safety backstop when ground immediately under or ahead of
/// the foot rises above the baseline swing plane.
fn local_clearance(surface: f32, baseline: f32, sole_low: f32, leg: f32) -> f32 {
	if surface <= baseline + SURFACE_EPS {
		return 0.0;
	}

	(surface + CLEAR_MARGIN * leg - sole_low).max(0.0)
}

/// Lowest world Y across heel, ball, and front toe tip of `stand`.
fn lowest_sole_y(stand: &Stand, sole: &Sole, size: f32, leg: f32) -> f32 {
	let heel = stand.heel(sole, size).y;
	let ball = stand.ball(sole, size);
	let toe_dir = stand.toes * (sole.toes_flat.conjugate() * sole.ahead);
	let tip = (ball + toe_dir * (TOE_TIP * leg)).y;

	heel.min(ball.y).min(tip)
}

/// Smooth `[0, 1]` clearance envelope that rises before `hold_start`, holds `1`
/// across `[hold_start, hold_end]`, and descends smoothly to `0` by landing.
fn clearance_envelope(progress: f32, gone: f32, hold_start: f32, hold_end: f32) -> f32 {
	let rise_end = hold_start.max(MIN_RAMP);
	let rise = smooth(progress.max(gone) / rise_end);
	let fall_start = hold_end.min(1.0 - MIN_RAMP);
	let fall_t = progress.min(gone);
	let fall = if fall_t <= fall_start {
		1.0
	} else {
		1.0 - smooth((fall_t - fall_start) / (1.0 - fall_start))
	};

	rise.min(fall)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn spot(z: f32, height: f32, grade: f32) -> Spot {
		Spot {
			at: Vec3::new(0.0, height, z),
			normal: Vec3::new(0.0, 1.0, -grade).normalize(),
			whose: None,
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

	#[test]
	fn clearance_envelope_rises_holds_over_obstacle_and_lands_smoothly() {
		const HOLD_START: f32 = 0.2;
		const HOLD_END: f32 = 0.7;
		const STEP_SIZE: f32 = 0.01;
		const EPS: f32 = 1.0e-6;
		const RISE_STEPS: usize = 20;
		const FALL_STEPS: usize = 30;
		const PLATEAU_SAMPLES: [f32; 4] = [HOLD_START, 0.35, 0.5, HOLD_END];
		const EXTREME_SPANS: [(f32, f32); 3] = [(0.0, 0.3), (HOLD_END, 1.0), (0.0, 1.0)];

		assert_eq!(clearance_envelope(0.0, 0.0, HOLD_START, HOLD_END), 0.0);
		assert_eq!(clearance_envelope(1.0, 1.0, HOLD_START, HOLD_END), 0.0);

		for progress in PLATEAU_SAMPLES {
			let value = clearance_envelope(progress, progress, HOLD_START, HOLD_END);
			assert!((value - 1.0).abs() < EPS, "{progress}");
		}

		let mut prev = 0.0;

		for step in 1..=RISE_STEPS {
			let progress = step as f32 * STEP_SIZE;
			let value = clearance_envelope(progress, progress, HOLD_START, HOLD_END);
			assert!(value >= prev - EPS, "step {step}: {value} < {prev}");
			prev = value;
		}

		assert!((prev - 1.0).abs() < EPS);

		let mut prev = 1.0;

		for step in 0..=FALL_STEPS {
			let progress = HOLD_END + step as f32 * STEP_SIZE;
			let value = clearance_envelope(progress, progress, HOLD_START, HOLD_END);
			assert!(value <= prev + EPS, "step {step}: {value} > {prev}");
			prev = value;
		}

		assert!(prev.abs() < EPS);

		for (start, end) in EXTREME_SPANS {
			assert_eq!(clearance_envelope(0.0, 0.0, start, end), 0.0);
			assert_eq!(clearance_envelope(1.0, 1.0, start, end), 0.0);
			let mid = f32::midpoint(start, end);
			assert!((clearance_envelope(mid, mid, start, end) - 1.0).abs() < EPS);
		}
	}
}
