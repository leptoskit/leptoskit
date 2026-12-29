//! The palm and the fingers of a hand, worked out from the model once, and how
//! they lie on something.
//!
//! Everything here is in the space of the hand's bone, in metres and with the
//! wrist in the middle. A finger bends in a plane of its own, so its joints and
//! what it lies on are points and angles in two dimensions: along the finger,
//! and out of the palm.

use glam::Mat3;
use glam::Quat;
use glam::Vec2;
use glam::Vec3;

use super::blend::rotation;
use super::body::ArmNames;
use super::body::Body;
use super::hand::Shape;
use super::pose::Pose;

/// How far each joint of a finger is bent, in radians: the thumb's first, then
/// those of the fingers from the index to the little one.
pub(super) type Bends = [[f32; 3]; 5];

/// Where along the palm the middle of what it lies on is, and a bar that it
/// closes around, as shares of the way from the wrist to the knuckles.
const MIDDLE: f32 = 0.55;
const BAR_AT: f32 = 0.8;
/// The heel of the palm, and the pads under the knuckles, along the same way,
/// and how far it is from the middle to the side.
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
/// A bar with this radius, in metres, is as good as level for a hand.
const LEVEL: f32 = 10.0;
/// How thick a palm is under its bones, and a finger, for a model without a
/// skin.
const THICK: (f32, f32) = (0.3, 0.12);
/// How long the hand of a model without fingers is up to where its knuckles
/// would be, in forearms.
const HAND: f32 = 0.3;
/// The share of a finger's skin that is no further out of the palm than its
/// pads are.
const PAD_SHARE: f32 = 0.9;

/// How far each joint of a finger bends, and how far the thumb stands out of
/// the palm, in radians.
const MOST: [f32; 3] = [1.6, 1.85, 1.2];
const MOST_BACK: f32 = 0.35;
const THUMB_OUT: f32 = 1.05;
/// How a hand at rest bends its index finger, and how much more each finger
/// after that one bends.
const AT_REST: [f32; 3] = [0.35, 0.5, 0.3];
const MORE: f32 = 0.07;

/// How a hand lies on something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Grasp {
	/// The point of the hand that is on the place.
	pub at: Vec3,
	/// How the surface under it is turned: see [`lie`].
	pub turn: Quat,
	/// How far the hand lies on the surface from there: to its heel, to its
	/// fingertips, and to either side.
	edges: [f32; 3],
	pub bends: Bends,
}

/// A hand, as the model has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Palm {
	/// From the wrist to the knuckle of the middle finger.
	pub fingers: Vec3,
	/// Out of the palm.
	pub out: Vec3,
	/// How far the knuckles are from the wrist.
	length: f32,
	/// The same two for a palm that lies on its heel and its pads, and how far
	/// out of the wrist that surface is.
	along: Vec3,
	up: Vec3,
	height: f32,
	digits: Vec<Digit>,
	flat: Grasp,
	relaxed: Grasp,
}

/// A thumb or a finger.
#[derive(Clone, Debug, PartialEq)]
struct Digit {
	/// Its index in [`Bends`].
	index: usize,
	/// Where it starts, and which way it points along the palm.
	root: Vec3,
	way: Vec3,
	joints: Vec<Joint>,
}

/// A bone of a finger in the model, in the space of the hand.
struct Bone {
	/// Its index in the [`Body`].
	index: usize,
	at: Vec3,
	/// Which way it points.
	along: Vec3,
	/// How the bone it hangs from is turned.
	above: Quat,
	skin: Vec<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Joint {
	bone: usize,
	/// What it bends about, in the space of the bone it hangs from.
	axis: Vec3,
	/// How far the model has it bent.
	bound: f32,
	/// From this joint to the next one.
	length: f32,
	/// How thick the finger is under the far half of this bone.
	pad: f32,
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
		let find = |name: &str| body.bone_named(name).filter(|found| *found > bone);
		let chains = names.fingers.each_ref().map(|names| {
			let chain = names.each_ref().map(|name| find(name));
			chain.into_iter().map_while(|bone| bone).collect::<Vec<_>>()
		});
		let knuckle = |digit: usize| {
			let first = *chains[digit].first()?;
			Some(of(upright.place_of(body, first)))
		};
		let to_knuckles = knuckle(2).or_else(|| knuckle(1));
		let reach = to_knuckles.unwrap_or_else(|| back * fore * HAND);
		let (fingers, length) = (reach.normalize_or(Vec3::Y), reach.length().max(1.0e-3));
		let across = knuckle(1).zip(knuckle(4)).map(|(index, last)| index - last);
		let out = across
			.map_or(back * out, |thumbs| fingers.cross(thumbs) * side)
			.reject_from_normalized(fingers)
			.normalize_or(Vec3::X);

		let mut palm = Self {
			fingers,
			out,
			length,
			along: fingers,
			up: out,
			height: 0.0,
			digits: Vec::new(),
			flat: Grasp::NONE,
			relaxed: Grasp::NONE,
		};
		let bones = chains.each_ref().map(|chain| {
			let bones = chain.iter().enumerate().map(|(count, bone)| {
				let above = body.bones[*bone].parent.unwrap_or(0);
				let at = of(upright.place_of(body, *bone));
				// The last bone goes on like the one before it did.
				let along = chain.get(count + 1).map_or_else(
					|| back * upright.turn_of(body, *bone) * body.bones[*bone].rest.translation,
					|next| of(upright.place_of(body, *next)) - at,
				);

				Bone {
					index: *bone,
					at,
					along: along.normalize_or(fingers),
					above: back * upright.turn_of(body, above),
					skin: skin(*bone),
				}
			});
			bones.collect::<Vec<_>>()
		});
		let mut under = skin(bone);
		palm.lay_down(&under, &bones);

		if let Some(ball) = palm.ball(&bones[0]) {
			under.extend(ball);
			palm.lay_down(&under, &bones);
		}

		palm.flat = palm.lie(palm.flat_bends(), 0.0, MIDDLE);
		palm.relaxed = palm.rest();

		palm
	}

	/// How the hand lies on something that it touches with this `shape`, for a
	/// model whose metres are `size` of the world's.
	pub fn grasp(&self, shape: Shape, size: f32) -> Grasp {
		match shape {
			Shape::Flat => self.flat,
			Shape::Relaxed => self.relaxed,
			Shape::Grip(radius) => self.grip(radius / size),
		}
	}

	/// Turns the fingers of `pose` to `bends`, `share` of the way from where it
	/// has them.
	pub fn bend(&self, bends: &Bends, share: f32, body: &Body, pose: &mut Pose) {
		for digit in &self.digits {
			for (joint, bend) in digit.joints.iter().zip(bends[digit.index]) {
				let bound = body.bones[joint.bone].bound;
				let turn = rotation(joint.axis * (bend - joint.bound)) * bound;
				let own = pose.turns[joint.bone];
				pose.turns[joint.bone] = super::blend::between(own, turn, share);
			}
		}
	}

	/// Finds the surface that touches the heel of the palm and the pads under its
	/// knuckles on both sides, a little way into the `skin`, and measures the
	/// fingers against it.
	fn lay_down(&mut self, skin: &[Vec3], fingers: &[Vec<Bone>; 5]) {
		for _ in 0..PASSES {
			let across = self.along.cross(self.up);
			let highest = |(from, to): (f32, f32), side: f32| {
				let part = from * self.length..to * self.length;
				let there = skin.iter().filter(|point| {
					part.contains(&point.dot(self.along))
						&& (side == 0.0 || point.dot(across) * side > ASIDE * self.length)
				});
				let height = |point: &&Vec3| point.dot(self.up);
				there
					.max_by(|a, b| height(a).total_cmp(&height(b)))
					.copied()
			};
			let middle = self.up * (THICK.0 * self.length);
			let heel = highest(HEEL, 0.0).unwrap_or(middle);
			let pads = highest(PADS, 0.0).unwrap_or_else(|| heel + self.along);
			let sides = highest(PADS, 1.0).zip(highest(PADS, -1.0));
			let across = sides.map_or(across, |(one, other)| one - other);

			self.up = across.cross(pads - heel).normalize_or(self.up);
			self.along = self.fingers.reject_from_normalized(self.up);
			self.along = self.along.normalize_or(self.fingers);
			self.height = heel.dot(self.up) - GIVES * self.length;
		}

		let fingers = fingers.iter().enumerate();
		let fingers = fingers.filter(|(_, bones)| !bones.is_empty());
		self.digits = fingers
			.map(|(index, bones)| self.digit(index, bones))
			.collect();
	}

	/// The skin at the ball of the `thumb`, which is a part of the palm, with the
	/// thumb laid flat.
	fn ball(&self, thumb: &[Bone]) -> Option<Vec<Vec3>> {
		let (first, second) = (thumb.first()?, thumb.get(1)?);
		let digit = self.digits.first()?;
		let bend = self.flat_bends()[0][0] - digit.joints[0].bound;
		let turn = Quat::from_axis_angle(digit.way.cross(self.up).normalize_or_zero(), bend);
		let half = second.at.distance(first.at) / 2.0;
		let skin = first.skin.iter().map(|skin| *skin - first.at);
		let ball = skin.filter(|skin| skin.dot(first.along) < half);

		Some(ball.map(|skin| first.at + turn * skin).collect())
	}

	/// How far along the palm a point is, and how far out of it.
	fn flatten(&self, point: Vec3) -> Vec2 {
		Vec2::new(point.dot(self.along), point.dot(self.up))
	}

	/// Measures a finger against the surface under the palm.
	fn digit(&self, index: usize, bones: &[Bone]) -> Digit {
		let root = bones[0].at;
		let way = bones[0].along.reject_from_normalized(self.up);
		let way = way.normalize_or(self.along);
		let axis = way.cross(self.up);
		let mut joints: Vec<Joint> = Vec::new();
		let mut last = 0.0;

		for (count, bone) in bones.iter().enumerate() {
			let Bone { at, along, .. } = bone;
			let skin = &bone.skin;
			let angle = along.dot(self.up).atan2(along.dot(way));
			let under = way * -angle.sin() + self.up * angle.cos();
			let tip = skin.iter().map(|skin| (*skin - *at).dot(*along));
			let before = joints
				.last()
				.map_or(self.length * 0.3, |joint| joint.length);
			let length = bones.get(count + 1).map_or_else(
				|| tip.reduce(f32::max).unwrap_or(before * 0.8),
				|next| next.at.distance(*at),
			);
			let far = skin.iter().map(|skin| *skin - *at);
			let far = far.filter(|skin| skin.dot(*along) > length / 2.0);
			let mut depths: Vec<f32> = far.map(|skin| skin.dot(under)).collect();
			depths.sort_unstable_by(f32::total_cmp);
			let pad = depths.get((depths.len() as f32 * PAD_SHARE) as usize);

			joints.push(Joint {
				bone: bone.index,
				axis: bone.above.conjugate() * axis,
				bound: angle - last,
				length: length.max(1.0e-3),
				pad: pad.copied().unwrap_or(THICK.1 * self.length),
			});
			last = angle;
		}

		Digit {
			index,
			root,
			way,
			joints,
		}
	}

	/// The hand with these `bends`, on a surface that is tilted by `tilt` from
	/// the palm's own, about the heel.
	fn lie(&self, bends: Bends, tilt: f32, middle: f32) -> Grasp {
		let (sine, cosine) = tilt.sin_cos();
		let along = self.along * cosine + self.up * sine;
		let up = self.up * cosine - self.along * sine;
		let heel = self.up * self.height;

		Grasp {
			at: heel + along * (middle * self.length),
			turn: lie(-up, along),
			edges: [middle, self.tips() - middle, WIDE].map(|share| share * self.length),
			bends,
		}
	}

	/// How far from the wrist the fingertips are, in palms.
	fn tips(&self) -> f32 {
		let tips = self
			.digits
			.iter()
			.map(|digit| digit.root.dot(self.along) + digit.way.dot(self.along) * digit.length());
		tips.fold(self.length, f32::max) / self.length
	}

	fn flat_bends(&self) -> Bends {
		self.each(|digit| digit.flat(self.height - digit.root.dot(self.up), 0.0))
	}

	/// The hand on its heel and its fingertips.
	fn rest(&self) -> Grasp {
		let heel = Vec2::new(0.0, self.height);
		let at_rest = |digit: &Digit| {
			let more = MORE * (digit.index.max(1) - 1) as f32;
			AT_REST.map(|bend| bend + more)
		};
		// The middle finger says how far the palm is tilted, or the index does.
		let first = self.digits.iter().filter(|digit| digit.index > 0);
		let first = first.min_by_key(|digit| digit.index.abs_diff(2));
		let tilt = first.map_or(0.0, |digit| {
			let tip = digit.tip(&at_rest(digit));
			let tip = self.flatten(digit.root + digit.way * tip.x) + Vec2::Y * tip.y;
			(tip - heel).to_angle()
		});
		let bends = self.each(|digit| {
			let root = heel - self.flatten(digit.root);
			let slope = (tilt.tan() * digit.way.dot(self.along)).atan();
			let high = (root.y - root.x * tilt.tan()) * slope.cos();

			if digit.index == 0 {
				return digit.flat(high, slope);
			}

			let mut bends = at_rest(digit);
			let tip = digit.tip(&bends);
			let there = slope + (high / tip.length().max(1.0e-4)).clamp(-1.0, 1.0).asin();
			bends[0] += there - tip.to_angle();
			bends
		});

		self.lie(bends, tilt, MIDDLE + 0.3)
	}

	/// The hand around a bar.
	fn grip(&self, radius: f32) -> Grasp {
		let bar = Vec2::new(BAR_AT * self.length, self.height + radius);
		let bends = self.each(|digit| {
			let along = digit.way.dot(self.along).max(0.3);
			let root = self.flatten(digit.root);
			let bar = Vec2::new((bar.x - root.x) / along, bar.y - root.y);
			digit.around(bar, radius, along)
		});

		Grasp {
			at: self.along * bar.x + self.up * bar.y,
			edges: [0.0; 3],
			..self.lie(bends, 0.0, BAR_AT)
		}
	}

	fn each(&self, bends: impl Fn(&Digit) -> [f32; 3]) -> Bends {
		let mut all = Bends::default();

		for digit in &self.digits {
			all[digit.index] = bends(digit);
		}

		all
	}
}

impl Grasp {
	const NONE: Self = Self {
		at: Vec3::ZERO,
		turn: Quat::IDENTITY,
		edges: [0.0; 3],
		bends: [[0.0; 3]; 5],
	};

	/// How far a hand that is turned by `turn` has to come out of a surface that
	/// faces `out`, so that none of it is inside when it does not lie flat.
	pub fn sinks(&self, turn: Quat, out: Vec3) -> f32 {
		let lies = (turn * self.turn).conjugate() * out;
		let [heel, tips, aside] = self.edges;

		(lies.y * heel).max(-lies.y * tips) + lies.x.abs() * aside
	}
}

impl Digit {
	fn length(&self) -> f32 {
		self.joints.iter().map(|joint| joint.length).sum()
	}

	/// Where the skin of its tip is, from its root, with these bends.
	fn tip(&self, bends: &[f32; 3]) -> Vec2 {
		let (mut at, mut angle) = (Vec2::ZERO, 0.0);

		for (joint, bend) in self.joints.iter().zip(bends) {
			angle += bend;
			at += Vec2::from_angle(angle) * joint.length;
		}

		let pad = self.joints.last().map_or(0.0, |joint| joint.pad);
		at + Vec2::from_angle(angle).perp() * pad
	}

	/// On a surface that is so `high` over its root, and rises by the angle
	/// `slope`.
	fn flat(&self, high: f32, slope: f32) -> [f32; 3] {
		let up = Vec2::from_angle(slope).perp();
		self.around(up * (high + LEVEL), LEVEL, 1.0)
	}

	/// Around a bar with this `radius` that is at `bar` from its root, and that it
	/// crosses with this `slant`: 1 for straight across. The thumb goes round the
	/// other way, or along the palm if the bar is too thick.
	fn around(&self, bar: Vec2, radius: f32, slant: f32) -> [f32; 3] {
		let is_thumb = self.index == 0;
		let out = is_thumb && self.onto(bar, Vec2::ZERO, radius, 0, -1.0) < THUMB_OUT;
		let side = if out { -1.0 } else { 1.0 };
		// Cut at a slant, a bar is flatter where the palm is.
		let flat = if out {
			radius
		} else {
			radius / (slant * slant)
		};
		let (bar, radius) = (bar + Vec2::Y * (flat - radius), flat);
		let (mut at, mut last, mut bends) = (Vec2::ZERO, 0.0, [0.0; 3]);

		for (count, joint) in self.joints.iter().enumerate() {
			let angle = self.onto(bar, at, radius, count, side);
			let bend = std::f32::consts::PI
				- (std::f32::consts::PI - angle + last).rem_euclid(std::f32::consts::TAU);
			let bend = match (out, count) {
				(true, 0) => bend.clamp(-MOST_BACK, THUMB_OUT),
				(true, _) => bend.clamp(-MOST[count], 0.0),
				(false, 0) => bend.clamp(-MOST_BACK, MOST[0]),
				(false, _) => bend.clamp(0.0, MOST[count]),
			};

			bends[count] = bend;
			last += bend;
			at += Vec2::from_angle(last) * joint.length;
		}

		bends
	}

	/// The angle at which the finger from this `joint` on, which is `at` a place
	/// and still straight, first touches the bar with any of its pads.
	fn onto(&self, bar: Vec2, at: Vec2, radius: f32, joint: usize, side: f32) -> f32 {
		let way = bar - at;
		let away = way.length().max(1.0e-4);
		let (mut far, mut most) = (0.0, 0.0_f32);

		for Joint { length, pad, .. } in &self.joints[joint..] {
			let near = radius + pad;
			let touches = (away * away - near * near).max(0.0).sqrt();
			let start = far;
			far += length;
			let beside = if touches > far || near > away {
				// It is too short for the bar, or too near: it touches with its end.
				let end = Vec2::new(far, *pad);
				let squares = away * away + end.length_squared() - radius * radius;
				let beside = squares / (2.0 * away * end.length());
				beside.clamp(-1.0, 1.0).acos() + end.to_angle()
			} else if touches < start {
				0.0
			} else {
				(near / away).asin()
			};
			most = most.max(beside);
		}

		way.to_angle() - side * most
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
