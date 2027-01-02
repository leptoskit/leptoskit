//! Builds small glTF binaries for tests and benchmarks: a rig with a skinned
//! body, a morphing head, a socket, named parts, materials, and clips.
//!
//! Everything is in metres. The rig stands on y = 0, about 2 m tall, facing
//! +z.

#![allow(dead_code)]

use std::fmt::Write as _;

/// Accumulates a binary buffer and the JSON that describes it.
#[derive(Default)]
pub struct Builder {
	bin: Vec<u8>,
	views: Vec<String>,
	accessors: Vec<String>,
}

impl Builder {
	fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
		while !self.bin.len().is_multiple_of(4) {
			self.bin.push(0);
		}

		let offset = self.bin.len();
		self.bin.extend_from_slice(bytes);
		let target = target.map_or(String::new(), |target| format!(r#","target":{target}"#));
		self.views.push(format!(
			r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}{target}}}"#,
			bytes.len()
		));
		self.views.len() - 1
	}

	/// Adds a raw untyped buffer view (for embedded image bytes).
	pub fn raw_view(&mut self, bytes: &[u8]) -> usize {
		self.view(bytes, None)
	}

	/// A float accessor, `width` floats per element.
	pub fn floats(&mut self, values: &[f32], width: usize, bounds: bool) -> usize {
		let bytes: Vec<u8> = values
			.iter()
			.flat_map(|value| value.to_le_bytes())
			.collect();
		let view = self.view(&bytes, None);

		let kind = match width {
			1 => "SCALAR",
			2 => "VEC2",
			3 => "VEC3",
			4 => "VEC4",
			16 => "MAT4",
			_ => unreachable!(),
		};

		let mut extra = String::new();

		if bounds {
			let mut min = vec![f32::INFINITY; width];
			let mut max = vec![f32::NEG_INFINITY; width];

			for chunk in values.chunks_exact(width) {
				for axis in 0..width {
					min[axis] = min[axis].min(chunk[axis]);
					max[axis] = max[axis].max(chunk[axis]);
				}
			}

			write!(extra, r#","min":{min:?},"max":{max:?}"#).unwrap();
		}

		self.accessors.push(format!(
			r#"{{"bufferView":{view},"componentType":5126,"count":{},"type":"{kind}"{extra}}}"#,
			values.len() / width
		));
		self.accessors.len() - 1
	}

	/// An accessor of unsigned 16-bit integers, `width` per element.
	pub fn u16s(&mut self, values: &[u16], width: usize) -> usize {
		let bytes: Vec<u8> = values
			.iter()
			.flat_map(|value| value.to_le_bytes())
			.collect();
		let view = self.view(&bytes, None);
		let kind = if width == 1 { "SCALAR" } else { "VEC4" };
		self.accessors.push(format!(
			r#"{{"bufferView":{view},"componentType":5123,"count":{},"type":"{kind}"}}"#,
			values.len() / width
		));
		self.accessors.len() - 1
	}

	/// Wraps `json` (the document without `buffers`, `bufferViews`, and
	/// `accessors`) and the buffer into a `.glb`.
	pub fn glb(self, json: &str) -> Vec<u8> {
		let json = format!(
			r#"{{{json},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}]}}"#,
			self.bin.len(),
			self.views.join(","),
			self.accessors.join(","),
		);
		let mut json = json.into_bytes();

		while !json.len().is_multiple_of(4) {
			json.push(b' ');
		}

		let mut bin = self.bin;

		while !bin.len().is_multiple_of(4) {
			bin.push(0);
		}

		let total = 12 + 8 + json.len() + 8 + bin.len();

		let mut glb = Vec::with_capacity(total);
		glb.extend_from_slice(b"glTF");
		glb.extend_from_slice(&2_u32.to_le_bytes());
		glb.extend_from_slice(&(total as u32).to_le_bytes());
		glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
		glb.extend_from_slice(&json);
		glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());

		glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
		glb.extend_from_slice(&bin);
		glb
	}
}

/// An axis-aligned box's 24 vertices (4 per face, so normals stay flat) and
/// 36 indices.
pub fn cuboid(min: [f32; 3], max: [f32; 3]) -> (Vec<f32>, Vec<f32>, Vec<u16>) {
	let mut positions = Vec::new();
	let mut normals = Vec::new();
	let mut indices = Vec::new();
	let faces: [([f32; 3], [usize; 3]); 6] = [
		([1.0, 0.0, 0.0], [0, 1, 2]),
		([-1.0, 0.0, 0.0], [0, 2, 1]),
		([0.0, 1.0, 0.0], [1, 2, 0]),
		([0.0, -1.0, 0.0], [1, 0, 2]),
		([0.0, 0.0, 1.0], [2, 0, 1]),
		([0.0, 0.0, -1.0], [2, 1, 0]),
	];

	for (normal, [axis, u, v]) in faces {
		let side = normal[axis];
		let base = (positions.len() / 3) as u16;
		let corner = |a: f32, b: f32| {
			let mut point = [0.0; 3];
			point[axis] = if side > 0.0 { max[axis] } else { min[axis] };
			point[u] = if a > 0.0 { max[u] } else { min[u] };
			point[v] = if b > 0.0 { max[v] } else { min[v] };
			point
		};

		for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
			positions.extend_from_slice(&corner(a, b));
			normals.extend_from_slice(&normal);
		}

		indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
	}

	(positions, normals, indices)
}

/// The test rig:
///
/// - `rig`, the root, with children `hip` (a joint), `body` (a skinned box from
///   y = 0 to 1.6, its top half following `arm`), `head` (a box at y 1.6 to 2.0
///   with morph targets `grow` and `shrink`), and `socket` (at x = 0.5, y = 1).
/// - `hip` has a child joint `arm` at y = 0.8.
/// - Clips: `raise` turns `arm` 90° about z over 1 s, `bob` moves `rig` up by
///   0.5 m in steps, `swell` drives the head's weights, and `nod` rotates
///   `head` with a cubic spline.
/// - Materials: `paint` (opaque, red) on the body, `glass` (blended, blue, half
///   alpha) on the head.
pub fn rig() -> Vec<u8> {
	let mut builder = Builder::default();
	let (body_positions, body_normals, body_indices) = cuboid([-0.3, 0.0, -0.2], [0.3, 1.6, 0.2]);
	let body_position = builder.floats(&body_positions, 3, true);
	let body_normal = builder.floats(&body_normals, 3, false);
	let body_index = builder.u16s(&body_indices, 1);
	let vertices = body_positions.len() / 3;
	let mut joints = Vec::new();
	let mut weights = Vec::new();

	for vertex in 0..vertices {
		let upper = body_positions[vertex * 3 + 1] > 0.8;
		joints.extend_from_slice(&[u16::from(upper), 0, 0, 0]);
		weights.extend_from_slice(&[1.0, 0.0, 0.0, 0.0]);
	}

	let body_joints = builder.u16s(&joints, 4);
	let body_weights = builder.floats(&weights, 4, false);
	// The joints' inverse bind matrices: hip at the origin, arm at y = 0.8.
	#[rustfmt::skip]
	let inverse_bind: Vec<f32> = vec![
		1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
		1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -0.8, 0.0, 1.0,
	];
	let inverse_bind = builder.floats(&inverse_bind, 16, false);

	let (head_positions, head_normals, head_indices) = cuboid([-0.2, 1.6, -0.2], [0.2, 2.0, 0.2]);
	let head_position = builder.floats(&head_positions, 3, true);
	let head_normal = builder.floats(&head_normals, 3, false);
	let head_index = builder.u16s(&head_indices, 1);
	// `grow` pushes every vertex out by half again; `shrink` pulls it in.
	let grow: Vec<f32> = head_positions
		.as_chunks::<3>()
		.0
		.iter()
		.flat_map(|point| [point[0] * 0.5, 0.0, point[2] * 0.5])
		.collect();
	let shrink: Vec<f32> = grow.iter().map(|value| -value).collect();
	let grow = builder.floats(&grow, 3, true);
	let shrink = builder.floats(&shrink, 3, true);

	let times = builder.floats(&[0.0, 1.0], 1, true);
	let half = std::f32::consts::FRAC_1_SQRT_2;
	let raise = builder.floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, half, half], 4, false);
	let bob = builder.floats(&[0.0, 0.0, 0.0, 0.0, 0.5, 0.0], 3, false);
	let swell = builder.floats(&[0.0, 0.0, 1.0, 0.0], 2, false);
	let sin = (std::f32::consts::FRAC_PI_8).sin();
	let cos = (std::f32::consts::FRAC_PI_8).cos();
	#[rustfmt::skip]

	let nod = builder.floats(&[
		0.0, 0.0, 0.0, 0.0,  0.0, 0.0, 0.0, 1.0,  0.0, 0.0, 0.0, 0.0,
		0.0, 0.0, 0.0, 0.0,  sin, 0.0, 0.0, cos,  0.0, 0.0, 0.0, 0.0,
	], 4, false);

	let json = format!(
		r#""asset":{{"version":"2.0","generator":"leptoskit_3d tests"}},
"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[
 {{"name":"rig","children":[1,3,4,5]}},
 {{"name":"hip","children":[2]}},
 {{"name":"arm","translation":[0,0.8,0]}},
 {{"name":"body","mesh":0,"skin":0}},
 {{"name":"head","mesh":1}},
 {{"name":"socket","translation":[0.5,1,0]}}
],
"skins":[{{"joints":[1,2],"inverseBindMatrices":{inverse_bind}}}],
"meshes":[
 {{"name":"body","primitives":[{{"attributes":{{"POSITION":{body_position},"NORMAL":{body_normal},"JOINTS_0":{body_joints},"WEIGHTS_0":{body_weights}}},"indices":{body_index},"material":0}}]}},
 {{"name":"head","primitives":[{{"attributes":{{"POSITION":{head_position},"NORMAL":{head_normal}}},"indices":{head_index},"material":1,
   "targets":[{{"POSITION":{grow}}},{{"POSITION":{shrink}}}]}}],
   "weights":[0,0],"extras":{{"targetNames":["grow","shrink"]}}}}
],
"materials":[
 {{"name":"paint","pbrMetallicRoughness":{{"baseColorFactor":[0.8,0.05,0.05,1],"metallicFactor":0,"roughnessFactor":0.6}}}},
 {{"name":"glass","pbrMetallicRoughness":{{"baseColorFactor":[0.1,0.2,0.9,0.5],"metallicFactor":0,"roughnessFactor":0.3}},"alphaMode":"BLEND","doubleSided":true}}
],
"animations":[
 {{"name":"raise","channels":[{{"sampler":0,"target":{{"node":2,"path":"rotation"}}}}],"samplers":[{{"input":{times},"output":{raise}}}]}},
 {{"name":"bob","channels":[{{"sampler":0,"target":{{"node":0,"path":"translation"}}}}],"samplers":[{{"input":{times},"output":{bob},"interpolation":"STEP"}}]}},
 {{"name":"swell","channels":[{{"sampler":0,"target":{{"node":4,"path":"weights"}}}}],"samplers":[{{"input":{times},"output":{swell}}}]}},
 {{"name":"nod","channels":[{{"sampler":0,"target":{{"node":4,"path":"rotation"}}}}],"samplers":[{{"input":{times},"output":{nod},"interpolation":"CUBICSPLINE"}}]}}
]"#
	);
	builder.glb(&json)
}

/// A unit cube from -0.5 to 0.5, white and unlit, for pixel tests that need
/// exact colours.
pub fn unlit_cube(color: [f32; 4], blend: bool) -> Vec<u8> {
	let mut builder = Builder::default();
	let (positions, normals, indices) = cuboid([-0.5; 3], [0.5; 3]);
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let alpha = if blend { r#","alphaMode":"BLEND""# } else { "" };
	let json = format!(
		r#""asset":{{"version":"2.0"}},"extensionsUsed":["KHR_materials_unlit"],
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"cube","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"flat","pbrMetallicRoughness":{{"baseColorFactor":{color:?}}}{alpha},"extensions":{{"KHR_materials_unlit":{{}}}}}}]"#
	);
	builder.glb(&json)
}

/// A lit grey cube, for pixel tests of lighting.
pub fn lit_cube() -> Vec<u8> {
	let mut builder = Builder::default();
	let (positions, normals, indices) = cuboid([-0.5; 3], [0.5; 3]);
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"cube","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"grey","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1],"metallicFactor":0,"roughnessFactor":0.7}}}}]"#
	);
	builder.glb(&json)
}

/// The positions, normals, and indices of a sphere of radius 0.5 at the
/// origin: `segments` around and half as many from pole to pole, its seam
/// split as exporters split it.
fn sphere(segments: usize) -> (Vec<f32>, Vec<f32>, Vec<u16>) {
	let rings = segments / 2;
	let mut positions = Vec::new();
	let mut normals = Vec::new();
	let mut indices = Vec::new();

	for ring in 0..=rings {
		let (sin_theta, cos_theta) = (ring as f32 / rings as f32 * std::f32::consts::PI).sin_cos();

		for step in 0..=segments {
			let (sin_phi, cos_phi) =
				(step as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
			let normal = [sin_theta * cos_phi, cos_theta, sin_theta * sin_phi];
			positions.extend(normal.map(|value| value * 0.5));
			normals.extend(normal);
		}
	}

	for ring in 0..rings {
		for step in 0..segments {
			let a = (ring * (segments + 1) + step) as u16;
			let b = a + 1;
			let c = a + segments as u16 + 1;
			let d = c + 1;
			// Counter-clockwise seen from outside.
			indices.extend_from_slice(&[a, b, c, b, d, c]);
		}
	}

	(positions, normals, indices)
}

/// A lit grey sphere of radius 0.5 at the origin, with smooth normals:
/// `segments` around and half as many from pole to pole, its seam split as
/// exporters split it. With `ink`, every vertex's `COLOR_1` red is `ink`,
/// the per-vertex weight of its line.
pub fn lit_sphere(segments: usize, ink: Option<f32>) -> Vec<u8> {
	let mut builder = Builder::default();
	let (positions, normals, indices) = sphere(segments);
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let color = ink.map_or(String::new(), |ink| {
		let colors: Vec<f32> = (0..positions.len() / 3)
			.flat_map(|_| [ink, 0.0, 0.0, 1.0])
			.collect();
		format!(r#","COLOR_1":{}"#, builder.floats(&colors, 4, false))
	});
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"sphere","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}{color}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"grey","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1],"metallicFactor":0,"roughnessFactor":0.7}}}}]"#
	);
	builder.glb(&json)
}

/// What one of the bumps of [`bumpy_sphere`] does to a vertex with this normal:
/// a position and a normal. Each bump moves about a third of the sphere.
fn bump(index: usize, normal: [f32; 3]) -> ([f32; 3], [f32; 3]) {
	let height = 0.9 - 0.3 * index as f32 % 1.8;
	let (sin, cos) = (index as f32 * 2.4).sin_cos();
	let width = (1.0 - height * height).sqrt();
	let toward = [width * cos, height, width * sin];
	let facing: f32 = toward.iter().zip(normal).map(|(a, b)| a * b).sum();
	let push = ((facing - 0.3) / 0.7).max(0.0).powi(2);
	(
		toward.map(|value| value * push * 0.4),
		toward.map(|value| value * push * 0.5),
	)
}

/// The sphere of [`lit_sphere`] with a morph target for each bump of `bumps`,
/// `bump0` and so on. With `held`, it has one morph target in their place, all
/// of them together at these weights.
pub fn bumpy_sphere(bumps: usize, held: Option<&[f32]>) -> Vec<u8> {
	let mut builder = Builder::default();
	let (positions, normals, indices) = sphere(32);
	let all: Vec<Vec<_>> = (0..bumps)
		.map(|index| {
			let normals = normals.as_chunks::<3>().0.iter();
			normals.map(|normal| bump(index, *normal)).collect()
		})
		.collect();
	let targets: Vec<Vec<_>> = held.map_or_else(
		|| all.clone(),
		|weights| {
			let together = |vertex: usize| {
				let mut sum = ([0.0; 3], [0.0; 3]);

				for (bump, weight) in all.iter().zip(weights) {
					for axis in 0..3 {
						sum.0[axis] += bump[vertex].0[axis] * weight;
						sum.1[axis] += bump[vertex].1[axis] * weight;
					}
				}

				sum
			};
			vec![(0..normals.len() / 3).map(together).collect()]
		},
	);
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let names: Vec<String> = (0..targets.len())
		.map(|index| format!(r#""bump{index}""#))
		.collect();
	let targets: Vec<String> = targets
		.iter()
		.map(|target| {
			let positions: Vec<f32> = target.iter().flat_map(|(position, _)| *position).collect();
			let normals: Vec<f32> = target.iter().flat_map(|(_, normal)| *normal).collect();
			format!(
				r#"{{"POSITION":{},"NORMAL":{}}}"#,
				builder.floats(&positions, 3, true),
				builder.floats(&normals, 3, false)
			)
		})
		.collect();
	let (names, targets) = (names.join(","), targets.join(","));
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"sphere","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0,"targets":[{targets}]}}],"extras":{{"targetNames":[{names}]}}}}],
"materials":[{{"name":"grey","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1],"metallicFactor":0,"roughnessFactor":0.7}}}}]"#
	);
	builder.glb(&json)
}

/// The size of [`face`]: 20 301 vertices and 39 600 triangles.
const FACE_SEGMENTS: usize = 200;

/// A head standing in for a scanned one, with `shapes` morph targets, `shape0` and so on,
/// each of which moves the skin around one place: a brow, a lip, a cheek. It is between
/// 2% and 25% of the head, and nothing else moves, which is how such heads are made. With
/// `shuffled`, the vertices are in no order, so that what moves is all over the buffer.
pub fn face(shapes: usize, shuffled: bool) -> Vec<u8> {
	let (positions, normals, indices) = sphere(FACE_SEGMENTS);
	let count = positions.len() / 3;
	// Where each vertex goes. 7919 is prime and no factor of the count, so each has a
	// place of its own.
	let place = |vertex: usize| {
		if shuffled {
			vertex * 7919 % count
		} else {
			vertex
		}
	};
	let ordered = |values: &[f32]| {
		let mut out = vec![0.0; values.len()];

		for (vertex, value) in values.as_chunks::<3>().0.iter().enumerate() {
			out[place(vertex) * 3..][..3].copy_from_slice(value);
		}

		out
	};
	let mut builder = Builder::default();
	let position = builder.floats(&ordered(&positions), 3, true);
	let normal = builder.floats(&ordered(&normals), 3, false);
	let indices: Vec<u16> = indices
		.iter()
		.map(|index| place(usize::from(*index)) as u16)
		.collect();
	let index = builder.u16s(&indices, 1);
	let mut targets = Vec::new();
	let mut names = Vec::new();

	for shape in 0..shapes {
		// Places all over the front of the head, by the golden angle.
		let height = 0.9 - 1.8 * (shape as f32 + 0.5) / shapes as f32;
		let (sin, cos) = (shape as f32 * 2.4).sin_cos();
		let width = (1.0 - height * height).sqrt();
		let toward = [width * cos, height, width * sin];
		// A cap of this share of the sphere ends where its normal faces this much.
		let share = 0.02 + 0.23 * (shape as f32 * 0.37).fract();
		let edge = 1.0 - 2.0 * share;
		let pushes: Vec<f32> = normals
			.as_chunks::<3>()
			.0
			.iter()
			.map(|normal| {
				let facing: f32 = toward.iter().zip(normal).map(|(a, b)| a * b).sum();
				((facing - edge) / (1.0 - edge)).max(0.0).powi(2)
			})
			.collect();
		let moved = |by: f32| {
			let values: Vec<f32> = pushes
				.iter()
				.flat_map(|push| toward.map(|axis| axis * push * by))
				.collect();
			ordered(&values)
		};
		let position = builder.floats(&moved(0.03), 3, true);
		let normal = builder.floats(&moved(0.2), 3, false);
		targets.push(format!(r#"{{"POSITION":{position},"NORMAL":{normal}}}"#));
		names.push(format!(r#""shape{shape}""#));
	}

	let (names, targets) = (names.join(","), targets.join(","));
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"face","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0,"targets":[{targets}]}}],"extras":{{"targetNames":[{names}]}}}}],
"materials":[{{"name":"skin","pbrMetallicRoughness":{{"baseColorFactor":[0.7,0.5,0.4,1],"metallicFactor":0,"roughnessFactor":0.6}}}}]"#
	);
	builder.glb(&json)
}

/// A skinned character standing in for a game's: a tube 2 m tall of
/// `joints` rings of 64 vertices (with `joints = 40`, 10 240 vertices and
/// 20 000 triangles), each ring bound to a chain of joints, two morph
/// targets, a looping `sway` clip that turns every joint, and `spin`, which
/// sways the same way while turning the whole character once every four
/// seconds.
pub fn character(joints: usize) -> Vec<u8> {
	let mut builder = Builder::default();
	let around = 64;
	let rings = joints * 4;
	let height = 2.0;
	let mut positions = Vec::new();
	let mut normals = Vec::new();
	let mut joint_indices = Vec::new();
	let mut weights = Vec::new();

	let mut wide = Vec::new();

	for ring in 0..rings {
		let y = ring as f32 / (rings - 1) as f32 * height;
		let radius = 0.25 + 0.05 * (y * 6.0).sin();
		let segment = (ring * joints / rings).min(joints - 1);
		let next = (segment + 1).min(joints - 1);
		let blend = (ring * joints) as f32 / rings as f32 - segment as f32;

		for step in 0..around {
			let angle = step as f32 / around as f32 * std::f32::consts::TAU;
			let (sin, cos) = angle.sin_cos();
			positions.extend_from_slice(&[cos * radius, y, sin * radius]);
			normals.extend_from_slice(&[cos, 0.0, sin]);
			joint_indices.extend_from_slice(&[segment as u16, next as u16, 0, 0]);
			weights.extend_from_slice(&[1.0 - blend, blend, 0.0, 0.0]);
			wide.extend_from_slice(&[cos * 0.1, 0.0, sin * 0.1]);
		}
	}

	let mut indices = Vec::new();

	for ring in 0..rings - 1 {
		for step in 0..around {
			let a = (ring * around + step) as u16;
			let b = (ring * around + (step + 1) % around) as u16;
			let c = a + around as u16;
			let d = b + around as u16;
			indices.extend_from_slice(&[a, c, b, b, c, d]);
		}
	}

	let tall: Vec<f32> = positions
		.as_chunks::<3>()
		.0
		.iter()
		.flat_map(|point| [0.0, point[1] * 0.1, 0.0])
		.collect();
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let joint = builder.u16s(&joint_indices, 4);
	let weight = builder.floats(&weights, 4, false);
	let index = builder.u16s(&indices, 1);
	let wide = builder.floats(&wide, 3, true);
	let tall = builder.floats(&tall, 3, true);

	let spacing = height / joints as f32;
	let inverse_bind: Vec<f32> = (0..joints)
		.flat_map(|joint| {
			let mut matrix = [0.0; 16];
			matrix[0] = 1.0;
			matrix[5] = 1.0;
			matrix[10] = 1.0;
			matrix[15] = 1.0;
			matrix[13] = -(joint as f32) * spacing;
			matrix
		})
		.collect();
	let inverse_bind = builder.floats(&inverse_bind, 16, false);
	let keys = 31;
	let times: Vec<f32> = (0..keys).map(|key| key as f32 / 30.0).collect();
	let times = builder.floats(&times, 1, true);
	// The root holds the skinned mesh and the chain's first joint.
	let mut nodes = vec![
		r#"{"name":"character","children":[1,2]}"#.to_owned(),
		r#"{"name":"skin","mesh":0,"skin":0}"#.to_owned(),
	];
	let mut channels = Vec::new();

	let mut samplers = Vec::new();

	for joint in 0..joints {
		let children = if joint + 1 < joints {
			format!(r#","children":[{}]"#, joint + 3)
		} else {
			String::new()
		};
		let y = if joint == 0 { 0.0 } else { spacing };
		nodes.push(format!(
			r#"{{"name":"joint{joint}","translation":[0,{y},0]{children}}}"#
		));
		let rotations: Vec<f32> = (0..keys)
			.flat_map(|key| {
				let phase = key as f32 / 30.0 * std::f32::consts::TAU + joint as f32 * 0.3;
				let half = phase.sin() * 0.04;
				[0.0, 0.0, half.sin(), half.cos()]
			})
			.collect();

		let output = builder.floats(&rotations, 4, false);
		samplers.push(format!(r#"{{"input":{times},"output":{output}}}"#));
		channels.push(format!(
			r#"{{"sampler":{joint},"target":{{"node":{},"path":"rotation"}}}}"#,
			joint + 2
		));
	}

	// `spin` turns the whole character once around +y every four seconds while
	// it sways, so one clip shows both: clips replace each other rather than
	// layer.
	let spin_keys = 121;
	let spin_times: Vec<f32> = (0..spin_keys).map(|key| key as f32 / 30.0).collect();
	let spin_times = builder.floats(&spin_times, 1, true);
	let turn: Vec<f32> = (0..spin_keys)
		.flat_map(|key| {
			let half = key as f32 / 30.0 * std::f32::consts::FRAC_PI_4;
			[0.0, half.sin(), 0.0, half.cos()]
		})
		.collect();
	let turn = builder.floats(&turn, 4, false);
	let mut spin_channels =
		vec![r#"{"sampler":0,"target":{"node":0,"path":"rotation"}}"#.to_owned()];
	let mut spin_samplers = vec![format!(r#"{{"input":{spin_times},"output":{turn}}}"#)];

	for joint in 0..joints {
		let rotations: Vec<f32> = (0..spin_keys)
			.flat_map(|key| {
				let phase = key as f32 / 30.0 * std::f32::consts::TAU + joint as f32 * 0.3;
				let half = phase.sin() * 0.04;
				[0.0, 0.0, half.sin(), half.cos()]
			})
			.collect();
		let output = builder.floats(&rotations, 4, false);
		spin_samplers.push(format!(r#"{{"input":{spin_times},"output":{output}}}"#));
		spin_channels.push(format!(
			r#"{{"sampler":{},"target":{{"node":{},"path":"rotation"}}}}"#,
			joint + 1,
			joint + 2
		));
	}

	let joint_nodes: Vec<String> = (0..joints).map(|joint| (joint + 2).to_string()).collect();
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{}],
"skins":[{{"joints":[{}],"inverseBindMatrices":{inverse_bind}}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"JOINTS_0":{joint},"WEIGHTS_0":{weight}}},"indices":{index},"material":0,
  "targets":[{{"POSITION":{wide}}},{{"POSITION":{tall}}}]}}],"weights":[0.5,0],"extras":{{"targetNames":["wide","tall"]}}}}],
"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.6,0.5,0.4,1],"metallicFactor":0,"roughnessFactor":0.7}}}}],
"animations":[
 {{"name":"sway","channels":[{}],"samplers":[{}]}},
 {{"name":"spin","channels":[{}],"samplers":[{}]}}
]"#,
		nodes.join(","),
		joint_nodes.join(","),
		channels.join(","),
		samplers.join(","),
		spin_channels.join(","),
		spin_samplers.join(","),
	);
	builder.glb(&json)
}

/// Two side-by-side cuboids (`left` and `right`) sharing a multi-material
/// layout: `left` carries `cloth.001` (upper half) and `gold` (lower half);
/// `right` carries `cloth.002`. Used to test `Part > Material > All`
/// precedence on screen.
pub fn multi_material_parts() -> Vec<u8> {
	let mut builder = Builder::default();
	let (top_p, top_n, top_i) = cuboid([-0.8, 0.05, -0.2], [-0.1, 0.65, 0.2]);
	let (bot_p, bot_n, bot_i) = cuboid([-0.8, -0.65, -0.2], [-0.1, -0.05, 0.2]);
	let (right_p, right_n, right_i) = cuboid([0.1, -0.65, -0.2], [0.8, 0.65, 0.2]);

	let tp = builder.floats(&top_p, 3, true);
	let tn = builder.floats(&top_n, 3, false);
	let ti = builder.u16s(&top_i, 1);

	let bp = builder.floats(&bot_p, 3, true);
	let bn = builder.floats(&bot_n, 3, false);
	let bi = builder.u16s(&bot_i, 1);

	let rp = builder.floats(&right_p, 3, true);
	let rn = builder.floats(&right_n, 3, false);
	let ri = builder.u16s(&right_i, 1);

	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[
 {{"name":"root","children":[1,2]}},
 {{"name":"left","mesh":0}},
 {{"name":"right","mesh":1}}
],
"meshes":[
 {{"name":"left","primitives":[
   {{"attributes":{{"POSITION":{tp},"NORMAL":{tn}}},"indices":{ti},"material":0}},
   {{"attributes":{{"POSITION":{bp},"NORMAL":{bn}}},"indices":{bi},"material":1}}
 ]}},
 {{"name":"right","primitives":[
   {{"attributes":{{"POSITION":{rp},"NORMAL":{rn}}},"indices":{ri},"material":2}}
 ]}}
],
"materials":[
 {{"name":"cloth.001","pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1]}}}},
 {{"name":"gold","pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1]}}}},
 {{"name":"cloth.002","pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1]}}}}
]"#
	);
	builder.glb(&json)
}

/// A single-sided open flat quad (`[-0.45, 0.45]` on XY at `z = 0`) with
/// `doubleSided: true` and 4 open boundary edges, modeling a single-sided
/// cloth sheet or robe hem.
pub fn open_sheet() -> Vec<u8> {
	let mut builder = Builder::default();
	let positions: Vec<f32> = vec![
		-0.45, -0.45, 0.0, 0.45, -0.45, 0.0, 0.45, 0.45, 0.0, -0.45, 0.45, 0.0,
	];
	let normals: Vec<f32> = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"sheet","mesh":0}}],
"meshes":[{{"name":"sheet","primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"cloth","pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.4,0.8,1]}},"doubleSided":true}}]"#
	);

	builder.glb(&json)
}

/// An `AlphaMode::Mask` (`alphaCutoff = 0.5`) double-sided mesh with two
/// side-by-side quads: the left quad (`x in [-0.55, -0.05]`) has vertex alpha
/// `1.0` (visible) and the right quad (`x in [0.05, 0.55]`) has vertex alpha
/// `0.0` (cutout).
pub fn masked_quads() -> Vec<u8> {
	let mut builder = Builder::default();
	let positions: Vec<f32> = vec![
		-0.55, -0.35, 0.0, -0.05, -0.35, 0.0, -0.05, 0.35, 0.0, -0.55, 0.35, 0.0, 0.05, -0.35, 0.0,
		0.55, -0.35, 0.0, 0.55, 0.35, 0.0, 0.05, 0.35, 0.0,
	];
	let normals: Vec<f32> = [0.0, 0.0, 1.0].repeat(8);
	let colors: Vec<f32> = vec![
		1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
		1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0,
	];
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let color = builder.floats(&colors, 4, false);

	let index = builder.u16s(&indices, 1);
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"cutout","mesh":0}}],
"meshes":[{{"name":"cutout","primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"COLOR_0":{color}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"lace","pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.4,0.8,1]}},"alphaMode":"MASK","alphaCutoff":0.5,"doubleSided":true}}]"#
	);
	builder.glb(&json)
}

/// A single-sided opaque rectangle facing +z at depth `z`, from `min` to
/// `max` on x and y, in one grey material named `name`.
pub fn flat_quad(min: [f32; 2], max: [f32; 2], z: f32, name: &str) -> Vec<u8> {
	let mut builder = Builder::default();
	let positions = vec![
		min[0], min[1], z, max[0], min[1], z, max[0], max[1], z, min[0], max[1], z,
	];
	let normals = [0.0, 0.0, 1.0].repeat(4);
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"{name}","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"{name}","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1]}}}}]"#
	))
}

/// A single-sided rectangle a metre square at the origin, facing +z, with
/// `targets` morph targets that each take all of it a metre to the right.
pub fn sliding_quad(targets: usize) -> Vec<u8> {
	let mut builder = Builder::default();
	let positions = vec![
		-0.5, -0.5, 0.0, 0.5, -0.5, 0.0, 0.5, 0.5, 0.0, -0.5, 0.5, 0.0,
	];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&[0.0, 0.0, 1.0].repeat(4), 3, false);
	let index = builder.u16s(&[0, 1, 2, 0, 2, 3], 1);
	let slide = builder.floats(&[1.0, 0.0, 0.0].repeat(4), 3, true);
	let targets = vec![format!(r#"{{"POSITION":{slide}}}"#); targets].join(",");
	builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"quad","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"targets":[{targets}]}}]}}]"#
	))
}

/// The IEEE CRC-32 of `bytes`, as PNG chunks carry it.
fn crc32(bytes: &[u8]) -> u32 {
	let mut crc = 0xFFFF_FFFF_u32;

	for &byte in bytes {
		crc ^= u32::from(byte);

		for _ in 0..8 {
			crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
		}
	}

	!crc
}

/// An 8-bit RGBA PNG of `width × height` pixels, its image data in stored
/// (uncompressed) deflate blocks.
pub fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
	let mut raw = Vec::new();

	for row in rgba.chunks((width * 4) as usize) {
		raw.push(0);
		raw.extend_from_slice(row);
	}

	let (mut a, mut b) = (1_u32, 0_u32);

	for &byte in &raw {
		a = (a + u32::from(byte)) % 65_521;
		b = (b + a) % 65_521;
	}

	let mut zlib = vec![0x78, 0x01];
	let blocks = raw.chunks(usize::from(u16::MAX));
	let last = blocks.len() - 1;

	for (index, block) in blocks.enumerate() {
		let length = block.len() as u16;
		zlib.push(u8::from(index == last));
		zlib.extend_from_slice(&length.to_le_bytes());
		zlib.extend_from_slice(&(!length).to_le_bytes());
		zlib.extend_from_slice(block);
	}

	zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
	let mut header = Vec::new();
	header.extend_from_slice(&width.to_be_bytes());

	header.extend_from_slice(&height.to_be_bytes());
	header.extend_from_slice(&[8, 6, 0, 0, 0]);
	let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

	for (kind, data) in [(*b"IHDR", header), (*b"IDAT", zlib), (*b"IEND", Vec::new())] {
		png.extend_from_slice(&(data.len() as u32).to_be_bytes());
		let mut body = kind.to_vec();
		body.extend_from_slice(&data);
		png.extend_from_slice(&body);
		png.extend_from_slice(&crc32(&body).to_be_bytes());
	}

	png
}

/// `bytes` in standard, padded base64.
pub fn base64(bytes: &[u8]) -> String {
	const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::new();

	for chunk in bytes.chunks(3) {
		let n = (u32::from(chunk[0]) << 16)
			| (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
			| u32::from(chunk.get(2).copied().unwrap_or(0));

		for i in 0..4 {
			if i <= chunk.len() {
				out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
			} else {
				out.push('=');
			}
		}
	}

	out
}

/// A double-sided blended quad, 1 m by 0.7 m at the origin facing +z,
/// whose white base-colour texture is opaque on its left half and fully
/// transparent on its right half (two texels, sampled nearest).
pub fn blended_textured_quad() -> Vec<u8> {
	let mut builder = Builder::default();
	let positions = vec![
		-0.5, -0.35, 0.0, 0.5, -0.35, 0.0, 0.5, 0.35, 0.0, -0.5, 0.35, 0.0,
	];
	let normals = [0.0, 0.0, 1.0].repeat(4);
	let uvs = vec![0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let uv = builder.floats(&uvs, 2, false);

	let index = builder.u16s(&indices, 1);
	let png = png_rgba(2, 1, &[255, 255, 255, 255, 255, 255, 255, 0]);
	let uri = format!("data:image/png;base64,{}", base64(&png));
	builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"glass","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{uv}}},"indices":{index},"material":0}}]}}],
"samplers":[{{"magFilter":9728,"minFilter":9728}}],
"images":[{{"uri":"{uri}"}}],
"textures":[{{"source":0,"sampler":0}}],
"materials":[{{"name":"glass","pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1],"baseColorTexture":{{"index":0}}}},"alphaMode":"BLEND","doubleSided":true}}]"#
	))
}

/// A double-sided card `size` metres square, lying level at the origin, whose
/// white texture is `texels` square, with mipmaps. Its material cuts it out
/// wherever `solid(column, row)` is false.
pub fn cutout_card(size: f32, texels: u32, solid: impl Fn(u32, u32) -> bool) -> Vec<u8> {
	let mut builder = Builder::default();
	let half = size * 0.5;
	let positions = vec![
		-half, 0.0, half, half, 0.0, half, half, 0.0, -half, -half, 0.0, -half,
	];
	let normals = [0.0, 1.0, 0.0].repeat(4);
	let uvs = vec![0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let uv = builder.floats(&uvs, 2, false);

	let index = builder.u16s(&indices, 1);
	let rgba: Vec<u8> = (0..texels * texels)
		.flat_map(|texel| {
			let alpha = if solid(texel % texels, texel / texels) {
				255
			} else {
				0
			};
			[255, 255, 255, alpha]
		})
		.collect();
	let uri = format!(
		"data:image/png;base64,{}",
		base64(&png_rgba(texels, texels, &rgba))
	);
	builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"card","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{uv}}},"indices":{index},"material":0}}]}}],
"images":[{{"uri":"{uri}"}}],
"textures":[{{"source":0}}],
"materials":[{{"name":"leaves","pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}},"alphaMode":"MASK","alphaCutoff":0.5,"doubleSided":true}}]"#
	))
}

/// A double-sided card `size` metres square, lying level at the origin, whose material has
/// one `alpha` all over and is cut out below 0.1. `more` goes on from its last property,
/// such as `,"extras":{}`.
pub fn veil(size: f32, alpha: f32, more: &str) -> Vec<u8> {
	let mut builder = Builder::default();
	let half = size * 0.5;
	let positions = [
		-half, 0.0, half, half, 0.0, half, half, 0.0, -half, -half, 0.0, -half,
	];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&[0.0, 1.0, 0.0].repeat(4), 3, false);
	let index = builder.u16s(&[0, 1, 2, 0, 2, 3], 1);
	builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"veil","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"veil","pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,{alpha}]}},"alphaMode":"MASK","alphaCutoff":0.1,"doubleSided":true{more}}}]"#
	))
}

/// Like [`lit_sphere`] with `doubleSided: true`, so mirrored negative-scale
/// transforms stay visible in mesh rendering for knockout hull tests.
pub fn double_sided_sphere(segments: usize) -> Vec<u8> {
	let mut builder = Builder::default();
	let rings = segments / 2;
	let mut positions = Vec::new();
	let mut normals = Vec::new();
	let mut indices = Vec::new();

	for ring in 0..=rings {
		let (sin_theta, cos_theta) = (ring as f32 / rings as f32 * std::f32::consts::PI).sin_cos();

		for step in 0..=segments {
			let (sin_phi, cos_phi) =
				(step as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
			let normal = [sin_theta * cos_phi, cos_theta, sin_theta * sin_phi];
			positions.extend(normal.map(|value| value * 0.5));
			normals.extend(normal);
		}
	}

	for ring in 0..rings {
		for step in 0..segments {
			let a = (ring * (segments + 1) + step) as u16;
			let b = a + 1;
			let c = a + segments as u16 + 1;
			let d = c + 1;
			indices.extend_from_slice(&[a, b, c, b, d, c]);
		}
	}

	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"sphere","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"grey","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1]}},"doubleSided":true}}]"#
	);
	builder.glb(&json)
}
