use crate::{
	kernel::{self, Mesh},
	texture::MAPS,
};
#[cfg(feature = "host")]
use anyhow::{Context, Result, ensure};
#[cfg(feature = "host")]
use glam::Vec3;
#[cfg(feature = "host")]
use leptoskit_3d::Asset;
use rustc_hash::FxHashMap;
#[cfg(feature = "host")]
use serde_json::Value;
use serde_json::json;
#[cfg(feature = "host")]
use std::{fs, path::Path};

// glTF uses the numeric WebGL enums even on non-GL backends.
const UNSIGNED_SHORT: u32 = 5123;
const FLOAT: u32 = 5126;
const LINEAR: u32 = 9729;
const LINEAR_MIPMAP_LINEAR: u32 = 9987;
const CLAMP_TO_EDGE: u32 = 33071;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

const ROUGHNESS: f64 = 0.68;
#[cfg(feature = "host")]
const TOLERANCE_MM: f32 = 6.;
const HEADER_BYTES: usize = 28;
#[cfg(feature = "host")]
const TENTHS_PER_METRE: f32 = 10_000.;
pub const NORMAL_OFFSET: usize = 12;
pub const TANGENT_OFFSET: usize = 24;
pub const UV0_OFFSET: usize = 40;
pub const UV1_OFFSET: usize = 48;
pub const STRIDE: usize = 56;

/// The vertices and indices of a mesh, or None when they are more than 16-bit indices reach.
// Index the full corner because UV seams and mirrored tangent frames
// must survive flattening. First use fixes the order of the vertex bytes.
pub fn vertex_data(mesh: &Mesh, visibility: &[f32]) -> Option<(Vec<u8>, Vec<u16>)> {
	let mut ids = FxHashMap::default();
	let mut data = Vec::with_capacity(mesh.points.len() * STRIDE);
	let mut indices = Vec::with_capacity(mesh.faces.len() * 3);

	for corner in mesh.faces.iter().flatten() {
		let key = (
			corner.point,
			corner.uv.map(f32::to_bits),
			corner.tangent.map(f32::to_bits),
		);
		let next = u16::try_from(data.len() / STRIDE).ok();
		let index = ids.entry(key).or_insert_with(|| {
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
			next
		});
		indices.push((*index)?);
	}

	Some((data, indices))
}

pub fn encode(mesh: &Mesh) -> Vec<u8> {
	let (mut data, indices) =
		vertex_data(mesh, &kernel::visibility(mesh)).expect("fixed stone fits u16");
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
#[cfg(feature = "host")]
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

#[cfg(feature = "host")]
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

#[cfg(feature = "host")]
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

#[cfg(all(test, feature = "host"))]
mod tangent_tests;

#[cfg(all(test, feature = "host"))]
mod tests {
	use super::*;
	use crate::stone;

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
