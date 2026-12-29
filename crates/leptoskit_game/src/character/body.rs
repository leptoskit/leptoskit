//! A model's skeleton, as a [`Character`](super::Character) moves it.

use std::borrow::Cow;
use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

use crate::Error;

/// What a model calls the bones a [`Character`](super::Character) has to know
/// by role. Every other bone is found from these.
///
/// The default is the naming of Unreal and of Quaternius's free characters:
/// `pelvis`, `thigh_l`, `calf_l`, `foot_l`, `ball_l`, and the same with `_r`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyNames {
	/// The bone the whole body hangs from.
	pub hips: Cow<'static, str>,
	/// The left leg, then the right.
	pub legs: [LegNames; 2],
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

		Self {
			hips: Cow::Borrowed("pelvis"),
			legs: [
				leg("thigh_l", "calf_l", "foot_l", "ball_l"),
				leg("thigh_r", "calf_r", "foot_r", "ball_r"),
			],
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
}

/// The bones of one leg, by their index in [`Body::bones`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Leg {
	pub thigh: usize,
	pub calf: usize,
	pub foot: usize,
	pub toes: usize,
}

/// A model's skeleton: its bones, and which of them are the hips and legs.
///
/// Build one for each model and share it between the characters that wear it.
/// The model stands on the ground at `y = 0` and faces `+Z`, as glTF asks.
///
/// Bones turn, and only the hips also move. Bones keep the lengths the model
/// gives them, so one [`Motion`](super::Motion) fits an adult and a child.
#[derive(Debug)]
pub struct Body {
	pub(super) asset: Arc<Asset>,
	pub(super) bones: Vec<Bone>,
	/// Left, then right. `None` when the model has no legs by these names.
	pub(super) legs: Option<[Leg; 2]>,
	/// From the model's space to the one the hips sit in.
	pub(super) below_hips: Mat4,
	/// The turn of [`Self::below_hips`].
	pub(super) below_turn: Quat,
	/// How many metres a unit inside the skeleton is. A file made in
	/// centimetres scales its skeleton down from above the hips.
	pub(super) unit: f32,
	/// The hips at rest, in the model's space.
	pub(super) hips_at: Vec3,
	pub(super) hips_turn: Quat,
	/// From the hip joint to the ankle, in metres: the size motions are scaled
	/// by.
	pub(super) leg_length: f32,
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

		let mut above_hips = Mat4::IDENTITY;
		let mut above = parts[hips].parent;

		while let Some(part) = above {
			above_hips = parts[part].rest.to_matrix() * above_hips;
			above = parts[part].parent;
		}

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
			});
			ahead.extend(
				children[part]
					.iter()
					.rev()
					.map(|child| (*child, Some(bone))),
			);
		}

		let (_, above_turn, _) = above_hips.to_scale_rotation_translation();
		let hips_rest = bones[0].rest;
		let mut body = Self {
			asset: Arc::clone(model),
			legs: find_legs(&bones, names),
			bones,
			below_hips: above_hips.inverse(),
			below_turn: above_turn.conjugate(),
			unit: above_hips.determinant().abs().cbrt(),
			hips_at: above_hips.transform_point3(hips_rest.translation),
			hips_turn: (above_turn * hips_rest.rotation).normalize(),
			leg_length: 0.0,
		};
		body.leg_length = body.measure_leg();

		Ok(body)
	}

	/// The model this skeleton belongs to.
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

	pub(super) fn bone_named(&self, name: &str) -> Option<usize> {
		self.bones.iter().position(|bone| bone.name == name)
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

/// Both legs, when every bone of both is there and hangs from the one before.
fn find_legs(bones: &[Bone], names: &BodyNames) -> Option<[Leg; 2]> {
	let find = |name: &str| bones.iter().position(|bone| bone.name == name);
	let leg = |names: &LegNames| {
		let leg = Leg {
			thigh: find(&names.thigh)?,
			calf: find(&names.calf)?,
			foot: find(&names.foot)?,
			toes: find(&names.toes)?,
		};
		let chained = bones[leg.calf].parent == Some(leg.thigh)
			&& bones[leg.foot].parent == Some(leg.calf)
			&& bones[leg.toes].parent == Some(leg.foot);

		chained.then_some(leg)
	};

	Some([leg(&names.legs[0])?, leg(&names.legs[1])?])
}
