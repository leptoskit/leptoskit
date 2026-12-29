//! Where a foot meets the ground, worked out from the model once.

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;

use super::body::Bone;

/// Skin this close to the lowest of a foot, as a share of the leg, is its sole.
const SOLE_DEPTH: f32 = 0.02;
/// The share of the foot bone's sole, from the back, that is the heel.
const HEEL_SHARE: f32 = 0.25;
/// Half the length of the ball of the foot, in legs.
const PAD: f32 = 0.03;
/// How far behind the ankle the heel of a model without a skin is, as a share
/// of the way from the ankle to the ball of the foot.
const HEEL_BEHIND: f32 = 0.3;

/// The parts of a foot that touch the ground, in metres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sole {
	/// Under the heel, from the ankle, before the foot's own turn.
	pub heel: Vec3,
	/// The ball joint, in the same way.
	pub joint: Vec3,
	/// The middle of the ball of the foot, on the ground, from its joint and
	/// before the toes' turn.
	pub ball: Vec3,
	/// How high the ball joint is over the ground.
	pub height: f32,
	/// The foot's turn when it is flat on the ground, in the model's space.
	pub flat: Quat,
	/// The toes' turn when they are.
	pub toes_flat: Quat,
	/// Level, from the ankle to the ball: the way a flat foot points.
	pub ahead: Vec3,
}

impl Sole {
	/// Measures the bone `foot` on a model that stands on the ground at rest,
	/// with the foot and its toes at these places in the model's space.
	pub fn measure(
		model: &Asset,
		[foot, toes]: [&Bone; 2],
		(foot_at, toes_at): (Mat4, Mat4),
		leg: f32,
	) -> Self {
		let (_, flat, ankle) = foot_at.to_scale_rotation_translation();
		let (_, toes_flat, ball) = toes_at.to_scale_rotation_translation();
		let along = level(ball - ankle);
		let mut skin = model.part_points(foot.part);
		let heel = heel(&skin, ankle, along, leg);
		skin.extend(model.part_points(toes.part));
		let middle = pad(&skin, ball, along, leg);

		Self {
			heel: flat.conjugate() * (heel - ankle),
			joint: flat.conjugate() * (ball - ankle),
			ball: toes_flat.conjugate() * (middle - ball),
			height: ball.y,
			flat: flat.normalize(),
			toes_flat: toes_flat.normalize(),
			ahead: along.normalize_or(Vec3::Z),
		}
	}
}

/// Where the heel meets the ground: the middle of the back of the sole in
/// `skin`, the points that move with the foot. `along` goes from the ankle to
/// the ball of the foot.
fn heel(skin: &[Vec3], ankle: Vec3, along: Vec3, leg: f32) -> Vec3 {
	let lowest = skin
		.iter()
		.map(|point| point.y)
		.fold(f32::INFINITY, f32::min);
	let sole = || {
		let deepest = lowest + SOLE_DEPTH * leg;
		skin.iter().filter(move |point| point.y < deepest)
	};
	let ahead = |point: &Vec3| point.dot(along);
	let back = sole().map(ahead).fold(f32::INFINITY, f32::min);
	let front = sole().map(ahead).fold(f32::NEG_INFINITY, f32::max);
	let last = back + (front - back) * HEEL_SHARE;
	let count = sole().filter(|point| ahead(point) <= last).count();

	if count == 0 || lowest > ankle.y {
		return level(ankle - along * HEEL_BEHIND);
	}

	let sum: Vec3 = sole().filter(|point| ahead(point) <= last).sum();

	level(sum / count as f32)
}

/// The middle of the sole in `skin` around the joint `ball`.
fn pad(skin: &[Vec3], ball: Vec3, along: Vec3, leg: f32) -> Vec3 {
	let ahead = along.normalize_or(Vec3::Z);
	let under = skin.iter().filter(|point| {
		let away = **point - ball;
		point.y < SOLE_DEPTH * leg && away.dot(ahead).abs() < PAD * leg
	});
	let (sum, count) = under.fold((Vec3::ZERO, 0_u16), |(sum, count), point| {
		(sum + *point, count.saturating_add(1))
	});

	if count == 0 {
		level(ball)
	} else {
		level(sum / f32::from(count))
	}
}

/// `point` brought down to the ground the model stands on.
fn level(point: Vec3) -> Vec3 {
	Vec3::new(point.x, 0.0, point.z)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The skin of a foot 20 cm long and 8 wide, from 6 cm behind the ankle,
	/// with a top 5 cm up. The ankle is 8 cm over the ground.
	fn skin() -> Vec<Vec3> {
		(0..=20)
			.flat_map(|z| [-0.04, 0.04].map(|x| (x, z as f32 * 0.01 - 0.06)))
			.flat_map(|(x, z)| [0.0, 0.05].map(|y| Vec3::new(x, y, z)))
			.collect()
	}

	const ANKLE: Vec3 = Vec3::new(0.0, 0.08, 0.0);

	#[test]
	fn a_heel_is_the_back_of_the_sole() {
		let along = Vec3::Z * 0.1;
		// The back quarter of the sole goes from -6 to -1 cm.
		let at = heel(&skin(), ANKLE, along, 0.85);
		assert!(at.distance(Vec3::Z * -0.035) < 1.0e-4, "{at}");

		// A model in parts has no skin on this bone.
		let at = heel(&[], ANKLE, along, 0.85);
		assert!(at.distance(Vec3::Z * -0.03) < 1.0e-6, "{at}");
	}

	#[test]
	fn a_ball_is_the_sole_around_its_joint() {
		let joint = Vec3::new(0.0, 0.02, 0.1);
		let at = pad(&skin(), joint, Vec3::Z * 0.1, 0.85);
		assert!(at.distance(Vec3::Z * 0.1) < 1.0e-4, "{at}");
		assert_eq!(pad(&[], joint, Vec3::Z, 0.85), Vec3::Z * 0.1);
	}
}
