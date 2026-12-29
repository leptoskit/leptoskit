//! The pose a model's skin was put on in, for files that rest in another.
#![cfg(feature = "renderer")]

mod support;

use std::f32::consts::FRAC_PI_2;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::PartPose;
use support::fixture::Builder;

const BONES: [&str; 3] = ["hips", "spine", "head"];

/// How a file came to hold its skeleton.
#[derive(Clone, Copy, Debug)]
struct Saved {
	/// What the hips hang from.
	above: PartPose,
	/// Whether that is a joint of the skin too.
	above_is_joint: bool,
	/// Whether the skin was put on in the space of what the hips hang from. If
	/// not, it was in that of the model.
	bound_above: bool,
}

fn at(translation: Vec3, rotation: Quat) -> PartPose {
	PartPose {
		translation,
		rotation,
		scale: Vec3::ONE,
	}
}

/// All the ways a skeleton may hang in a file: as it is, or from something that
/// has `Z` up, in metres or in centimetres.
fn saves() -> [Saved; 7] {
	let plain = at(Vec3::ZERO, Quat::IDENTITY);
	let turned = at(Vec3::ZERO, Quat::from_rotation_x(-FRAC_PI_2));
	let small = PartPose {
		scale: Vec3::splat(0.01),
		..turned
	};

	[
		(plain, false, false),
		(plain, true, false),
		(turned, false, false),
		(turned, false, true),
		(small, false, false),
		(small, false, true),
		(small, true, true),
	]
	.map(|(above, above_is_joint, bound_above)| Saved {
		above,
		above_is_joint,
		bound_above,
	})
}

/// The hips, spine, and head of someone, in the space of what they hang from.
fn bones(saved: Saved, hips: Vec3, bends: [f32; 3]) -> [PartPose; 3] {
	let back = saved.above.rotation.conjugate();
	let unit = saved.above.scale.x.recip();
	let up = Vec3::Y * 0.3 * unit;
	let [first, second, third] = bends.map(Quat::from_rotation_x);

	[
		at(back * hips * unit, back * first),
		at(up, second),
		at(up, third),
	]
}

fn upright(saved: Saved) -> [PartPose; 3] {
	bones(saved, Vec3::Y * 0.9, [0.0; 3])
}

fn sitting(saved: Saved) -> [PartPose; 3] {
	bones(saved, Vec3::new(0.1, 0.45, -0.1), [-0.2, 0.4, 0.5])
}

/// A model bound upright that rests like `rest`. Without `inverses` its skin
/// does not say how it was bound.
fn model(saved: Saved, rest: [PartPose; 3], inverses: bool) -> Asset {
	let mut file = Builder::default();
	let above = saved.above.to_matrix();
	let space = if saved.bound_above {
		above
	} else {
		Mat4::IDENTITY
	};
	let mut places = vec![above];

	for bone in upright(saved) {
		places.push(places[places.len() - 1] * bone.to_matrix());
	}

	let first = usize::from(!saved.above_is_joint);
	let joints: Vec<usize> = (first..places.len()).collect();
	let binds: Vec<f32> = places[first..]
		.iter()
		.flat_map(|place| (space.inverse() * *place).inverse().to_cols_array())
		.collect();
	let binds = file.floats(&binds, 16, false);
	let binds = if inverses {
		format!(r#","inverseBindMatrices":{binds}"#)
	} else {
		String::new()
	};

	let position = file.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 3, true);
	let joint = file.u16s(&[0; 12], 4);
	let weight = file.floats(&[1.0, 0.0, 0.0, 0.0].repeat(3), 4, false);
	let index = file.u16s(&[0, 1, 2], 1);
	let names = ["above"].into_iter().chain(BONES);
	let nodes: Vec<String> = names
		.zip([saved.above].into_iter().chain(rest))
		.enumerate()
		.map(|(index, (name, place))| {
			let child = if index < BONES.len() {
				format!(r#","children":[{}]"#, index + 1)
			} else {
				String::new()
			};
			format!(
				r#"{{"name":"{name}","translation":{:?},"rotation":{:?},"scale":{:?}{child}}}"#,
				place.translation.to_array(),
				place.rotation.to_array(),
				place.scale.to_array()
			)
		})
		.collect();
	let file = file.glb(&format!(
		r#""asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0,4]}}],
"nodes":[{},{{"name":"skin","mesh":0,"skin":0}}],"skins":[{{"joints":{joints:?}{binds}}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"JOINTS_0":{joint},"WEIGHTS_0":{weight}}},"indices":{index}}}]}}]"#,
		nodes.join(",")
	));

	Asset::from_slice(&file).unwrap()
}

fn rest(model: &Asset) -> Vec<PartPose> {
	model.parts().map(|part| part.rest).collect()
}

#[test]
fn someone_saved_sitting_was_upright_when_they_got_their_skin() {
	for saved in saves() {
		let model = model(saved, sitting(saved), true);
		let pose = model.bind_pose();
		let unit = saved.above.scale.x.recip();

		for (index, bone) in upright(saved).into_iter().enumerate() {
			let found = pose[index + 1];
			let away = found.translation.distance(bone.translation) / unit;
			let turned = found.rotation.angle_between(bone.rotation);
			assert!(
				away < 1.0e-4 && turned < 2.0e-3 && (found.scale - 1.0).length() < 1.0e-3,
				"{} is {found:?}, not {bone:?}, in {saved:?}",
				BONES[index]
			);
		}

		// What is not a bone, or did not move, stays.
		let rest = rest(&model);
		assert!((pose[0].to_matrix()).abs_diff_eq(rest[0].to_matrix(), 1.0e-5));
		assert_eq!(pose[4], rest[4]);
	}
}

#[test]
fn a_model_that_rests_as_it_was_made_keeps_its_rest() {
	for saved in saves() {
		let model = model(saved, upright(saved), true);
		assert_eq!(model.bind_pose(), rest(&model), "{saved:?}");
	}
}

#[test]
fn a_skin_that_does_not_say_leaves_everything_at_rest() {
	for saved in saves() {
		let model = model(saved, sitting(saved), false);
		assert_eq!(model.bind_pose(), rest(&model), "{saved:?}");
	}
}
