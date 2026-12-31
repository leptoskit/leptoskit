//! The levels of detail that a [`Body`] is drawn in.
//!
//! A level is another model of the same skeleton. Only the picture knows of it:
//! a character is worked out on the body's own model, however it is drawn, so
//! nothing that goes on can notice when that changes.

use std::sync::Arc;

use glam::Mat4;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;

use super::body::Body;
use super::face;
use super::face::Shape;
use super::gaze::Sight;
use super::pose::Pose;
use crate::Error;

/// How much larger than where a level begins someone has to be for the finer one
/// to come back. Someone who sways at the border would change all the time.
const COMES_BACK: f32 = 1.1;
/// How much larger than where a level without a face begins the one before it
/// lets go of its own, softly. Whoever smiles would stop at once.
const FACE_GOES: f32 = 1.2;
/// How far apart a bone may be from the same one in another level, in metres,
/// and how far turned, in radians.
const SAME_PLACE: f32 = 1.0e-3;
const SAME_TURN: f32 = 1.0e-2;

/// A model that is drawn in place of the body's own while it is small.
#[derive(Debug)]
pub(super) struct Level {
	pub asset: Arc<Asset>,
	/// It is drawn from this share of the picture's height down.
	below: f32,
	/// Its part for each of [`Body::bones`]. `None` for one it does without.
	parts: Vec<Option<usize>>,
	/// What it has of each of [`Body::shapes`].
	shapes: Vec<LevelShape>,
	/// Whether it has any shape of the face.
	has_face: bool,
}

/// A shape of the body in one of its levels.
#[derive(Debug, Default)]
struct LevelShape {
	/// Its places in [`Asset::morph_targets`]. None if the level lacks it.
	targets: Vec<usize>,
	rest: f32,
}

impl Body {
	/// Draws `model` for everyone with this body who takes less than `share` of
	/// the picture's height: the same person with fewer triangles. Give the
	/// finest level first, and then each smaller share.
	///
	/// ```
	/// use std::sync::Arc;
	///
	/// use leptoskit_game::Body;
	/// use leptoskit_game::leptoskit_3d::Asset;
	///
	/// /// A person in four levels, from 80,000 triangles down to 2,500.
	/// fn person(levels: &[Arc<Asset>; 4]) -> Result<Body, leptoskit_game::Error> {
	/// 	let [finest, fine, coarse, coarsest] = levels;
	///
	/// 	// A grown person fills the picture from 2 m, a third of it from 6 m, and
	/// 	// a tenth from 20 m.
	/// 	Body::new(finest)?
	/// 		.with_level(fine, 1.0)?
	/// 		.with_level(coarse, 1.0 / 3.0)?
	/// 		.with_level(coarsest, 0.1)
	/// }
	/// ```
	///
	/// Nothing else changes. The [`Mesh3d`](crate::Mesh3d) keeps the body's own
	/// model, and the picture takes the level that suits how large each character
	/// is in it, also through a telescope. A character moves on the body's own
	/// model all along. So whatever plays, reaches, looks, or is carried goes on
	/// as if there were no levels, and the same steps give the same poses
	/// wherever the camera is.
	///
	/// A share counts for someone who stands, whether they do or not, and for how
	/// large they are where they are closest to the camera. The finer level comes
	/// back a tenth above it, so nobody at the border flickers.
	///
	/// The first frame that draws someone puts all of their levels on the GPU, so
	/// it takes as long as it ever did, and later ones do not stop for one.
	/// Pictures that the files share are there once.
	///
	/// A level has the body's skeleton: bones of the same names, in the same
	/// places. It may do without some, such as those of the fingers. Shapes go by
	/// their names too. A face that the next level does not have fades before that
	/// one comes. A shape that moves clothes does not, so it belongs in every
	/// level.
	///
	/// Fails when the skeletons do not match, and names the bone that differs.
	/// Fails as well when `share` is not less than that of the level before.
	pub fn with_level(mut self, model: &Arc<Asset>, share: f32) -> Result<Self, Error> {
		let before = self
			.levels
			.last()
			.map_or(f32::INFINITY, |level| level.below);

		if !(share > 0.0 && share < before) {
			return Err(Error::Character(format!(
				"a level below {share} of the picture's height cannot follow one below {before}; \
				 give the finest first, and each smaller share after it"
			)));
		}

		if self.levels.is_empty() {
			self.height = self.measure_height();
		}

		let parts = self.find_parts(model)?;
		let shapes = self.find_shapes(model);
		let mut faces = self.shapes.iter().zip(&shapes);
		self.levels.push(Level {
			asset: Arc::clone(model),
			below: share,
			has_face: faces.any(|(own, shape)| own.is_on_head && !shape.targets.is_empty()),
			parts,
			shapes,
		});

		Ok(self)
	}

	/// The model of level `level`. 0 is the body's own.
	pub(super) fn model_of(&self, level: usize) -> &Arc<Asset> {
		level
			.checked_sub(1)
			.map_or(&self.asset, |level| &self.levels[level].asset)
	}

	/// The models of all levels, or none when there is only the body's own.
	pub(super) fn all_models(&self) -> impl Iterator<Item = &Arc<Asset>> {
		let own = (!self.levels.is_empty()).then_some(&self.asset);
		own.into_iter()
			.chain(self.levels.iter().map(|level| &level.asset))
	}

	/// The level to draw for someone who takes `share` of the picture's height,
	/// and who is drawn as `shown`.
	pub(super) fn level_for(&self, share: f32, shown: &Arc<Asset>) -> usize {
		let is_shown = |level: &Level| Arc::ptr_eq(&level.asset, shown);
		let last = self.levels.iter().position(is_shown);
		let last = last.map_or(0, |index| index + 1);
		let levels = self.levels.iter().enumerate();

		levels
			.filter(|(index, level)| {
				let room = if *index < last { COMES_BACK } else { 1.0 };
				share < level.below * room
			})
			.count()
	}

	/// Whether the face of someone in this `level` shows, who takes `share` of
	/// the picture's height.
	pub(super) fn shows_face(&self, level: usize, share: f32) -> bool {
		let own = level.checked_sub(1).map(|level| &self.levels[level]);
		let next = self.levels.get(level).filter(|next| !next.has_face);

		own.is_none_or(|own| own.has_face)
			&& next.is_none_or(|next| share >= next.below * FACE_GOES)
	}

	/// The part that is the bone at `index` in this level, if it has one.
	pub(super) fn part_in(&self, level: usize, index: usize) -> Option<usize> {
		match level.checked_sub(1) {
			Some(level) => self.levels[level].parts[index],
			None => Some(self.bones[index].part),
		}
	}

	/// The morph targets of the shape at `index` in this level, and its weight
	/// at rest.
	pub(super) fn shape_in(&self, level: usize, index: usize) -> (&[usize], f32) {
		if let Some(level) = level.checked_sub(1) {
			let shape = &self.levels[level].shapes[index];
			(&shape.targets, shape.rest)
		} else {
			let shape = &self.shapes[index];
			(&shape.targets, shape.rest)
		}
	}

	/// How high the body is while it stands: the top of its head, or of whatever
	/// bone is the highest.
	fn measure_height(&self) -> f32 {
		let [upright, rest] = [Pose::upright(self), Pose::rest(self)];
		let bones = 0..self.bones.len();
		let highest = bones
			.max_by(|one, other| {
				let height = |bone: &usize| upright.place_of(self, *bone).y;
				height(one).total_cmp(&height(other))
			})
			.unwrap_or(0);
		let head = self.sight.as_ref().map_or(highest, Sight::head);
		let stand_up = upright.bone_to_model(self, head) * rest.bone_to_model(self, head).inverse();
		let skin = self.asset.part_points(self.bones[head].part);
		let skin = skin
			.into_iter()
			.map(|point| stand_up.transform_point3(point).y);

		skin.fold(upright.place_of(self, highest).y, f32::max)
			.max(self.leg_length)
	}

	/// The part of `model` for each of the body's bones, if every bone it has is
	/// one of those, and where that is.
	fn find_parts(&self, model: &Arc<Asset>) -> Result<Vec<Option<usize>>, Error> {
		let refuse =
			|what: String| Error::Character(format!("a level has another skeleton: {what}"));
		let own = Skeleton::of(&self.asset);
		let other = Skeleton::of(model);
		let hips = &self.bones[0].name;
		let start = other
			.names
			.iter()
			.position(|name| name == hips)
			.ok_or_else(|| refuse(format!("it has no {hips:?} for its hips")))?;

		if !is_near(own.above(self.bones[0].part), other.above(start), self.unit) {
			return Err(refuse(format!("its {hips:?} hangs from another place")));
		}

		let mut parts = vec![None; self.bones.len()];
		let mut ahead = vec![(start, None)];

		while let Some((part, parent)) = ahead.pop() {
			let name = &other.names[part];
			let mut bones = self.bones.iter().enumerate();
			let bone = bones.find(|(_, bone)| bone.name == *name && bone.parent == parent);

			let Some((index, bone)) = bone else {
				let known = self
					.bone_named(name)
					.and_then(|bone| self.bones[bone].parent);

				return Err(refuse(known.map_or_else(
					|| format!("the body has no bone named {name:?}"),
					|known| {
						format!(
							"its {name:?} hangs from {:?}, and that of the body from {:?}",
							parent.map_or("", |parent: usize| &self.bones[parent].name),
							self.bones[known].name
						)
					},
				)));
			};

			if let Some(what) = difference(own.bound[bone.part], other.bound[part], self.unit) {
				return Err(refuse(format!("its {name:?} {what} the body's")));
			}

			parts[index] = Some(part);
			ahead.extend(other.children(part).map(|child| (child, Some(index))));
		}

		Ok(parts)
	}

	/// What `model` has of each of the body's shapes.
	fn find_shapes(&self, model: &Asset) -> Vec<LevelShape> {
		let mut shapes = face::shapes(model, None);
		let named = |own: &Shape| {
			let shape = face::find(&shapes, &own.name)?;
			let shape = &mut shapes[shape];
			Some(LevelShape {
				targets: std::mem::take(&mut shape.targets),
				rest: shape.rest,
			})
		};

		self.shapes
			.iter()
			.map(named)
			.map(Option::unwrap_or_default)
			.collect()
	}
}

/// The parts of a model, to compare them with those of another.
struct Skeleton {
	names: Vec<String>,
	parents: Vec<Option<usize>>,
	rest: Vec<PartPose>,
	/// Where they were when the skin was put on.
	bound: Vec<PartPose>,
}

impl Skeleton {
	fn of(model: &Asset) -> Self {
		Self {
			names: model.parts().map(|part| part.name.to_owned()).collect(),
			parents: model.parts().map(|part| part.parent).collect(),
			rest: model.parts().map(|part| part.rest).collect(),
			bound: model.bind_pose(),
		}
	}

	fn children(&self, part: usize) -> impl Iterator<Item = usize> {
		let parents = self.parents.iter().enumerate();
		parents
			.filter(move |(_, parent)| **parent == Some(part))
			.map(|(child, _)| child)
	}

	/// From the space that `part` sits in to that of the model. No pose moves what
	/// the hips hang from, so that is always at rest.
	fn above(&self, part: usize) -> Mat4 {
		let above = std::iter::successors(self.parents[part], |part| self.parents[*part]);
		above.fold(Mat4::IDENTITY, |below, part| {
			self.rest[part].to_matrix() * below
		})
	}
}

/// How the place of a bone differs from `own`, where a unit is so many metres.
fn difference(own: PartPose, other: PartPose, unit: f32) -> Option<String> {
	let away = own.translation.distance(other.translation) * unit;
	let turned = own.rotation.angle_between(other.rotation);

	if away > SAME_PLACE {
		Some(format!("is {:.1} cm from", away * 100.0))
	} else if turned > SAME_TURN {
		Some(format!("is turned by {:.0}° from", turned.to_degrees()))
	} else if !(own.scale / other.scale).abs_diff_eq(Vec3::ONE, SAME_TURN) {
		Some("is of another size than".to_owned())
	} else {
		None
	}
}

/// Whether two matrices take what is within a metre to nearly the same place.
fn is_near(one: Mat4, other: Mat4, unit: f32) -> bool {
	[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z]
		.map(|corner| corner / unit)
		.into_iter()
		.all(|at| {
			let away = one
				.transform_point3(at)
				.distance(other.transform_point3(at));
			away < SAME_TURN
		})
}

#[cfg(test)]
mod tests {
	use super::super::drawn::figure;
	use super::super::drawn::figure::LevelBone;
	use super::*;

	const UNMOVED: PartPose = PartPose {
		translation: Vec3::ZERO,
		rotation: glam::Quat::IDENTITY,
		scale: Vec3::ONE,
	};

	fn body() -> Body {
		Body::new(&figure::figure(1.0)).unwrap()
	}

	/// Why a level is refused that differs from the figure by `change`.
	fn refused(change: impl FnOnce(&mut Vec<LevelBone>)) -> String {
		let level = figure::level([&[], &[]], change);
		body().with_level(&level, 1.0).unwrap_err().to_string()
	}

	fn change(name: &str, change: impl FnOnce(&mut LevelBone)) -> impl FnOnce(&mut Vec<LevelBone>) {
		move |bones| change(bones.iter_mut().find(|bone| bone.name == name).unwrap())
	}

	#[test]
	fn a_level_with_another_skeleton_is_refused_and_says_why() {
		let hand = "a level has another skeleton: its \"hand_l\"";
		for (why, expected) in [
			(
				refused(change("pelvis", |hips| hips.name = "hips")),
				"a level has another skeleton: it has no \"pelvis\" for its hips",
			),
			(
				refused(change("root", |root| root.place.y = 0.1)),
				"a level has another skeleton: its \"pelvis\" hangs from another place",
			),
			(
				refused(change("root", |root| root.turn = glam::Quat::IDENTITY)),
				"a level has another skeleton: its \"pelvis\" hangs from another place",
			),
			(
				refused(change("hand_l", |hand| hand.place.x += 0.02)),
				&format!("{hand} is 2.0 cm from the body's"),
			),
			(
				refused(change("hand_l", |hand| {
					hand.turn = glam::Quat::from_rotation_x(0.35);
				})),
				&format!("{hand} is turned by 20° from the body's"),
			),
			(
				refused(change("hand_l", |hand| hand.scale = 1.1)),
				&format!("{hand} is of another size than the body's"),
			),
			(
				refused(change("hand_l", |hand| hand.parent = Some("upperarm_l"))),
				&format!(
					"{hand} hangs from \"upperarm_l\", and that of the body from \"lowerarm_l\""
				),
			),
			(
				refused(change("eyelashes", |lashes| lashes.name = "hat")),
				"a level has another skeleton: the body has no bone named \"hat\"",
			),
		] {
			assert!(why.ends_with(expected), "{why}");
		}
	}

	#[test]
	fn a_bone_is_as_far_off_as_that_is_in_metres() {
		let at = |x: f32| PartPose {
			translation: Vec3::new(x, 0.0, 0.0),
			..UNMOVED
		};
		// Half a millimetre in a file that is made in centimetres.
		assert_eq!(difference(at(1.0), at(1.05), 0.01), None);
		let far = difference(at(1.0), at(3.0), 0.01).unwrap();
		assert_eq!(far, "is 2.0 cm from");
	}

	#[test]
	fn what_the_hips_hang_from_may_hang_from_more() {
		let turned = PartPose {
			rotation: glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
			..UNMOVED
		};
		let raised = PartPose {
			translation: Vec3::Y,
			..UNMOVED
		};
		let skeleton = Skeleton {
			names: ["file", "root", "pelvis"].map(str::to_owned).to_vec(),
			parents: vec![None, Some(0), Some(1)],
			rest: vec![turned, raised, raised],
			bound: vec![UNMOVED; 3],
		};
		let hips = skeleton.above(2).transform_point3(Vec3::ZERO);
		assert!(hips.abs_diff_eq(Vec3::Z, 1.0e-6), "{hips}");
	}

	#[test]
	fn a_level_may_be_a_hair_off_and_do_without_bones() {
		let level = figure::level([&[], &[]], |bones| {
			bones.retain(|bone| !figure::is_in_finger(bone.name));
			let hand = bones.iter_mut().find(|bone| bone.name == "hand_l").unwrap();
			hand.place.x += 5.0e-4;
			hand.scale = 1.001;
		});
		let body = body().with_level(&level, 1.0).unwrap();
		let names: Vec<&str> = level.parts().map(|part| part.name).collect();

		for (index, name) in body.bone_names().enumerate() {
			let part = body.part_in(1, index).map(|part| names[part]);
			let expected = (!figure::is_in_finger(name)).then_some(name);
			assert_eq!(part, expected);
			assert!(body.part_in(0, index).is_some());
		}
	}

	#[test]
	fn a_model_that_was_saved_in_another_pose_is_the_same_person() {
		let sitting = figure::sitting();
		let body = Body::new(&sitting).unwrap();
		let moved = sitting.parts().next().unwrap().rest.translation;
		let level = |at: Vec3| {
			figure::level([&[], &[]], |bones| {
				change("root", |root| root.place = at)(bones);
				// The skin was put on it like that.
				change("pocket", |pocket| pocket.turn = glam::Quat::IDENTITY)(bones);
			})
		};
		assert!(moved.length() > 0.1);
		let body = body.with_level(&level(moved), 1.0).unwrap();
		// No pose moves the root, so it would be drawn beside its place.
		assert!(body.with_level(&level(Vec3::ZERO), 0.5).is_err());
	}

	#[test]
	fn levels_come_with_smaller_and_smaller_shares() {
		let level = figure::level([&[], &[]], |_| {});
		for shares in [
			&[0.0][..],
			&[-1.0],
			&[f32::NAN],
			&[f32::INFINITY],
			&[0.5, 0.5],
			// Metres.
			&[2.0, 6.0, 20.0],
		] {
			let body = shares
				.iter()
				.try_fold(body(), |body, share| body.with_level(&level, *share));
			let why = body.unwrap_err().to_string();
			assert!(why.contains("give the finest first"), "{why}");
		}
	}

	#[test]
	fn someone_at_the_border_keeps_their_level() {
		let levels = [(); 3].map(|()| figure::level([&[], &[]], |_| {}));
		let body = levels
			.iter()
			.zip([1.0, 0.4, 0.1])
			.try_fold(body(), |body, (level, share)| body.with_level(level, share));
		let body = body.unwrap();
		let mut shown = 0;
		// Away in one go, back bit by bit, and close at once.
		for (share, expected) in [
			(3.0, 0),
			(1.0, 0),
			(0.99, 1),
			(1.05, 1),
			(1.11, 0),
			(0.05, 3),
			(0.105, 3),
			(0.111, 2),
			(0.43, 2),
			(0.45, 1),
			(0.09, 3),
			(1.05, 1),
			(0.42, 1),
			(9.0, 0),
		] {
			shown = body.level_for(share, body.model_of(shown));
			assert_eq!(shown, expected, "at {share}");
		}
		assert_eq!(body.all_models().count(), 4);
	}

	#[test]
	fn a_body_is_as_high_as_its_head_reaches_while_it_stands() {
		for model in [figure::figure(1.0), figure::sitting()] {
			let body = Body::new(&model).unwrap();
			assert!(body.height == 0.0, "nobody asks for it");
			let height = body.measure_height();
			// The hips, the back, the head, and the upper half of its box.
			assert!((height - 1.55).abs() < 1.0e-3, "{height}");
		}
	}

	#[test]
	fn a_face_goes_before_the_level_does_that_has_none() {
		let face: &[&str] = &["jawOpen"];
		let [near, far] = [face, &[]].map(|face| figure::level([face, &[figure::WRAP]], |_| {}));
		let body = body().with_level(&near, 1.0).unwrap();
		let body = body.with_level(&far, 0.5).unwrap();
		assert!(body.shows_face(0, 1.0), "the next one has a face");
		assert!(body.shows_face(1, 0.61) && !body.shows_face(1, 0.59));
		assert!(!body.shows_face(2, 0.4));
		// The last level keeps its face however far away that is.
		let near = self::body().with_level(&near, 1.0).unwrap();
		assert!(near.shows_face(1, 0.01));
	}
}
