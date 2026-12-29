//! A cart whose parts hang from each other at odd angles, for tests that move
//! them, and the same cart built with its parts somewhere else.

#![allow(dead_code)]

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;

#[path = "../../../leptoskit_3d/tests/support/fixture.rs"]
mod fixture;

/// A part: its name, and where it is in the one before it.
struct Part {
	name: &'static str,
	place: (Vec3, Quat, Vec3),
	/// Half its size along its own axes, for one that is a box.
	half: Option<Vec3>,
}

/// The cart's parts, each hanging from the one before it. The first turns a
/// file in centimetres with `Z` up into metres with `Y` up. The lid is a mirror
/// image, and the handle is stretched.
fn parts() -> [Part; 4] {
	let part = |name, translation, rotation, scale, half| Part {
		name,
		place: (Vec3::from(translation), rotation, Vec3::from(scale)),
		half: Some(Vec3::from(half)).filter(|half| *half != Vec3::ZERO),
	};
	let slanted = Vec3::new(1.0, 1.0, 0.0).normalize();
	[
		part(
			"upright",
			[0.0; 3],
			Quat::from_rotation_x(-1.57),
			[0.01; 3],
			[0.0; 3],
		),
		part(
			"cart",
			[0.0, 0.0, 60.0],
			Quat::from_rotation_z(0.5),
			[1.0; 3],
			[50.0, 30.0, 10.0],
		),
		part(
			"lid",
			[0.0, 0.0, 40.0],
			Quat::from_axis_angle(slanted, 0.7),
			[-1.0, 1.0, 1.0],
			[40.0, 20.0, 5.0],
		),
		part(
			"handle",
			[30.0, 0.0, 25.0],
			Quat::from_rotation_y(-1.2),
			[2.0, 1.0, 0.5],
			[5.0, 8.0, 20.0],
		),
	]
}

/// A box of the cart, and where it is in the model.
#[derive(Clone, Copy, Debug)]
pub struct Boxed {
	pub name: &'static str,
	pub to_model: Mat4,
	pub half: Vec3,
}

/// The boxes of the cart, once `change` has moved each part within the model. It
/// is asked in the order the parts hang in, and what it answers for one goes for
/// all that hang from it.
pub fn boxes(change: impl Fn(&str, Vec3) -> Mat4) -> Vec<Boxed> {
	let (mut at_rest, mut moved) = (Mat4::IDENTITY, Mat4::IDENTITY);
	let mut boxes = Vec::new();

	for part in parts() {
		let (translation, rotation, scale) = part.place;
		at_rest *= Mat4::from_scale_rotation_translation(scale, rotation, translation);
		moved *= change(part.name, at_rest.w_axis.truncate());
		boxes.extend(part.half.map(|half| Boxed {
			name: part.name,
			to_model: moved * at_rest,
			half,
		}));
	}

	boxes
}

/// The cart, with its parts hanging from each other.
pub fn cart() -> Arc<Asset> {
	let parts = parts();
	let nodes = parts.iter().enumerate().map(|(index, part)| {
		let (translation, rotation, scale) = part.place;
		let child = (index + 1 < parts.len()).then(|| format!(r#","children":[{}]"#, index + 1));
		format!(
			r#"{{"name":"{}","translation":{:?},"rotation":{:?},"scale":{:?}{}"#,
			part.name,
			translation.to_array(),
			rotation.to_array(),
			scale.to_array(),
			child.unwrap_or_default(),
		)
	});
	let halves = parts.iter().map(|part| part.half);
	model(&[0], nodes.zip(halves))
}

/// A cart that was built with its boxes at `boxes`, none hanging from another.
pub fn built(boxes: &[Boxed]) -> Arc<Asset> {
	let roots: Vec<usize> = (0..boxes.len()).collect();
	let nodes = boxes.iter().map(|part| {
		let matrix = part.to_model.to_cols_array();
		let node = format!(r#"{{"name":"{}","matrix":{matrix:?}"#, part.name);
		(node, Some(part.half))
	});
	model(&roots, nodes)
}

/// A model with these nodes, each without its last bracket, and half the size of
/// the box that each one is.
fn model(roots: &[usize], nodes: impl Iterator<Item = (String, Option<Vec3>)>) -> Arc<Asset> {
	let mut file = fixture::Builder::default();
	let (mut written, mut meshes) = (Vec::new(), Vec::new());

	for (node, half) in nodes {
		let mesh = half.map(|_| format!(r#","mesh":{}"#, meshes.len()));

		if let Some(half) = half {
			let (positions, normals, indices) =
				fixture::cuboid((-half).to_array(), half.to_array());
			meshes.push(format!(
				r#"{{"primitives":[{{"attributes":{{"POSITION":{},"NORMAL":{}}},"indices":{}}}]}}"#,
				file.floats(&positions, 3, true),
				file.floats(&normals, 3, false),
				file.u16s(&indices, 1),
			));
		}

		written.push(format!("{node}{}}}", mesh.unwrap_or_default()));
	}

	let file = file.glb(&format!(
		r#""asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":{roots:?}}}],"nodes":[{}],"meshes":[{}]"#,
		written.join(","),
		meshes.join(","),
	));

	Arc::new(Asset::from_slice(&file).unwrap())
}
