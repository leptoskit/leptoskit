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
use super::blend::turn_between;
use super::body::ArmNames;
use super::body::Body;
use super::hand::Shape;
use super::pose::Pose;
use crate::physics::closest_points_segments;

/// How each joint of a finger is bent from how the model has it: an axis scaled
/// by an angle, in the space of the bone it hangs from. The thumb's are first,
/// then those of the fingers from the index to the little one.
pub(super) type Bends = [[Vec3; 3]; 5];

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
/// How far a thumb and a finger that meet press into each other, along the same
/// way.
const PRESSED: f32 = 0.0075;
/// In how many steps the thumb gets from a thing onto the fingers around it.
const OVER_THEM: u8 = 8;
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

/// How far each joint of a finger bends, and how far a thumb stands out of the
/// palm beside the fingers and across from them, in radians.
const MOST: [f32; 3] = [1.6, 1.85, 1.2];
const MOST_BACK: f32 = 0.35;
const THUMB_OUT: f32 = 1.05;
const THUMB_ACROSS: f32 = 1.35;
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
	/// The thumb again, with its pads where they touch what is between it and
	/// the fingers.
	thumb: Option<Digit>,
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
	/// How the bone it hangs from is turned in the model.
	above: Quat,
	/// Which way it points in the model, and how far it is bent there.
	along: Vec3,
	bound: f32,
	/// From this joint to the next one.
	length: f32,
	/// How thick the finger is under the far half of this bone, and altogether.
	pad: f32,
	thick: f32,
}

/// A bone of a bent finger with its skin: round, and round at its end.
#[derive(Clone, Copy, Default)]
struct Rod {
	ends: [Vec3; 2],
	radius: f32,
}

impl Rod {
	/// How far it is from the `other`. Less than 0 is into it.
	fn gap(&self, other: &Self) -> f32 {
		let ([start, end], [from, to]) = (self.ends, other.ends);
		let (here, there) = closest_points_segments(start, end, from, to);
		here.distance(there) - self.radius - other.radius
	}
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
			thumb: None,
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
				let turn = rotation(bend) * body.bones[joint.bone].bound;
				let own = pose.turns[joint.bone];
				pose.turns[joint.bone] = super::blend::between(own, turn, share);
			}
		}
	}

	/// Finds the surface that touches the heel of the palm and the pads under its
	/// knuckles on both sides, a little way into the `skin`, and measures the
	/// fingers against it.
	fn lay_down(&mut self, skin: &[Vec3], bones: &[Vec<Bone>; 5]) {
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

		let fingers = bones.iter().enumerate();
		let fingers = fingers.filter(|(_, bones)| !bones.is_empty());
		self.digits = fingers
			.map(|(index, bones)| self.digit(index, bones, None))
			.collect();
		let thumb = self.digits.first().filter(|digit| digit.index == 0);
		self.thumb = thumb.map(|thumb| self.digit(0, &bones[0], Some(self.inwards(thumb))));
	}

	/// Across the palm, from the `thumb` to the little finger.
	fn inwards(&self, thumb: &Digit) -> Vec3 {
		let across = self.along.cross(self.up);
		across * -across.dot(thumb.way).signum()
	}

	/// The skin at the ball of the `thumb`, which is a part of the palm, with the
	/// thumb laid flat.
	fn ball(&self, thumb: &[Bone]) -> Option<Vec<Vec3>> {
		let (first, second) = (thumb.first()?, thumb.get(1)?);
		let digit = self.digits.first()?;
		let joint = &digit.joints[0];
		let turn = joint.above * rotation(self.flat_bends()[0][0]) * joint.above.conjugate();
		let half = second.at.distance(first.at) / 2.0;
		let skin = first.skin.iter().map(|skin| *skin - first.at);
		let ball = skin.filter(|skin| skin.dot(first.along) < half);

		Some(ball.map(|skin| first.at + turn * skin).collect())
	}

	/// How far along the palm a point is, and how far out of it.
	fn flatten(&self, point: Vec3) -> Vec2 {
		Vec2::new(point.dot(self.along), point.dot(self.up))
	}

	/// Measures a finger against the surface under the palm. Its pads are on that
	/// side, or on the one that faces `pads`.
	fn digit(&self, index: usize, bones: &[Bone], pads: Option<Vec3>) -> Digit {
		let root = bones[0].at;
		let way = bones[0].along.reject_from_normalized(self.up);
		let way = way.normalize_or(self.along);
		let mut joints: Vec<Joint> = Vec::new();
		let mut last = 0.0;

		for (count, bone) in bones.iter().enumerate() {
			let Bone { at, along, .. } = bone;
			let skin = &bone.skin;
			let angle = along.dot(self.up).atan2(along.dot(way));
			let under = pads.map_or(way * -angle.sin() + self.up * angle.cos(), |pads| {
				pads.reject_from_normalized(*along).normalize_or(self.up)
			});
			let tip = skin.iter().map(|skin| (*skin - *at).dot(*along));
			let before = joints
				.last()
				.map_or(self.length * 0.3, |joint| joint.length);
			let length = bones.get(count + 1).map_or_else(
				|| tip.reduce(f32::max).unwrap_or(before * 0.8),
				|next| next.at.distance(*at),
			);
			let depths = |from: f32| {
				let far = skin.iter().map(|skin| *skin - *at);
				let far = far.filter(|skin| skin.dot(*along) > from);
				let mut depths: Vec<f32> = far.map(|skin| skin.dot(under)).collect();
				depths.sort_unstable_by(f32::total_cmp);
				depths
			};
			let share = |depths: &[f32], share: f32| {
				let depth = depths.get((depths.len() as f32 * share) as usize);
				depth.copied()
			};
			let (all, far) = (depths(f32::NEG_INFINITY), depths(length / 2.0));
			let pad = share(&far, PAD_SHARE).unwrap_or(THICK.1 * self.length);
			let back = share(&all, 1.0 - PAD_SHARE).unwrap_or(-pad);
			let front = share(&all, PAD_SHARE).unwrap_or(pad);

			joints.push(Joint {
				bone: bone.index,
				above: bone.above,
				along: *along,
				bound: angle - last,
				length: length.max(1.0e-3),
				pad,
				thick: front - back,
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

	/// The hand around a bar, or around a lump that is about as high.
	fn grip(&self, radius: f32) -> Grasp {
		let bar = Vec2::new(BAR_AT * self.length, self.height + radius);
		let mut bends = self.each(|digit| self.close(digit, bar, radius));

		if let Some(across) = self.oppose(bar, radius) {
			bends[0] = across;
		}

		Grasp {
			at: self.along * bar.x + self.up * bar.y,
			edges: [0.0; 3],
			..self.lie(bends, 0.0, BAR_AT)
		}
	}

	/// How this digit bends around a bar that is at `bar` along the palm and out
	/// of it.
	fn close(&self, digit: &Digit, bar: Vec2, radius: f32) -> [f32; 3] {
		let along = digit.way.dot(self.along).max(0.3);
		let root = self.flatten(digit.root);
		let bar = Vec2::new((bar.x - root.x) / along, bar.y - root.y);
		digit.around(bar, radius, along)
	}

	/// How the thumb bends when it swings round its root until its pads face the
	/// first two fingers across the bar. `None` if the bar is too thick for that.
	fn oppose(&self, bar: Vec2, radius: f32) -> Option<[Vec3; 3]> {
		let thumb = self.thumb.as_ref()?;
		let inwards = self.inwards(thumb);
		let fingers = [1, 2].map(|index| self.digits.iter().find(|digit| digit.index == index));

		// Between the roots of the two.
		let asides = fingers.map(|finger| finger.map(|finger| finger.root.dot(inwards)));
		let count = asides.iter().flatten().count().max(1);
		let aside = asides.iter().flatten().sum::<f32>() / count as f32;
		let to = self.along * bar.x + self.up * bar.y + inwards * aside - thumb.root;
		let way = to.reject_from_normalized(self.up).try_normalize()?;
		let near = Vec2::new(to.dot(way), to.dot(self.up));

		if thumb.onto(near, Vec2::ZERO, radius, 0, -1.0) > THUMB_ACROSS {
			return None;
		}

		let bones = fingers.map(|finger| {
			let finger = finger?;
			let bends = self.close(finger, bar, radius);
			Some(finger.bones([finger.way, self.up], &bends))
		});
		let from_them = |bends: &[f32; 3]| {
			let [one, tip] = thumb.bones([way, self.up], bends);
			let bones = bones.iter().flatten().flatten();
			let gaps = bones.map(|bone| one.gap(bone).min(tip.gap(bone)));
			gaps.fold(f32::INFINITY, f32::min)
		};
		let thick = fingers.map(|finger| Some(finger?.joints.get(1)?.thick));
		let thick = thick.into_iter().flatten().fold(0.0, f32::max);
		let (mut best, mut most) = ([0.0; 3], f32::NEG_INFINITY);

		// Behind something thin the fingers are there already: it lies on them.
		for step in 0..=OVER_THEM {
			let over = thick * f32::from(step) / f32::from(OVER_THEM);
			let bends = thumb.wrap((near, radius + over), -1.0, THUMB_ACROSS);
			let gap = from_them(&bends);

			if gap > most {
				(best, most) = (bends, gap);
			}

			if gap > -PRESSED * self.length {
				break;
			}
		}

		Some(self.face(thumb, way, &best))
	}

	/// Turns the `thumb` so that it has these bends in the plane of `way`, with its
	/// pads on what is under it there.
	fn face(&self, thumb: &Digit, way: Vec3, bends: &[f32; 3]) -> [Vec3; 3] {
		let inwards = self.inwards(thumb);
		let mut turns = [Vec3::ZERO; 3];
		let (mut angle, mut before) = (0.0, Quat::IDENTITY);

		for ((joint, bend), turn) in thumb.joints.iter().zip(bends).zip(&mut turns) {
			angle += bend;
			let along = way * angle.cos() + self.up * angle.sin();
			let pads = way * angle.sin() - self.up * angle.cos();
			let turned = lie(along, pads) * lie(joint.along, inwards).conjugate();
			let own = before.conjugate() * turned;
			*turn = turn_between(Quat::IDENTITY, joint.above.conjugate() * own * joint.above);
			before = turned;
		}

		turns
	}

	fn each(&self, bends: impl Fn(&Digit) -> [f32; 3]) -> Bends {
		let mut all = Bends::default();

		for digit in &self.digits {
			let axis = digit.way.cross(self.up);
			let bends = digit.joints.iter().zip(bends(digit));

			for ((joint, bend), turn) in bends.zip(&mut all[digit.index]) {
				*turn = joint.above.conjugate() * axis * (bend - joint.bound);
			}
		}

		all
	}
}

impl Grasp {
	const NONE: Self = Self {
		at: Vec3::ZERO,
		turn: Quat::IDENTITY,
		edges: [0.0; 3],
		bends: [[Vec3::ZERO; 3]; 5],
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

	/// Its last two bones with these bends, in the plane of these two directions.
	fn bones(&self, [way, up]: [Vec3; 2], bends: &[f32; 3]) -> [Rod; 2] {
		let (mut at, mut angle) = (self.root, 0.0);
		let mut rods = [Rod::default(); 3];

		for ((joint, bend), rod) in self.joints.iter().zip(bends).zip(&mut rods) {
			angle += bend;
			let along = way * f32::cos(angle) + up * f32::sin(angle);
			let radius = joint.thick / 2.0;
			let next = at + along * joint.length;
			*rod = Rod {
				ends: [at, next - along * radius],
				radius,
			};
			at = next;
		}

		[rods[1], rods[2]]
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

		if is_thumb && self.onto(bar, Vec2::ZERO, radius, 0, -1.0) < THUMB_OUT {
			return self.wrap((bar, radius), -1.0, THUMB_OUT);
		}

		// Cut at a slant, a bar is flatter where the palm is.
		let flat = radius / (slant * slant);
		self.wrap((bar + Vec2::Y * (flat - radius), flat), 1.0, MOST[0])
	}

	/// Around a bar and its radius, which it passes on this `side`: 1 for the
	/// palm's. Its first joint bends no more than `most`.
	fn wrap(&self, (bar, radius): (Vec2, f32), side: f32, most: f32) -> [f32; 3] {
		let (mut at, mut last, mut bends) = (Vec2::ZERO, 0.0, [0.0; 3]);

		for (count, joint) in self.joints.iter().enumerate() {
			let angle = self.onto(bar, at, radius, count, side);
			let bend = std::f32::consts::PI
				- (std::f32::consts::PI - angle + last).rem_euclid(std::f32::consts::TAU);
			let bend = if count == 0 {
				bend.clamp(-MOST_BACK, most)
			} else {
				(bend * side).clamp(0.0, MOST[count]) * side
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
				if beside <= 1.0 {
					beside.max(-1.0).acos() + end.to_angle()
				} else {
					// It does not get there at all, so it keeps nothing off the bar.
					0.0
				}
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

#[cfg(test)]
mod tests {
	use super::*;

	/// A bone of a digit: which way it points along the palm, across it to the
	/// little finger, and out of it, how far it is bent, how long it is, its pad,
	/// and how thick it is.
	type Measured = [f32; 7];

	/// The first three digits of a man's hand, measured from his model. The thumb is
	/// there twice, the second time with its pads on the side of the fingers.
	const THUMB: [Measured; 3] = [
		[0.542, -0.523, 0.657, 0.717, 0.0325, 0.0159, 0.0358],
		[0.602, -0.643, 0.473, -0.224, 0.0338, 0.0101, 0.0195],
		[0.458, -0.74, 0.493, 0.036, 0.0274, 0.0074, 0.0156],
	];
	const ACROSS: [Measured; 3] = [
		[0.542, -0.523, 0.657, 0.717, 0.0325, 0.022, 0.0394],
		[0.602, -0.643, 0.473, -0.224, 0.0338, 0.0098, 0.0193],
		[0.458, -0.74, 0.493, 0.036, 0.0274, 0.0061, 0.0122],
	];
	const INDEX: [Measured; 3] = [
		[0.908, 0.064, 0.413, 0.426, 0.0379, 0.0093, 0.0188],
		[0.905, 0.078, 0.419, 0.006, 0.0243, 0.0075, 0.0152],
		[0.948, 0.139, 0.285, -0.143, 0.0242, 0.0044, 0.0111],
	];
	const MIDDLE: [Measured; 3] = [
		[0.894, 0.124, 0.432, 0.446, 0.0429, 0.0102, 0.0177],
		[0.894, 0.133, 0.428, -0.004, 0.0275, 0.0082, 0.0156],
		[0.953, 0.164, 0.255, -0.185, 0.0259, 0.0048, 0.0113],
	];

	/// That hand in a model that turns each bone by `above`.
	fn hand(above: Quat) -> Palm {
		let digit = |index, root: [f32; 3], bones: [Measured; 3]| {
			let joints = bones.map(|[x, y, z, bound, length, pad, thick]| Joint {
				bone: 0,
				above,
				along: Vec3::new(x, y, z).normalize(),
				bound,
				length,
				pad,
				thick,
			});

			Digit {
				index,
				root: Vec3::from_array(root),
				way: joints[0].along.reject_from_normalized(Vec3::Z).normalize(),
				joints: joints.to_vec(),
			}
		};
		let root = [0.0155, -0.0288, 0.0256];

		Palm {
			fingers: Vec3::X,
			out: Vec3::Z,
			length: 0.0821,
			along: Vec3::X,
			up: Vec3::Z,
			height: 0.0475,
			digits: vec![
				digit(0, root, THUMB),
				digit(1, [0.0758, -0.022, 0.0346], INDEX),
				digit(2, [0.0761, 0.0, 0.0308], MIDDLE),
			],
			thumb: Some(digit(0, root, ACROSS)),
			flat: Grasp::NONE,
			relaxed: Grasp::NONE,
		}
	}

	/// A line through a bone, up to where its round end begins, and half of how
	/// thick it is.
	type Line = (Vec3, Vec3, f32);

	/// The last two bones of a digit with these `bends`.
	fn last_two(digit: &Digit, bends: &[Vec3; 3]) -> [Line; 2] {
		let (mut root, mut turn) = (digit.root, Quat::IDENTITY);
		let bones = std::array::from_fn::<_, 3, _>(|count| {
			let joint = &digit.joints[count];
			turn *= joint.above * rotation(bends[count]) * joint.above.conjugate();
			let from = root;
			let along = turn * joint.along;
			let half = joint.thick / 2.0;
			root += along * joint.length;
			(from, root - along * half, half)
		});

		[bones[1], bones[2]]
	}

	/// How far the skin of one digit is from that of another.
	fn apart(one: &[Line; 2], other: &[Line; 2]) -> f32 {
		let pairs = one
			.iter()
			.flat_map(|one| other.iter().map(move |other| (one, other)));
		let gaps = pairs.map(|(one, other)| {
			let (here, there) = closest_points_segments(one.0, one.1, other.0, other.1);
			here.distance(there) - one.2 - other.2
		});
		gaps.fold(f32::INFINITY, f32::min)
	}

	#[test]
	fn a_thumb_closes_against_what_is_between_it_and_the_fingers() {
		for radius in [0.02, 0.025, 0.03] {
			let hand = hand(Quat::IDENTITY);
			let grip = hand.grip(radius);
			let thumb = hand.thumb.as_ref().unwrap();
			let bones = last_two(thumb, &grip.bends[0]);
			let (one, other) = (grip.at - Vec3::Y, grip.at + Vec3::Y);

			for (bone, joint) in bones.iter().zip(&thumb.joints[1..]) {
				let (here, there) = closest_points_segments(bone.0, bone.1, one, other);
				let over = here.distance(there) - radius - joint.pad;
				assert!(
					(-0.005..0.001).contains(&over),
					"it is {over} over {radius} m"
				);
			}

			// Between the first two fingers, on the side of the wrist.
			let [_, (from, tip, _)] = bones;
			assert!((-0.022..0.0).contains(&tip.y), "it ends at {tip}");
			assert!(from.x < grip.at.x, "it starts at {from}");
		}
	}

	#[test]
	fn a_thumb_lies_on_the_fingers_around_a_handle() {
		for radius in [0.008, 0.01, 0.012, 0.015, 0.018] {
			let hand = hand(Quat::IDENTITY);
			let bends = hand.grip(radius).bends;
			let thumb = last_two(hand.thumb.as_ref().unwrap(), &bends[0]);
			let gaps = [1, 2].map(|finger| {
				let finger = &hand.digits[finger];
				apart(&thumb, &last_two(finger, &bends[finger.index]))
			});
			let gap = gaps[0].min(gaps[1]);
			assert!(
				(-0.001..0.003).contains(&gap),
				"it is {gap} m from them on {radius} m"
			);
		}
	}

	#[test]
	fn how_a_model_turns_its_bones_changes_nothing() {
		let above = Quat::from_rotation_x(0.7) * Quat::from_rotation_z(2.0);
		let (plain, turned) = (hand(Quat::IDENTITY), hand(above));
		let same = |plain: Bends, turned: Bends| {
			let mut bends = plain.iter().flatten().zip(turned.iter().flatten());
			bends.all(|(bend, turned)| bend.distance(above * *turned) < 1.0e-4)
		};
		assert!(same(plain.flat_bends(), turned.flat_bends()));

		// On the fingers, across from them, and beside them.
		for radius in [0.012, 0.025, 0.05] {
			let (plain, turned) = (plain.grip(radius), turned.grip(radius));
			assert!(same(plain.bends, turned.bends), "on {radius} m");
		}
	}

	/// Says that a digit bends no further than a finger does, around a bar with this
	/// `radius` that is close to its root.
	fn assert_bends_like_a_finger(digit: &Digit, radius: f32) {
		const CLOSE: Vec2 = Vec2::new(0.02, 0.012);

		for side in [-1.0, 1.0] {
			let bends = digit.wrap((CLOSE + Vec2::Y * radius, radius), side, 1.0);
			let what = format!("{} {side} on {radius} m: {bends:?}", digit.index);
			assert!((-MOST_BACK..=1.0).contains(&bends[0]), "{what}");
			let mut others = bends.iter().zip(MOST).skip(1);
			assert!(
				others.all(|(bend, most)| (0.0..=most).contains(&(bend * side))),
				"{what}"
			);
		}
	}

	#[test]
	fn no_joint_goes_further_than_a_finger_does() {
		let hand = hand(Quat::IDENTITY);

		for digit in hand.digits.iter().chain(&hand.thumb) {
			for radius in [0.001, 0.01, 0.1] {
				assert_bends_like_a_finger(digit, radius);
			}
		}
	}
}
