//! The palm of a hand, worked out from the model once, and how it lies on
//! something.
//!
//! Everything here is in the space of the hand's bone, in metres and with the
//! wrist in the middle.

use glam::Mat3;
use glam::Quat;
use glam::Vec3;

use super::body::ArmNames;
use super::body::Body;
use super::pose::Pose;

/// Where along the palm the middle of what it lies on is, as a share of the way
/// from the wrist to the knuckles.
const MIDDLE: f32 = 0.55;
/// The heel of the palm, from a little before the wrist, and the pads under the
/// knuckles, along the same way, and how far it is from the middle to the side.
const HEEL: (f32, f32) = (-0.1, 0.5);
const PADS: (f32, f32) = (0.5, 1.05);
const WIDE: f32 = 0.45;
/// The pads on either side start so far from the middle.
const ASIDE: f32 = 0.15;
/// How often the surface under the palm is laid against it anew.
const PASSES: u8 = 5;
/// How far flesh gives way under a hand that lies on something, along the same
/// way.
const GIVES: f32 = 0.035;
/// How thick a palm is under its bones, for a model without a skin.
const THICK: f32 = 0.3;
/// How long the hand of a model without fingers is up to where its knuckles
/// would be, in forearms.
const HAND: f32 = 0.3;

/// How a hand lies on something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Grasp {
	/// The point of the hand that is on the place.
	pub at: Vec3,
	/// How the surface under it is turned: see [`lie`].
	pub turn: Quat,
	/// How far the palm lies on the surface from there: to its heel, to its
	/// knuckles, and to either side.
	edges: [f32; 3],
}

/// A hand, as the model has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Palm {
	/// From the wrist to the knuckle of the middle finger.
	pub fingers: Vec3,
	/// Out of the palm.
	pub out: Vec3,
	/// How it lies on something.
	pub grasp: Grasp,
}

impl Palm {
	/// Measures the hand `bone` of a model that is `upright`. `out` is out of its
	/// palm and `fore` along its forearm, for one without fingers.
	pub fn measure(
		body: &Body,
		(upright, rest): (&Pose, &Pose),
		(names, bone): (&ArmNames, usize),
		(side, out, fore): (f32, Vec3, Vec3),
	) -> Self {
		let place = upright.bone_to_model(body, bone);
		let wrist = place.w_axis.truncate();
		let back = upright.turn_of(body, bone).conjugate();
		let of = |point: Vec3| back * (point - wrist);
		let skin = |bone: usize| -> Vec<Vec3> {
			let stand_up =
				upright.bone_to_model(body, bone) * rest.bone_to_model(body, bone).inverse();
			let skin = body.asset.part_points(body.bones[bone].part).into_iter();
			skin.map(|point| of(stand_up.transform_point3(point)))
				.collect()
		};
		let knuckle = |digit: usize| {
			let first = body.bone_named(&names.fingers[digit][0]);
			Some(of(
				upright.place_of(body, first.filter(|found| *found > bone)?)
			))
		};
		let to_knuckles = knuckle(2).or_else(|| knuckle(1));
		let reach = to_knuckles.unwrap_or_else(|| back * fore * HAND);
		let (fingers, length) = (reach.normalize_or(Vec3::Y), reach.length().max(1.0e-3));
		let across = knuckle(1).zip(knuckle(4)).map(|(index, last)| index - last);
		let out = across
			.map_or(back * out, |thumbs| fingers.cross(thumbs) * side)
			.reject_from_normalized(fingers)
			.normalize_or(Vec3::X);

		Self {
			fingers,
			out,
			grasp: Grasp::measure(&skin(bone), (fingers, out), length),
		}
	}
}

impl Grasp {
	/// Finds the surface that touches the heel of a palm and the pads under its
	/// knuckles on both sides, a little way into the `skin`. `length` is from the
	/// wrist to the knuckles, which are along `fingers`.
	fn measure(skin: &[Vec3], (fingers, out): (Vec3, Vec3), length: f32) -> Self {
		let (mut along, mut up, mut height) = (fingers, out, 0.0);

		for _ in 0..PASSES {
			let across = along.cross(up);
			let highest = |(from, to): (f32, f32), side: f32| {
				let part = from * length..to * length;
				let there = skin.iter().filter(|point| {
					part.contains(&point.dot(along))
						&& (side == 0.0 || point.dot(across) * side > ASIDE * length)
				});
				let height = |point: &&Vec3| point.dot(up);
				there
					.max_by(|a, b| height(a).total_cmp(&height(b)))
					.copied()
			};
			let heel = highest(HEEL, 0.0).unwrap_or(up * (THICK * length));
			let pads = highest(PADS, 0.0).unwrap_or_else(|| heel + along);
			let sides = highest(PADS, 1.0).zip(highest(PADS, -1.0));
			let across = sides.map_or(across, |(one, other)| one - other);

			up = across.cross(pads - heel).normalize_or(up);
			along = fingers.reject_from_normalized(up).normalize_or(fingers);
			height = heel.dot(up) - GIVES * length;
		}

		Self {
			at: along * (MIDDLE * length) + up * height,
			turn: lie(-up, along),
			edges: [MIDDLE, 1.0 - MIDDLE, WIDE].map(|share| share * length),
		}
	}

	/// How far a hand that is turned by `turn` has to come out of a surface that
	/// faces `out`, so that none of the palm is inside when it does not lie flat.
	pub fn sinks(&self, turn: Quat, out: Vec3) -> f32 {
		let lies = (turn * self.turn).conjugate() * out;
		let [heel, knuckles, aside] = self.edges;

		(lies.y * heel).max(-lies.y * knuckles) + lies.x.abs() * aside
	}
}

/// How something lies whose `+Z` is `out` of a surface, and whose `+Y` is
/// `along` it.
pub(super) fn lie(out: Vec3, along: Vec3) -> Quat {
	let out = out.normalize_or(Vec3::Z);
	let along = along
		.reject_from_normalized(out)
		.try_normalize()
		.unwrap_or_else(|| out.any_orthonormal_vector());

	Quat::from_mat3(&Mat3::from_cols(along.cross(out), along, out)).normalize()
}
