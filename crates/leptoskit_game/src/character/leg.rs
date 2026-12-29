//! Bends a leg so that its foot gets where it has to be.

use glam::Quat;
use glam::Vec3;

use super::body::Body;
use super::body::Leg;
use super::pose::Pose;

/// The most of its length a leg stretches to. A knee that locks looks and
/// moves like a stick, and snaps when it opens again.
const STRETCH: f32 = 0.9985;
/// Between these two bends, in radians, the knee's axis goes from the one its
/// bones have at rest to the one the motion bends it about.
const SURE_BEND: (f32, f32) = (0.1, 0.35);

/// Where the joints of a leg are and how its bones are turned, in the model's
/// space and metres.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limb {
	/// The turn of what the thigh hangs from.
	above: Quat,
	pub hip: Vec3,
	thigh: Quat,
	knee: Vec3,
	calf: Quat,
	pub ankle: Vec3,
	pub foot: Quat,
	pub ball: Vec3,
	pub toes: Quat,
}

impl Limb {
	/// The leg as `pose` has it.
	pub fn read(body: &Body, leg: &Leg, pose: &Pose) -> Self {
		let hip = pose.bone_to_model(body, leg.thigh);
		let (scale, thigh, hip) = hip.to_scale_rotation_translation();
		let size = scale.abs().element_sum() / 3.0;
		let next = |from: Vec3, turn: Quat, bone: usize| {
			from + turn * (body.bones[bone].rest.translation * size)
		};
		let knee = next(hip, thigh, leg.calf);
		let calf = thigh * pose.turns[leg.calf];
		let ankle = next(knee, calf, leg.foot);
		let foot = calf * pose.turns[leg.foot];

		let ball = next(ankle, foot, leg.toes);

		Self {
			above: thigh * pose.turns[leg.thigh].conjugate(),
			hip,
			thigh,
			knee,
			calf,
			ankle,
			foot,
			ball,
			toes: foot * pose.turns[leg.toes],
		}
	}

	/// The length of the thigh and of the calf.
	fn lengths(&self) -> (f32, f32) {
		(self.hip.distance(self.knee), self.knee.distance(self.ankle))
	}

	/// How far the leg reaches from its hip.
	pub fn reach(&self) -> f32 {
		let (thigh, calf) = self.lengths();
		(thigh + calf) * STRETCH
	}

	/// How far it is stretched, as a share of its length.
	pub fn stretch(&self) -> f32 {
		let (thigh, calf) = self.lengths();
		self.hip.distance(self.ankle) / (thigh + calf).max(1.0e-5)
	}

	/// How far its hip has to come down so that the leg reaches `ankle` with no
	/// more than `share` of its length. Less than 0 is how far it can go up.
	pub fn too_high(&self, ankle: Vec3, share: f32) -> f32 {
		let (thigh, calf) = self.lengths();
		let reach = (thigh + calf) * share.min(STRETCH);
		let away = self.hip - ankle;
		let across = away.x * away.x + away.z * away.z;

		away.y - (reach * reach - across).max(0.0).sqrt()
	}

	/// The same leg, turned by `turn` about the point `about` and moved by `by`
	/// with what it hangs from.
	pub fn carried(&self, about: Vec3, turn: Quat, by: Vec3) -> Self {
		let point = |at: Vec3| about + turn * (at - about) + by;

		Self {
			above: turn * self.above,
			hip: point(self.hip),
			thigh: turn * self.thigh,
			knee: point(self.knee),
			calf: turn * self.calf,
			ankle: point(self.ankle),
			foot: turn * self.foot,
			ball: point(self.ball),
			toes: turn * self.toes,
		}
	}

	/// The way across the foot that its heel comes up about.
	pub fn across(&self) -> Vec3 {
		let ahead = self.ball - self.ankle;
		Vec3::Y
			.cross(Vec3::new(ahead.x, 0.0, ahead.z))
			.normalize_or(Vec3::X)
	}

	/// Moves the hip by `by`, and bends and turns the leg so that the ankle is
	/// at `ankle` with the foot and the toes turned as told. An ankle out of
	/// reach is brought as near as the leg goes.
	pub fn place(&mut self, leg: &Leg, by: Vec3, ankle: Vec3, foot: Quat, toes: Quat) {
		let (long, short) = self.lengths();

		if long.min(short) < 1.0e-5 {
			return;
		}

		let ball = self.foot.conjugate() * (self.ball - self.ankle);
		let (down, on) = (self.knee - self.hip, self.ankle - self.knee);
		let hinge = self.hinge(leg, down, on);
		let way = ankle - (self.hip + by);
		let far = way
			.length()
			.clamp((long - short).abs() + 1.0e-4, self.reach());
		let cosine = (far * far - long * long - short * short) / (2.0 * long * short);
		let fold = cosine.clamp(-1.0, 1.0).acos();
		let folded = (down * fold.cos() + hinge.cross(down) * fold.sin()) * (short / long);

		let knee = arc(on / short, folded / short);
		let swing = arc((down + folded).normalize(), way.normalize_or(Vec3::NEG_Y));

		self.hip += by;
		self.thigh = (swing * self.thigh).normalize();
		self.knee = self.hip + swing * down;
		self.calf = (swing * knee * self.calf).normalize();
		self.ankle = self.knee + swing * folded;
		self.foot = foot;
		self.ball = self.ankle + foot * ball;
		self.toes = toes;
	}

	/// The axis the knee bends about. A straight leg does not show it, so then
	/// it is the one the bones were made with. That one also tells which way a
	/// knee may bend, which a pose half way between two others can get wrong.
	fn hinge(&self, leg: &Leg, down: Vec3, on: Vec3) -> Vec3 {
		let own = (self.thigh * leg.hinge)
			.reject_from(down.normalize_or(Vec3::NEG_Y))
			.normalize_or(Vec3::X);
		let shown = down.cross(on).normalize_or(own);

		if shown.dot(own) <= 0.0 {
			return own;
		}

		let (least, most) = SURE_BEND;
		let sure = ((down.angle_between(on) - least) / (most - least)).clamp(0.0, 1.0);

		own.lerp(shown, sure).normalize_or(own)
	}

	/// Writes the leg's turns into `pose`.
	pub fn write(&self, leg: &Leg, pose: &mut Pose) {
		let within = |parent: Quat, turn: Quat| (parent.conjugate() * turn).normalize();
		pose.turns[leg.thigh] = within(self.above, self.thigh);
		pose.turns[leg.calf] = within(self.thigh, self.calf);
		pose.turns[leg.foot] = within(self.calf, self.foot);
		pose.turns[leg.toes] = within(self.foot, self.toes);
	}
}

/// The shortest turn from one direction to another. [`Quat::from_rotation_arc`]
/// leaves out turns so small that a foot is still half a millimetre off.
fn arc(from: Vec3, to: Vec3) -> Quat {
	let along = from.dot(to);

	if along < 0.0 {
		return Quat::from_rotation_arc(from, to);
	}

	let across = from.cross(to);
	Quat::from_xyzw(across.x, across.y, across.z, 1.0 + along).normalize()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::character::sole::Sole;

	const LEG: Leg = Leg {
		thigh: 0,
		calf: 1,
		foot: 2,
		toes: 3,
		hinge: Vec3::X,
		sole: Sole {
			heel: Vec3::ZERO,
			joint: Vec3::ZERO,
			ball: Vec3::ZERO,
			height: 0.0,
			flat: Quat::IDENTITY,
			toes_flat: Quat::IDENTITY,
			ahead: Vec3::Z,
		},
	};

	/// A leg whose thigh leans back by `lean` and whose knee is bent by
	/// `bend`, in radians.
	fn limb(lean: f32, bend: f32) -> Limb {
		let hip = Vec3::new(0.1, 0.9, 0.0);
		let thigh = Quat::from_rotation_x(lean);
		let calf = thigh * Quat::from_rotation_x(bend);
		let knee = hip + thigh * (Vec3::NEG_Y * 0.45);
		let ankle = knee + calf * (Vec3::NEG_Y * 0.4);

		Limb {
			above: Quat::IDENTITY,
			hip,
			thigh,
			knee,
			calf,
			ankle,
			foot: Quat::IDENTITY,
			ball: ankle + Vec3::Z * 0.1,
			toes: Quat::IDENTITY,
		}
	}

	#[test]
	fn a_leg_gets_its_ankle_where_it_is_told() {
		let by = Vec3::new(0.0, -0.05, 0.02);
		let turn = Quat::from_rotation_x(0.4);

		for (lean, bend) in [(-0.4, 0.8), (0.0, 0.0), (0.1, -0.2)] {
			for ankle in [Vec3::new(0.2, 0.2, 0.3), Vec3::new(0.0, 0.1, -0.2)] {
				let mut limb = limb(lean, bend);
				limb.place(&LEG, by, ankle, turn, Quat::IDENTITY);
				assert!(limb.ankle.distance(ankle) < 1.0e-4, "{limb:?}");
				assert!(limb.hip.distance(Vec3::new(0.1, 0.85, 0.02)) < 1.0e-6);
				assert!((limb.hip.distance(limb.knee) - 0.45).abs() < 1.0e-4);
				assert!((limb.knee.distance(limb.ankle) - 0.4).abs() < 1.0e-4);

				let shin = limb.calf * (Vec3::NEG_Y * 0.4);
				assert!((limb.knee + shin).distance(ankle) < 1.0e-3, "{limb:?}");
				assert!(limb.ball.distance(ankle + turn * (Vec3::Z * 0.1)) < 1.0e-4);

				let middle = limb.hip.midpoint(ankle);
				assert!(limb.knee.z > middle.z, "the knee is in front: {limb:?}");
			}
		}
	}

	#[test]
	fn a_leg_stretches_as_far_as_it_goes_and_no_further() {
		let mut limb = limb(-0.4, 0.8);
		let far = Vec3::new(0.1, -0.9, 0.0);
		limb.place(&LEG, Vec3::ZERO, far, Quat::IDENTITY, Quat::IDENTITY);
		let reach = limb.hip.distance(limb.ankle);
		assert!((reach - 0.85 * STRETCH).abs() < 1.0e-4, "{reach}");
		assert!((limb.ankle - limb.hip).angle_between(Vec3::NEG_Y) < 1.0e-3);
	}
}
