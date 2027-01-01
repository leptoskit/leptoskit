use crate::{
	kernel::{self, Mesh},
	texture::MAPS,
};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use leptoskit_3d::Asset;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

// glTF uses the numeric WebGL enums even on non-GL backends.
const UNSIGNED_SHORT: u32 = 5123;
const FLOAT: u32 = 5126;
const LINEAR: u32 = 9729;
const LINEAR_MIPMAP_LINEAR: u32 = 9987;
const CLAMP_TO_EDGE: u32 = 33071;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

const ROUGHNESS: f64 = 0.68;
const TOLERANCE_MM: f32 = 6.;
const HEADER_BYTES: usize = 28;
const TENTHS_PER_METRE: f32 = 10_000.;
const NORMAL_OFFSET: usize = 12;
const TANGENT_OFFSET: usize = 24;
const UV0_OFFSET: usize = 40;
const UV1_OFFSET: usize = 48;
const STRIDE: usize = 56;

// Index the full corner because UV seams and mirrored tangent frames
// must survive flattening. First use fixes the order of the vertex bytes.
fn vertex_data(mesh: &Mesh, visibility: &[f32]) -> (Vec<u8>, Vec<u16>) {
	let mut ids = BTreeMap::new();
	let mut data = Vec::new();
	let mut indices = Vec::with_capacity(mesh.faces.len() * 3);

	for corner in mesh.faces.iter().flatten() {
		let key = (
			corner.point,
			corner.uv.map(f32::to_bits),
			corner.tangent.map(f32::to_bits),
		);
		let index = ids.entry(key).or_insert_with(|| {
			let index = u16::try_from(data.len() / STRIDE).expect("fixed stone fits u16");
			for component in mesh.points[corner.point]
				.to_array()
				.into_iter()
				.chain(mesh.normals[corner.point].to_array())
				.chain(corner.tangent)
				.chain(corner.uv)
				.chain([visibility[corner.point], 0.5])
			{
				let value = component + 0.; // Canonicalise negative zero.
				data.extend(value.to_le_bytes());
			}
			index
		});
		indices.push(*index);
	}

	(data, indices)
}

pub fn encode(mesh: &Mesh) -> Vec<u8> {
	let (mut data, indices) = vertex_data(mesh, &kernel::visibility(mesh));
	let offset = data.len();
	let count = offset / STRIDE;
	let [min, max] = kernel::bounds(mesh.points.iter().copied()).map(|v| v.to_array());
	data.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
	let images = MAPS.map(|map| json!({"mimeType":"image/ktx2","uri":map.name()}));
	let textures = [0, 1, 2].map(|source| {
		json!({
			"sampler": usize::from(source == 2),
			"extensions": {"KHR_texture_basisu": {"source": source}}
		})
	});
	let doc = json!({
		"asset": {"version":"2.0"},
		"scene": 0,
		"scenes": [{"nodes":[0]}],
		"nodes": [{"name":"beach_stone","mesh":0}],
		"meshes": [{"primitives":[{
			"attributes": {"POSITION":0,"NORMAL":1,"TANGENT":2,"TEXCOORD_0":3,"TEXCOORD_1":4},
			"indices": 5,
			"material": 0
		}]}],
		"buffers": [{"byteLength":data.len()}],
		"bufferViews": [
			{"buffer":0,"byteLength":offset,"byteStride":STRIDE,"target":ARRAY_BUFFER},
			{"buffer":0,"byteOffset":offset,"byteLength":data.len()-offset,"target":ELEMENT_ARRAY_BUFFER}
		],
		"accessors":[
			{"bufferView":0,"componentType":FLOAT,"count":count,"type":"VEC3","min":min,"max":max},
			{"bufferView":0,"componentType":FLOAT,"count":count,"type":"VEC3","byteOffset":NORMAL_OFFSET},
			{"bufferView":0,"componentType":FLOAT,"count":count,"type":"VEC4","byteOffset":TANGENT_OFFSET},
			{"bufferView":0,"componentType":FLOAT,"count":count,"type":"VEC2","byteOffset":UV0_OFFSET},
			{"bufferView":0,"componentType":FLOAT,"count":count,"type":"VEC2","byteOffset":UV1_OFFSET},
			{"bufferView":1,"componentType":UNSIGNED_SHORT,"count":indices.len(),"type":"SCALAR"}],
		"materials": [{
			"name": "beach_stone",
			"pbrMetallicRoughness": {
				"metallicFactor": 0,
				"roughnessFactor": ROUGHNESS,
				"baseColorTexture": {"index":0}
			},
			"normalTexture": {"index":1},
			"occlusionTexture": {"index":2,"texCoord":1}
		}],
		"samplers": [
			{"minFilter":LINEAR_MIPMAP_LINEAR,"magFilter":LINEAR},
			{"minFilter":LINEAR,"magFilter":LINEAR,"wrapS":CLAMP_TO_EDGE,"wrapT":CLAMP_TO_EDGE}
		],
		"extensionsUsed": ["KHR_texture_basisu"],
		"extensionsRequired": ["KHR_texture_basisu"],
		"images": images,
		"textures": textures
	});

	let mut text = doc.to_string().into_bytes();
	text.resize(text.len().next_multiple_of(4), b' ');
	let mut bytes = b"glTF".to_vec();
	bytes.extend(2u32.to_le_bytes());
	bytes.extend(((HEADER_BYTES + text.len() + data.len()) as u32).to_le_bytes());

	for (tag, chunk) in [(b"JSON", text), (b"BIN\0", data)] {
		bytes.extend((chunk.len() as u32).to_le_bytes());
		bytes.extend(tag);
		bytes.extend(chunk);
	}

	bytes
}

// The public loader intentionally hides node fields and material slots.
// Inspect those in the original JSON and measure the actual decoded triangles.
fn inspect(doc: &Value) -> Result<()> {
	ensure!(
		doc["nodes"] == json!([{"name":"beach_stone","mesh":0}]),
		"expected one identity grip"
	);
	let prim = &doc["meshes"][0]["primitives"];
	ensure!(
		prim.as_array().is_some_and(|a| a.len() == 1),
		"expected one primitive"
	);
	let attributes = &prim[0]["attributes"];

	for key in ["TANGENT", "TEXCOORD_0", "TEXCOORD_1"] {
		ensure!(attributes[key].is_u64(), "missing {key}");
	}

	let index = |value: &Value| {
		value
			.as_u64()
			.map(|i| i as usize)
			.context("missing material or texture index")
	};
	let mat = &doc["materials"][index(&prim[0]["material"])?];

	ensure!(
		mat["occlusionTexture"]["texCoord"] == 1,
		"visibility must use UV1"
	);
	let slots = [
		&mat["pbrMetallicRoughness"]["baseColorTexture"],
		&mat["normalTexture"],
		&mat["occlusionTexture"],
	];

	for (slot, map) in slots.into_iter().zip(MAPS) {
		let texture = &doc["textures"][index(&slot["index"])?];
		let image = index(&texture["extensions"]["KHR_texture_basisu"]["source"])?;
		ensure!(
			doc["images"][image]["uri"] == map.name(),
			"expected {}",
			map.name()
		);
	}

	Ok(())
}

fn measure(size: Vec3, triangles: usize, limit: usize) -> Result<[f32; 3]> {
	let millimetres = size
		.to_array()
		.map(|x| (x * TENTHS_PER_METRE).round_ties_even() / 10.);
	ensure!(
		millimetres
			.iter()
			.zip([80., 30., 60.])
			.all(|(x, wanted)| (x - wanted).abs() <= TOLERANCE_MM),
		"out of bounds: {millimetres:?} millimetres"
	);
	ensure!(triangles <= limit, "{triangles} triangles exceed {limit}");
	Ok(millimetres)
}

pub fn reload(dir: &Path, file: &str, limit: usize) -> Result<Asset> {
	let bytes = fs::read(dir.join(file))?;
	let asset = Asset::from_slice_with(&bytes, |name| {
		fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))
	})?;
	let len = u32::from_le_bytes(
		bytes
			.get(12..16)
			.context("missing JSON header")?
			.try_into()?,
	) as usize;
	inspect(&serde_json::from_slice(
		bytes.get(20..20 + len).context("missing JSON chunk")?,
	)?)?;
	let mut pieces = asset.pieces();
	let piece = pieces.next().context("missing stone")?;
	ensure!(
		piece.node() == "beach_stone" && pieces.next().is_none(),
		"expected one decoded stone"
	);
	let [lower, upper] = kernel::bounds(piece.triangles().flatten());

	let count = piece.triangles().len();
	let millimetres = measure(upper - lower, count, limit)?;
	println!("{file} {millimetres:?} mm XYZ, {count} triangles, UV1");
	drop(pieces);
	Ok(asset)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::stone;
	use glam::Vec2;

	fn assert_uv_frame(mesh: &Mesh, min_alignment: f32) {
		let (data, indices) = vertex_data(mesh, &vec![1.; mesh.points.len()]);
		let vertices = data.as_chunks::<STRIDE>().0;
		for triangle in indices.as_chunks::<3>().0 {
			let corners = triangle.map(|i| {
				let floats = vertices[usize::from(i)].as_chunks::<4>().0;
				let read = |offset: usize| f32::from_le_bytes(floats[offset / 4]);
				let xyz = |offset| Vec3::new(read(offset), read(offset + 4), read(offset + 8));
				let uv = Vec2::new(read(UV0_OFFSET), read(UV0_OFFSET + 4));
				let tangent = xyz(TANGENT_OFFSET).extend(read(TANGENT_OFFSET + 12));
				(xyz(0), uv, xyz(NORMAL_OFFSET), tangent)
			});
			let [(a, uv, ..), (b, uv_b, ..), (c, uv_c, ..)] = corners;
			let [ab, ac] = [b - a, c - a];
			let [first, second] = [uv_b - uv, uv_c - uv];
			let det = first.perp_dot(second);
			let right = ((ab * second.y - ac * first.y) / det).normalize();
			let down = ((ac * first.x - ab * second.x) / det).normalize();

			for (_, _, normal, tangent) in corners {
				let bitangent = normal.cross(tangent.truncate()) * tangent.w;
				// Image V increases downwards, but the normal map's +Y points up.
				assert!(
					tangent.truncate().dot(right) > min_alignment,
					"{triangle:?} U"
				);
				assert!(bitangent.dot(-down) > min_alignment, "{triangle:?} V");
			}
		}
	}

	#[test]
	fn stone_uv_frames() -> Result<()> {
		for (_, n, sections, _) in crate::LEVELS {
			// Smoothing and skew allow some deviation. Each axis must stay
			// within 45 degrees of its triangle's gradient.
			let mesh = kernel::rings(n, sections, stone::point)?;
			assert_uv_frame(&mesh, std::f32::consts::FRAC_1_SQRT_2);
		}
		Ok(())
	}

	#[test]
	fn cube_uv_frames() -> Result<()> {
		let cube = Asset::box_mesh([1.; 3], leptoskit_3d::ProceduralMaterial::default());
		let mut mesh = Mesh {
			points: vec![],
			normals: vec![],
			faces: vec![],
		};
		for (i, [a, b, c]) in cube.pieces().flat_map(|p| p.triangles()).enumerate() {
			let normal = (b - a).cross(c - a).normalize();
			let start = mesh.points.len();
			mesh.points.extend([a, b, c]);
			mesh.normals.extend([normal; 3]);
			// Mirror U on alternate faces so both handednesses are required.
			let left = if i % 4 < 2 { 0. } else { 1. };
			let [bl, br, tr, tl] = [[left, 1.], [1. - left, 1.], [1. - left, 0.], [left, 0.]];
			let uv = if i % 2 == 0 {
				[bl, br, tr]
			} else {
				[bl, tr, tl]
			};
			mesh.faces.push([0, 1, 2].map(|j| kernel::Corner {
				point: start + j,
				uv: uv[j],
				tangent: [0.; 4],
			}));
		}
		bevy_mikktspace::generate_tangents(&mut mesh)?;
		assert_uv_frame(&mesh, 0.9999);
		Ok(())
	}

	#[test]
	fn grip_material_and_primitive_checks() -> Result<()> {
		let (_, segments, sections, _) = crate::LEVELS[1];
		let bytes = encode(&kernel::rings(segments, sections, stone::point)?);
		let len = u32::from_le_bytes(bytes[12..16].try_into()?) as usize;
		let doc: Value = serde_json::from_slice(&bytes[20..20 + len])?;
		inspect(&doc)?;

		let mut moved = doc.clone();
		moved["nodes"][0]["translation"] = json!([0.01, 0, 0]);
		assert!(inspect(&moved).is_err());
		for path in [
			"/nodes/0",
			"/meshes/0/primitives",
			"/materials/0/occlusionTexture/texCoord",
			"/images/0/uri",
			"/meshes/0/primitives/0/attributes/TANGENT",
		] {
			let mut broken = doc.clone();
			*broken.pointer_mut(path).unwrap() = Value::Null;
			assert!(inspect(&broken).is_err(), "{path}");
		}

		Ok(())
	}

	#[test]
	fn budget_and_millimetre_tolerance() {
		let size = Vec3::new(0.086, 0.024, 0.06);

		for limit in [1550, 220] {
			assert!(measure(size, limit, limit).is_ok());
			assert!(measure(size, limit + 1, limit).is_err());
			assert!(measure(size + Vec3::X * 0.0001, limit, limit).is_err());
		}
	}
}
