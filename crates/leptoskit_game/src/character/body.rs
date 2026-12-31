//! A model's skeleton, as a [`Character`](super::Character) moves it.

use std::borrow::Cow;
use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

use super::arm::Arms;
use super::face;
use super::face::Cap;
use super::face::Lids;
use super::face::Shape;
use super::face::ShapeCap;
use super::gaze::Sight;
use super::idle::Shoulder;
use super::idle::Upper;
use super::level::Level;
use super::pose::Pose;
use super::sole::Sole;
use super::voice::Lips;
use crate::Error;

/// What a model calls the bones a [`Character`](super::Character) has to know
/// by role. Every other bone is found from these.
///
/// The default is the naming of Unreal and of Quaternius's free characters:
/// `pelvis`, `thigh_l`, `calf_l`, `foot_l`, `ball_l`, and the same with `_r`.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyNames {
	/// The bone the whole body hangs from.
	pub hips: Cow<'static, str>,
	/// The left leg, then the right.
	pub legs: [LegNames; 2],
	/// The back, from the hips up. This and the next four are what someone who
	/// stands moves by themselves, and what they turn to look at something: see
	/// [`Character::set_idle_motion`](super::Character::set_idle_motion) and
	/// [`Character::look_at`](super::Character::look_at). Those the model does
	/// not have are passed over, and capitals make no difference in their names.
	pub spine: Vec<Cow<'static, str>>,
	/// The collarbones: what the left arm hangs from, then the right.
	pub shoulders: [Cow<'static, str>; 2],
	/// The left arm, then the right, for
	/// [`Character::reach_for`](super::Character::reach_for).
	pub arms: [ArmNames; 2],
	/// From the chest up, without the head.
	pub neck: Vec<Cow<'static, str>>,
	/// The bone that carries the face.
	pub head: Cow<'static, str>,
	/// The left eye, then the right. Their lids follow them by the shapes
	/// `eyeLookUpLeft`, `eyeLookDownLeft`, and the same on the right. In a model
	/// without these bones, those shapes and `eyeLookInLeft` and `eyeLookOutLeft`
	/// turn the eyes themselves.
	pub eyes: [Cow<'static, str>; 2],
	/// The bones that even out how the skin of a limb turns. Those the model
	/// does not have are passed over.
	pub twists: Vec<TwistNames>,
	/// What the face never does. The default keeps the eyes of a person
	/// believable: eyes that open wide do it by half at most, less the further
	/// they look up, and not at all with a round open mouth. Leave this empty
	/// for a cartoon.
	pub caps: Vec<ShapeCap>,
	/// The least weight a shape of the face is drawn with. Nobody can see less
	/// than the default of 0.005, but it takes the GPU as long as a whole one. A
	/// recorded face has a little of nearly every shape, so raise this if many
	/// of those are close to the camera at once. Shapes that move clothes or the
	/// body rather than the head are drawn at any weight.
	pub faintest_shape: f32,
}

/// A helper bone in a limb. No motion moves it: it takes a share of the roll
/// at one end of the limb, so that the skin does not wring like a cloth.
#[derive(Clone, Debug, PartialEq)]
pub struct TwistNames {
	/// The helper, which hangs from the limb it is in.
	pub bone: Cow<'static, str>,
	/// The bone whose roll it shares: the limb itself, for a helper near the
	/// shoulder or the hip, or the hand or foot at its end.
	pub follows: Cow<'static, str>,
	/// How much of that roll the skin around the helper makes, from 0 to 1.
	pub share: f32,
}

impl TwistNames {
	/// `bone` makes `share` of the roll of `follows`.
	#[must_use]
	pub fn new(
		bone: impl Into<Cow<'static, str>>,
		follows: impl Into<Cow<'static, str>>,
		share: f32,
	) -> Self {
		Self {
			bone: bone.into(),
			follows: follows.into(),
			share,
		}
	}
}

/// What a model calls the bones of one arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmNames {
	/// From the shoulder to the elbow.
	pub upper: Cow<'static, str>,
	/// From the elbow to the wrist.
	pub fore: Cow<'static, str>,
	/// The palm, which bends at the wrist.
	pub hand: Cow<'static, str>,
	/// The thumb, then the fingers from the index to the little one, each from
	/// the palm to its tip. Those the model does not have are passed over.
	pub fingers: [[Cow<'static, str>; 3]; 5],
}

/// What a model calls the bones of one leg.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegNames {
	/// From the hip to the knee.
	pub thigh: Cow<'static, str>,
	/// From the knee to the ankle.
	pub calf: Cow<'static, str>,
	/// From the ankle to the ball of the foot.
	pub foot: Cow<'static, str>,
	/// The toes, which bend at the ball of the foot.
	pub toes: Cow<'static, str>,
}

impl Default for BodyNames {
	fn default() -> Self {
		let leg = |thigh, calf, foot, toes| LegNames {
			thigh: Cow::Borrowed(thigh),
			calf: Cow::Borrowed(calf),
			foot: Cow::Borrowed(foot),
			toes: Cow::Borrowed(toes),
		};

		let arm = |side: &str| ArmNames {
			upper: format!("upperarm_{side}").into(),
			fore: format!("lowerarm_{side}").into(),
			hand: format!("hand_{side}").into(),
			fingers: ["thumb", "index", "middle", "ring", "pinky"].map(|finger| {
				["01", "02", "03"].map(|joint| format!("{finger}_{joint}_{side}").into())
			}),
		};

		Self {
			hips: Cow::Borrowed("pelvis"),
			legs: [
				leg("thigh_l", "calf_l", "foot_l", "ball_l"),
				leg("thigh_r", "calf_r", "foot_r", "ball_r"),
			],
			spine: ["spine_01", "spine_02", "spine_03", "spine_04", "spine_05"]
				.map(Cow::Borrowed)
				.into(),
			shoulders: ["clavicle_l", "clavicle_r"].map(Cow::Borrowed),
			arms: ["l", "r"].map(arm),
			neck: ["neck_01", "neck_02"].map(Cow::Borrowed).into(),
			head: Cow::Borrowed("head"),
			eyes: ["eye_l", "eye_r"].map(Cow::Borrowed),
			twists: ["l", "r"]
				.into_iter()
				.flat_map(|side| {
					[
						("upperarm", "upperarm", 0.25),
						("lowerarm", "hand", 0.65),
						("thigh", "thigh", 0.25),
						("calf", "foot", 0.4),
					]
					.map(|(limb, follows, share)| {
						TwistNames::new(
							format!("{limb}_twist_01_{side}"),
							format!("{follows}_{side}"),
							share,
						)
					})
				})
				.collect(),
			caps: ShapeCap::of_eyes(),
			faintest_shape: 0.005,
		}
	}
}

/// One bone, in the order poses store them: every bone after its parent.
#[derive(Clone, Debug)]
pub(super) struct Bone {
	/// Its index in [`Asset::parts`].
	pub part: usize,
	pub name: String,
	/// The bone it hangs from. The hips, bone 0, have none.
	pub parent: Option<usize>,
	/// Where it sits in its parent, and its turn at rest.
	pub rest: PartPose,
	/// Its turn in the pose the model was made in.
	pub bound: Quat,
}

/// The bones of one leg, by their index in [`Body::bones`], and its shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Leg {
	pub thigh: usize,
	pub calf: usize,
	pub foot: usize,
	pub toes: usize,
	/// The axis the knee bends about, forwards, in the space of the thigh.
	pub hinge: Vec3,
	pub sole: Sole,
}

/// A bone that evens out how the skin of a limb turns, and what it follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Twist {
	pub bone: usize,
	/// The bone whose roll it shares.
	pub follows: usize,
	/// The limb's own direction, in the space of the limb.
	pub axis: Vec3,
	/// How much of that roll it adds to the limb's.
	pub share: f32,
}

/// A model's skeleton: its bones, and which of them are the hips and legs.
///
/// Build one for each model and share it between the characters that wear it.
/// The model stands on the ground at `y = 0` and faces `+Z`, as glTF asks. What
/// counts is the pose its skin was put on in, so a file may be saved sitting
/// down.
///
/// Bones turn, and only the hips also move. Bones keep the lengths the model
/// gives them, so one [`Motion`](super::Motion) fits an adult and a child.
#[derive(Debug)]
pub struct Body {
	pub(super) asset: Arc<Asset>,
	pub(super) bones: Vec<Bone>,
	/// What each of the model's parts hangs from.
	pub(super) parents: Vec<Option<usize>>,
	/// Left, then right. `None` when the model has no legs by these names.
	pub(super) legs: Option<[Leg; 2]>,
	pub(super) twists: Vec<Twist>,
	pub(super) upper: Upper,
	/// What it looks with. `None` for a body without a head.
	pub(super) sight: Option<Sight>,
	/// What it reaches with. `None` until the rest is measured.
	pub(super) arms: Option<Arms>,
	/// What its face can do, and its clothes.
	pub(super) shapes: Vec<Shape>,
	/// The lids of its eyes, the left one's first.
	pub(super) lids: [Lids; 2],
	pub(super) lips: Lips,
	pub(super) caps: Vec<Cap>,
	pub(super) faintest_shape: f32,
	/// From the model's space to the one the hips sit in.
	pub(super) below_hips: Mat4,
	/// The turn of [`Self::below_hips`].
	pub(super) below_turn: Quat,
	/// How many metres a unit inside the skeleton is. A file made in
	/// centimetres scales its skeleton down from above the hips.
	pub(super) unit: f32,
	/// The hips of the upright model, in its own space.
	pub(super) hips_at: Vec3,
	pub(super) hips_turn: Quat,
	/// From the hip joint to the ankle, in metres: the size motions are scaled
	/// by.
	pub(super) leg_length: f32,
	/// The other models it is drawn as, the finest first.
	pub(super) levels: Vec<Level>,
	/// How high it is while it stands, in metres. 0 without levels, which are
	/// chosen by it.
	pub(super) height: f32,
}

impl Body {
	/// Reads the skeleton of a model that uses the default [`BodyNames`].
	pub fn new(model: &Arc<Asset>) -> Result<Self, Error> {
		Self::with_names(model, &BodyNames::default())
	}

	/// Reads the skeleton of a model that has its own names for its bones.
	///
	/// Fails when no bone has the name of the hips. A body without the legs
	/// still moves, but its feet are not held to the ground.
	pub fn with_names(model: &Arc<Asset>, names: &BodyNames) -> Result<Self, Error> {
		let parts: Vec<_> = model.parts().collect();
		let hips = parts
			.iter()
			.position(|part| part.name == names.hips)
			.ok_or_else(|| {
				Error::Character(format!(
					"the model has no bone named {:?} for its hips; it has {:?}",
					names.hips,
					parts.iter().map(|part| part.name).collect::<Vec<_>>()
				))
			})?;

		let bound = model.bind_pose();
		let above: Vec<usize> =
			std::iter::successors(parts[hips].parent, |part| parts[*part].parent).collect();
		let place = |local: &dyn Fn(usize) -> PartPose| {
			let above = above.iter().map(|part| local(*part).to_matrix());
			above.fold(Mat4::IDENTITY, |below, above| above * below)
		};
		let above_hips = place(&|part| parts[part].rest);
		let hips_bound = place(&|part| bound[part]) * bound[hips].to_matrix();

		let mut children = vec![Vec::new(); parts.len()];

		for (index, part) in parts.iter().enumerate() {
			if let Some(parent) = part.parent {
				children[parent].push(index);
			}
		}

		let mut bones: Vec<Bone> = Vec::new();
		let mut ahead = vec![(hips, None)];

		while let Some((part, parent)) = ahead.pop() {
			let bone = bones.len();
			bones.push(Bone {
				part,
				name: parts[part].name.to_owned(),
				parent,
				rest: parts[part].rest,
				bound: bound[part].rotation,
			});
			ahead.extend(
				children[part]
					.iter()
					.rev()
					.map(|child| (*child, Some(bone))),
			);
		}

		let (_, above_turn, _) = above_hips.to_scale_rotation_translation();
		let (_, hips_turn, hips_at) = hips_bound.to_scale_rotation_translation();
		let head = find_bone(&bones, &names.head);
		let shapes = face::shapes(model, head.map(|head| bones[head].part));
		let upper = find_upper(&bones, &shapes, names);
		let mut body = Self {
			asset: Arc::clone(model),
			parents: parts.iter().map(|part| part.parent).collect(),
			legs: find_legs(&bones, names),
			twists: names
				.twists
				.iter()
				.filter_map(|twist| find_twist(&bones, twist))
				.collect(),
			lips: Lips::find(&shapes),
			lids: Lids::both(&shapes, upper.eyes.len() == 2),
			upper,
			sight: None,
			arms: None,
			caps: names
				.caps
				.iter()
				.filter_map(|cap| Cap::find(&shapes, cap))
				.collect(),
			faintest_shape: names.faintest_shape,
			shapes,
			bones,
			below_hips: above_hips.inverse(),
			below_turn: above_turn.conjugate(),
			unit: above_hips.determinant().abs().cbrt(),
			hips_at,
			hips_turn: hips_turn.normalize(),
			leg_length: 0.0,
			levels: Vec::new(),
			height: 0.0,
		};
		body.leg_length = body.measure_leg();
		body.measure_feet();
		body.sight = head.map(|head| Sight::measure(&body, head));
		body.arms = Some(Arms::measure(&body, names));

		Ok(body)
	}

	/// The model this skeleton belongs to: the finest of its
	/// [levels](Self::with_level).
	#[must_use]
	pub const fn model(&self) -> &Arc<Asset> {
		&self.asset
	}

	/// The names of the bones, the hips first and each after its parent.
	pub fn bone_names(&self) -> impl ExactSizeIterator<Item = &str> {
		self.bones.iter().map(|bone| bone.name.as_str())
	}

	/// How long the legs are from hip to ankle, in metres. A body without
	/// known legs gives the height of its hips.
	#[must_use]
	pub const fn leg_length(&self) -> f32 {
		self.leg_length
	}

	/// How the bone at `index` was turned while the model stood upright.
	pub(super) fn upright_turn(&self, index: usize) -> Quat {
		let below = std::iter::successors(Some(index), |bone| self.bones[*bone].parent);
		let turns = below.map(|bone| match bone {
			0 => self.hips_turn,
			bone => self.bones[bone].bound,
		});

		turns.fold(Quat::IDENTITY, |below, turn| turn * below)
	}

	pub(super) fn bone_named(&self, name: &str) -> Option<usize> {
		self.bones.iter().position(|bone| bone.name == name)
	}

	pub(super) fn shape_named(&self, name: &str) -> Option<usize> {
		face::find(&self.shapes, name)
	}

	/// Works out how the knees bend and where the feet meet the ground, from a
	/// model that stands upright and faces `+Z`.
	fn measure_feet(&mut self) {
		let Some(mut legs) = self.legs else {
			return;
		};
		let [upright, rest] = [Pose::upright(self), Pose::rest(self)];

		for leg in &mut legs {
			let place = |bone| upright.bone_to_model(self, bone);
			// The skin of a bone, which the model gives at rest.
			let skin = |bone: usize| {
				let stand_up = place(bone) * rest.bone_to_model(self, bone).inverse();
				let skin = self.asset.part_points(self.bones[bone].part).into_iter();
				skin.map(|point| stand_up.transform_point3(point)).collect()
			};
			let (_, turn, hip) = place(leg.thigh).to_scale_rotation_translation();
			let knee = place(leg.calf).w_axis.truncate();
			let across = Vec3::X.reject_from((knee - hip).normalize_or(Vec3::NEG_Y));
			leg.hinge = turn.conjugate() * across.normalize_or(Vec3::X);
			leg.sole = Sole::measure(
				[leg.foot, leg.toes].map(|bone| (place(bone), skin(bone))),
				self.leg_length,
			);
		}

		self.legs = Some(legs);
	}

	fn measure_leg(&self) -> f32 {
		let length = self.legs.map(|legs| {
			let lengths = legs.map(|leg| {
				let reach = |bone: usize| self.bones[bone].rest.translation.length();
				(reach(leg.calf) + reach(leg.foot)) * self.unit
			});
			f32::midpoint(lengths[0], lengths[1])
		});

		length
			.filter(|length| *length > 1.0e-3)
			.unwrap_or_else(|| self.hips_at.y.abs().max(1.0e-3))
	}
}

/// A helper bone, when the model has it and it hangs from the limb it follows
/// or from the one that ends there.
fn find_twist(bones: &[Bone], names: &TwistNames) -> Option<Twist> {
	let find = |name: &str| bones.iter().position(|bone| bone.name == name);
	let bone = find(&names.bone)?;
	let follows = find(&names.follows)?;
	let limb = bones[bone].parent?;
	let (end, share) = if limb == follows {
		// The limb's far end: whatever hangs from it furthest off.
		let far = |bone: &&Bone| bone.rest.translation.length_squared();
		let children = bones.iter().filter(|bone| bone.parent == Some(limb));
		let end = children.max_by(|a, b| far(a).total_cmp(&far(b)))?;

		// The helper turns with the limb, so it has to turn back.
		(end, names.share - 1.0)
	} else {
		(&bones[follows], names.share)
	};

	if end.parent != Some(limb) {
		return None;
	}

	Some(Twist {
		bone,
		follows,
		axis: end.rest.translation.try_normalize()?,
		share,
	})
}

/// The bone called `name`, in capitals or not.
fn find_bone(bones: &[Bone], name: &str) -> Option<usize> {
	bones
		.iter()
		.position(|bone| bone.name.eq_ignore_ascii_case(name))
}

/// What there is of the bones over the hips, and what turns the eyes.
fn find_upper(bones: &[Bone], shapes: &[Shape], names: &BodyNames) -> Upper {
	let find = |name: &Cow<'static, str>| find_bone(bones, name);
	let shoulder = |bone: usize| Shoulder {
		bone,
		carries: (0..bones.len())
			.filter(|child| bones[*child].parent == Some(bone))
			.collect(),
	};
	let [left, right] = names.shoulders.each_ref().map(find);
	let eyes: Vec<usize> = names.eyes.iter().filter_map(find).collect();
	let looks = if eyes.is_empty() {
		face::looks(shapes)
	} else {
		Vec::new()
	};

	Upper {
		spine: names.spine.iter().filter_map(find).collect(),
		shoulders: left
			.zip(right)
			.map(|pair| <[usize; 2]>::from(pair).map(shoulder)),
		neck: names
			.neck
			.iter()
			.chain([&names.head])
			.filter_map(find)
			.collect(),
		eyes,
		looks,
	}
}

/// Both legs, when every bone of both is there and hangs from the one before.
fn find_legs(bones: &[Bone], names: &BodyNames) -> Option<[Leg; 2]> {
	let find = |name: &str| bones.iter().position(|bone| bone.name == name);
	let leg = |names: &LegNames| {
		let leg = Leg {
			thigh: find(&names.thigh)?,
			calf: find(&names.calf)?,
			foot: find(&names.foot)?,
			toes: find(&names.toes)?,
			hinge: Vec3::X,
			sole: Sole::default(),
		};
		let chained = bones[leg.calf].parent == Some(leg.thigh)
			&& bones[leg.foot].parent == Some(leg.calf)
			&& bones[leg.toes].parent == Some(leg.foot);

		chained.then_some(leg)
	};

	Some([leg(&names.legs[0])?, leg(&names.legs[1])?])
}
