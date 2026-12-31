//! Draws a sheet that two joints and some shapes fold, and checks that its light
//! is that of a sheet which was made with the folds. Machines with no GPU adapter
//! (some CI runners) skip the drawing.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::f32::consts::PI;
use std::sync::Arc;

use leptoskit_3d::glam::Affine3A;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::gltf::LoadError;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::card::Drawn;
use support::card::View;
use support::card::draw_after;
use support::card::gpu;
use support::card::normal_texel;
use support::fixture::Builder;
use support::fixture::base64;

/// Pixels along a side of a picture.
const SIZE: u32 = 128;
/// Squares along a side of the sheet, which is a metre wide.
const SQUARES: u16 = 96;
/// How far normals may put a pixel off, out of 255, where folds are smooth.
const CLOSE: f32 = 0.2;

/// A sheet and what folds it.
struct Sheet {
	/// Where the second joint takes what follows it. The first stays.
	joint: Affine3A,
	/// How much each shape is at work.
	shapes: Vec<f32>,
	/// Whether it has a normal map, which leans every point along its tangent.
	leans: bool,
}

impl Sheet {
	fn new(shapes: &[f32]) -> Self {
		let turn = Quat::from_rotation_x(0.4) * Quat::from_rotation_y(0.3);
		Self {
			joint: Affine3A::from_rotation_translation(turn, Vec3::new(0.02, 0.0, 0.12)),
			shapes: shapes.to_vec(),
			leans: false,
		}
	}

	/// How much of a point the second joint has: three folds, with flat cloth
	/// between them that it does not reach.
	fn weight(at: Vec3) -> f32 {
		(at.x * 3.0 * PI).cos().max(0.0).powi(2)
	}

	/// What the shape `index` does to a point. Each has waves of its own.
	fn shape(index: usize, at: Vec3) -> Vec3 {
		let across = (index as f32 + 2.0) * 2.0;
		let wave = (at.y * across + at.x * 5.0).sin() * 0.06;
		Vec3::new(wave * 0.4, 0.0, wave)
	}

	fn moved(&self, at: Vec3) -> Vec3 {
		let shapes = self.shapes.iter().enumerate();
		let own = shapes.fold(at, |sum, (index, weight)| {
			sum + Self::shape(index, at) * *weight
		});
		let taken = self.joint.transform_point3(own);
		own.lerp(taken, Self::weight(at))
	}

	/// The points of the sheet, row after row. With a `seam`, those of the middle
	/// column are there twice.
	fn points(seam: bool) -> Vec<Vec3> {
		let columns = (0..=SQUARES).flat_map(|column| {
			let twice = seam && column == SQUARES / 2;
			std::iter::repeat_n(column, 1 + usize::from(twice))
		});
		let columns: Vec<u16> = columns.collect();
		let place = |step: u16| f32::from(step) / f32::from(SQUARES) - 0.5;

		(0..=SQUARES)
			.flat_map(|row| columns.iter().map(move |column| (*column, row)))
			.map(|(column, row)| Vec3::new(place(column), place(row), 0.0))
			.collect()
	}

	fn indices(seam: bool) -> Vec<u16> {
		let wide = SQUARES + 1 + u16::from(seam);
		let squares = (0..SQUARES).flat_map(|row| (0..wide - 1).map(move |column| (row, column)));
		let whole = squares.filter(|(_, column)| !seam || *column != SQUARES / 2);

		whole
			.flat_map(|(row, column)| {
				let first = row * wide + column;
				let above = first + wide;
				[first, first + 1, above + 1, first, above + 1, above]
			})
			.collect()
	}

	/// The sheet made with its folds in, whose normals are those of its
	/// triangles.
	fn made(&self) -> Arc<Asset> {
		let mut builder = Builder::default();
		let points = Self::points(false).into_iter();
		let points: Vec<f32> = points.flat_map(|at| self.moved(at).to_array()).collect();
		let position = builder.floats(&points, 3, true);
		let index = builder.u16s(&Self::indices(false), 1);
		let uv = Self::uv(&mut builder, false);
		let mesh = format!(
			r#"{{"primitives":[{{"attributes":{{"POSITION":{position},"TEXCOORD_0":{uv}}},"indices":{index},"material":0}}]}}"#
		);
		let nodes = r#"{"name":"cloth","mesh":0}"#;
		self.load(builder, &mesh, nodes, "0")
	}

	/// The flat sheet, which its joints and shapes fold. It has a seam. A second
	/// one lies on it, called `lining`, which has its shapes in another order.
	fn folded(&self) -> Asset {
		let mut builder = Builder::default();
		let points = Self::points(true);
		let flat = |values: Vec<Vec3>| -> Vec<f32> {
			values
				.into_iter()
				.flat_map(|value| value.to_array())
				.collect()
		};
		let position = builder.floats(&flat(points.clone()), 3, true);
		let normal = builder.floats(&flat(vec![Vec3::Z; points.len()]), 3, false);
		// A vertex that only the first joint moves does not name the other.
		let follows = points.iter().map(|at| Self::weight(*at));
		let joints: Vec<u16> = follows
			.clone()
			.flat_map(|weight| [0, u16::from(weight > 0.0), 0, 0])
			.collect();
		let joint = builder.u16s(&joints, 4);
		let weights: Vec<f32> = follows
			.flat_map(|weight| [1.0 - weight, weight, 0.0, 0.0])
			.collect();
		let weight = builder.floats(&weights, 4, false);
		let index = builder.u16s(&Self::indices(true), 1);
		let uv = Self::uv(&mut builder, true);
		let targets: Vec<String> = (0..self.shapes.len())
			.map(|shape| {
				let moves = points.iter().map(|at| Self::shape(shape, *at)).collect();
				format!(
					r#"{{"POSITION":{}}}"#,
					builder.floats(&flat(moves), 3, true)
				)
			})
			.collect();
		let mesh = |targets: Vec<&str>, weights: Vec<&f32>| {
			format!(
				r#"{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{uv},"JOINTS_0":{joint},"WEIGHTS_0":{weight}}},"indices":{index},"material":0,"targets":[{}]}}],"weights":{weights:?}}}"#,
				targets.join(",")
			)
		};
		let ordered = targets.iter().map(String::as_str);
		let weights = self.shapes.iter();
		let meshes = [
			mesh(ordered.clone().collect(), weights.clone().collect()),
			mesh(ordered.rev().collect(), weights.rev().collect()),
		];
		let (_, turn, place) = self.joint.to_scale_rotation_translation();
		let nodes = format!(
			r#"{{"name":"cloth","mesh":0,"skin":0}},{{"name":"still"}},{{"name":"moves","translation":{:?},"rotation":{:?}}},{{"name":"lining","mesh":1,"skin":0}}"#,
			place.to_array(),
			turn.to_array()
		);
		let asset = self.load(builder, &meshes.join(","), &nodes, "0,1,2,3");
		Arc::unwrap_or_clone(asset)
	}

	fn uv(builder: &mut Builder, seam: bool) -> usize {
		let points = Self::points(seam).into_iter();
		let places: Vec<f32> = points.flat_map(|at| [at.x + 0.5, 0.5 - at.y]).collect();
		builder.floats(&places, 2, false)
	}

	/// The file of these meshes, whose nodes 1 and 2 are the joints of their skin
	/// if there are any.
	fn load(&self, builder: Builder, meshes: &str, nodes: &str, roots: &str) -> Arc<Asset> {
		let skins = if roots.len() > 1 {
			r#""skins":[{"joints":[1,2]}],"#
		} else {
			""
		};
		let lean = Picture::new(1, 1, |_, _| normal_texel(Vec3::new(0.5, 0.0, 0.8)));
		let (map, image) = if self.leans {
			let image = base64(&lean.png());
			(
				r#","normalTexture":{"index":0}"#,
				format!(
					r#","textures":[{{"source":0}}],"images":[{{"uri":"data:image/png;base64,{image}"}}]"#
				),
			)
		} else {
			("", String::new())
		};
		let file = builder.glb(&format!(
			r#""asset":{{"version":"2.0"}},"scenes":[{{"nodes":[{roots}]}}],"nodes":[{nodes}],{skins}
"meshes":[{meshes}],
"materials":[{{"doubleSided":true,"pbrMetallicRoughness":{{"baseColorFactor":[0.6,0.6,0.6,1],"metallicFactor":0,"roughnessFactor":0.6}}{map}}}]{image}"#
		));
		Arc::new(Asset::from_slice(&file).unwrap())
	}
}

/// Low light from the side, which shows every fold.
fn light() -> Light {
	Light {
		direction: [-1.0, -0.5, -0.7],
		intensity: 2.0,
		ambient: 0.1,
		shadow: 0.0,
		..Light::default()
	}
}

/// The middle of the sheet, without its edges.
const VIEW: View = View {
	eye: Vec3::new(0.0, 0.0, 3.0),
	height: 0.7,
	distance: 3.0,
};

/// Pictures of one sheet that has the folds made in, one that joints and shapes
/// fold, and the second with normals that follow its surface.
struct Pictures {
	made: Drawn,
	turned: Drawn,
	follows: Drawn,
}

impl Pictures {
	/// `ops` change the scene before each picture. The sheet is node 1.
	fn new(gpu: &Gpu, sheet: &Sheet, ops: &[Op]) -> Self {
		let folded = sheet.folded();
		let follows = folded.clone().with_surface_normals(["cloth"]).unwrap();
		let ops: Vec<Op> = ops.iter().cloned().chain([without("lining")]).collect();
		let draw = |sheet| draw_after(gpu, &sheet, &VIEW, light(), &ops, SIZE);
		Self {
			made: draw(sheet.made()),
			turned: draw(Arc::new(folded)),
			follows: draw(Arc::new(follows)),
		}
	}

	/// Checks that the light is right where it was not.
	fn assert_follows(&self) {
		let before = apart(&self.turned, &self.made);
		let after = apart(&self.follows, &self.made);
		assert!(before > 8.0, "the folds show: {before}");
		assert!(after < CLOSE, "{after} off, and {before} before");
	}
}

/// Leaves a part of the sheet out of the picture.
fn without(part: &str) -> Op {
	Op::SetPartVisible {
		node: NodeId(1),
		part: part.into(),
		visible: false,
	}
}

/// How far a pixel of one is from the same one of the other, on average.
fn apart(one: &Drawn, other: &Drawn) -> f32 {
	let pairs = one
		.texels
		.iter()
		.flatten()
		.zip(other.texels.iter().flatten());
	let sum: u32 = pairs.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
	sum as f32 / (one.texels.len() * 3) as f32
}

#[test]
fn folds_that_joints_make_are_lit() {
	let Some(gpu) = gpu() else { return };
	Pictures::new(gpu, &Sheet::new(&[]), &[]).assert_follows();
}

/// The shader reads a few shapes from the model, and more than that added up.
#[test]
fn folds_that_shapes_make_are_lit() {
	let Some(gpu) = gpu() else { return };

	for shapes in [
		&[0.8][..],
		&[0.5, 0.0, 0.7, 0.6],
		&[0.5, 0.3, 0.0, 0.6, 0.4, 0.2],
	] {
		Pictures::new(gpu, &Sheet::new(shapes), &[]).assert_follows();
	}
}

/// What a normal map leans goes round with the cloth.
#[test]
fn the_bumps_of_a_normal_map_go_along() {
	let Some(gpu) = gpu() else { return };
	let sheet = Sheet {
		leans: true,
		..Sheet::new(&[0.8])
	};
	Pictures::new(gpu, &sheet, &[]).assert_follows();
}

/// A left sleeve may be the right one, mirrored.
#[test]
fn mirrored_cloth_is_lit_from_outside() {
	let Some(gpu) = gpu() else { return };
	let mirrored = Op::SetTransform {
		node: NodeId(1),
		transform: Transform {
			scale: [-1.0, 1.0, 1.0],
			..Transform::default()
		},
	};
	Pictures::new(gpu, &Sheet::new(&[0.8]), &[mirrored]).assert_follows();
}

/// Slopes are kept as halves, which must not turn into metres in a wide world.
#[test]
fn it_is_the_same_far_from_the_middle_of_the_world() {
	let Some(gpu) = gpu() else { return };
	let place = Vec3::new(3000.0, 0.0, -2000.0);
	let ops = [
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(place.x, place.y, place.z),
		},
		Op::SetCamera {
			transform: Transform::from_translation(place.x, place.y, place.z + VIEW.distance),
			fov_y: 2.0 * (VIEW.height / 2.0 / VIEW.distance).atan(),
			near: 0.1,
			far: 200.0,
		},
	];
	Pictures::new(gpu, &Sheet::new(&[0.8]), &ops).assert_follows();
}

/// The lining is the same cloth, further on in the model.
#[test]
fn each_part_of_a_model_follows_if_it_is_named() {
	let Some(gpu) = gpu() else { return };

	for shapes in [&[0.8, 0.3][..], &[0.5, 0.3, 0.7, 0.6, 0.4]] {
		let sheet = Sheet::new(shapes);
		let pictures = Pictures::new(gpu, &sheet, &[]);
		let lining = |names: &[&str]| {
			let sheet = sheet.folded().with_surface_normals(names).unwrap();
			let ops = [without("cloth")];
			draw_after(gpu, &Arc::new(sheet), &VIEW, light(), &ops, SIZE)
		};
		let both = lining(&["cloth", "lining"]);
		assert!(both.furthest(&pictures.follows) <= 1);
		let other = lining(&["cloth"]);
		assert!(other.furthest(&pictures.turned) <= 1);
	}
}

/// It has the normals of its file, wherever its shapes put it.
#[test]
fn cloth_that_is_not_named_is_lit_as_if_it_lay_flat() {
	let Some(gpu) = gpu() else { return };
	let [moved, flat] = [[0.8, 0.3], [0.0; 2]].map(|shapes| {
		let sheet = Sheet {
			joint: Affine3A::IDENTITY,
			..Sheet::new(&shapes)
		};
		Pictures::new(gpu, &sheet, &[]).turned
	});
	let apart = apart(&moved, &flat);
	assert!(apart < CLOSE, "{apart}");
}

#[test]
fn cloth_at_rest_keeps_the_normals_of_its_file() {
	let Some(gpu) = gpu() else { return };
	let flat = Sheet {
		joint: Affine3A::IDENTITY,
		shapes: vec![0.0; 2],
		leans: false,
	};
	let pictures = Pictures::new(gpu, &flat, &[]);
	assert!(pictures.follows.furthest(&pictures.turned) <= 1);
}

#[test]
fn only_parts_that_joints_move_can_follow() {
	let sheet = Sheet::new(&[0.8]);
	let refused = |sheet: Asset, part: &str| match sheet.with_surface_normals([part]) {
		Err(LoadError::Part(why)) => why,
		other => panic!("{other:?}"),
	};
	assert_eq!(
		refused(sheet.folded(), "Cloth"),
		r#"joints move no part called "Cloth", only ["cloth", "lining"]"#
	);
	assert_eq!(
		refused(sheet.folded(), "still"),
		r#"joints move no part called "still", only ["cloth", "lining"]"#
	);
	let made = Arc::unwrap_or_clone(sheet.made());
	assert_eq!(
		refused(made, "cloth"),
		r#"joints move no part called "cloth", only []"#
	);
}

#[test]
fn a_part_named_twice_follows_once() {
	let sheet = Sheet::new(&[0.8]).folded();
	let once = sheet.clone().with_surface_normals(["cloth"]).unwrap();
	assert_ne!(once, sheet);
	let twice = once
		.clone()
		.with_surface_normals(["cloth", "cloth"])
		.unwrap();
	assert_eq!(twice, once);
}
