use crate::{
	kernel::{self, Mesh},
	texture::MAPS,
};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use leptoskit_3d::Asset;
use serde_json::{Value, json};
use std::{fmt::Write as _, fs, path::Path};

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
pub const NORMAL_OFFSET: usize = 12;
pub const TANGENT_OFFSET: usize = 24;
pub const UV0_OFFSET: usize = 40;
pub const UV1_OFFSET: usize = 48;
pub const STRIDE: usize = 56;
const SEAM_CAPACITY_PAD: usize = 128;
const JSON_CAPACITY: usize = 1400;

#[derive(Clone, Copy)]
struct CornerSlot {
	uv_bits: [u32; 2],
	tangent_bits: [u32; 4],
	index: u16,
}

struct CornerIndex {
	first: Vec<Option<CornerSlot>>,
	extras: Vec<Vec<CornerSlot>>,
	extra_slot: Vec<u32>,
}

impl CornerIndex {
	fn new(point_count: usize) -> Self {
		Self {
			first: vec![None; point_count],
			extras: Vec::new(),
			extra_slot: vec![u32::MAX; point_count],
		}
	}

	fn intern(
		&mut self,
		point_idx: usize,
		uv_bits: [u32; 2],
		tangent_bits: [u32; 4],
		mut make_index: impl FnMut() -> u16,
	) -> u16 {
		let Some(slot) = self.first[point_idx] else {
			let index = make_index();
			self.first[point_idx] = Some(CornerSlot {
				uv_bits,
				tangent_bits,
				index,
			});

			return index;
		};

		if slot.uv_bits == uv_bits && slot.tangent_bits == tangent_bits {
			return slot.index;
		}

		let bucket_idx = self.extra_slot[point_idx];

		if bucket_idx == u32::MAX {
			let index = make_index();
			self.extra_slot[point_idx] = self.extras.len() as u32;
			self.extras.push(vec![CornerSlot {
				uv_bits,
				tangent_bits,
				index,
			}]);

			return index;
		}

		let bucket = &mut self.extras[bucket_idx as usize];

		if let Some(hit) = bucket
			.iter()
			.find(|slot| slot.uv_bits == uv_bits && slot.tangent_bits == tangent_bits)
		{
			return hit.index;
		}

		let index = make_index();
		bucket.push(CornerSlot {
			uv_bits,
			tangent_bits,
			index,
		});

		index
	}
}

fn push_vertex(
	data: &mut Vec<u8>,
	mesh: &Mesh,
	visibility: &[f32],
	point_idx: usize,
	uv: [f32; 2],
	tangent: [f32; 4],
) -> u16 {
	let index = u16::try_from(data.len() / STRIDE).expect("mesh vertices fit u16");
	let pos = mesh.points[point_idx].to_array();
	let nrm = mesh.normals[point_idx].to_array();
	let attrs: [f32; 14] = [
		pos[0],
		pos[1],
		pos[2],
		nrm[0],
		nrm[1],
		nrm[2],
		tangent[0],
		tangent[1],
		tangent[2],
		tangent[3],
		uv[0],
		uv[1],
		visibility[point_idx],
		0.5,
	];

	for component in attrs {
		let value = component + 0.;
		data.extend_from_slice(&value.to_le_bytes());
	}

	index
}

// Flattens corner seams in first-use order using per-point lookup buckets.
pub fn vertex_data(mesh: &Mesh, visibility: &[f32]) -> (Vec<u8>, Vec<u16>) {
	let mut table = CornerIndex::new(mesh.points.len());
	let mut data = Vec::with_capacity((mesh.points.len() + SEAM_CAPACITY_PAD) * STRIDE);
	let mut indices = Vec::with_capacity(mesh.faces.len() * 3);

	for corner in mesh.faces.iter().flatten() {
		let point_idx = corner.point;
		let uv_bits = corner.uv.map(f32::to_bits);
		let tangent_bits = corner.tangent.map(f32::to_bits);
		let index = table.intern(point_idx, uv_bits, tangent_bits, || {
			push_vertex(
				&mut data,
				mesh,
				visibility,
				point_idx,
				corner.uv,
				corner.tangent,
			)
		});
		indices.push(index);
	}

	(data, indices)
}

pub fn encode(mesh: &Mesh) -> Vec<u8> {
	let (mut data, indices) = vertex_data(mesh, &kernel::visibility(mesh));
	let offset = data.len();
	let count = offset / STRIDE;
	let [min, max] = kernel::bounds(mesh.points.iter().copied()).map(|v| v.to_array());
	let idx_bytes = indices.len() * 2;
	data.reserve_exact(idx_bytes);

	for i in &indices {
		data.extend_from_slice(&i.to_le_bytes());
	}

	let max_json = serde_json::to_string(&max.map(f64::from)).expect("finite f32 bounds");
	let min_json = serde_json::to_string(&min.map(f64::from)).expect("finite f32 bounds");
	let mut json_str = String::with_capacity(JSON_CAPACITY);
	let _ = write!(
		&mut json_str,
		r#"{{"accessors":[{{"bufferView":0,"componentType":{FLOAT},"count":{count},"max":{max_json},"min":{min_json},"type":"VEC3"}},{{"bufferView":0,"byteOffset":{NORMAL_OFFSET},"componentType":{FLOAT},"count":{count},"type":"VEC3"}},{{"bufferView":0,"byteOffset":{TANGENT_OFFSET},"componentType":{FLOAT},"count":{count},"type":"VEC4"}},{{"bufferView":0,"byteOffset":{UV0_OFFSET},"componentType":{FLOAT},"count":{count},"type":"VEC2"}},{{"bufferView":0,"byteOffset":{UV1_OFFSET},"componentType":{FLOAT},"count":{count},"type":"VEC2"}},{{"bufferView":1,"componentType":{UNSIGNED_SHORT},"count":{},"type":"SCALAR"}}],"asset":{{"version":"2.0"}},"bufferViews":[{{"buffer":0,"byteLength":{offset},"byteStride":{STRIDE},"target":{ARRAY_BUFFER}}},{{"buffer":0,"byteLength":{idx_bytes},"byteOffset":{offset},"target":{ELEMENT_ARRAY_BUFFER}}}],"buffers":[{{"byteLength":{}}}],"extensionsRequired":["KHR_texture_basisu"],"extensionsUsed":["KHR_texture_basisu"],"images":[{{"mimeType":"image/ktx2","uri":"{}"}},{{"mimeType":"image/ktx2","uri":"{}"}},{{"mimeType":"image/ktx2","uri":"{}"}}],"materials":[{{"name":"beach_stone","normalTexture":{{"index":1}},"occlusionTexture":{{"index":2,"texCoord":1}},"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicFactor":0,"roughnessFactor":{ROUGHNESS}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"NORMAL":1,"POSITION":0,"TANGENT":2,"TEXCOORD_0":3,"TEXCOORD_1":4}},"indices":5,"material":0}}]}}],"nodes":[{{"mesh":0,"name":"beach_stone"}}],"samplers":[{{"magFilter":{LINEAR},"minFilter":{LINEAR_MIPMAP_LINEAR}}},{{"magFilter":{LINEAR},"minFilter":{LINEAR},"wrapS":{CLAMP_TO_EDGE},"wrapT":{CLAMP_TO_EDGE}}}],"scene":0,"scenes":[{{"nodes":[0]}}],"textures":[{{"extensions":{{"KHR_texture_basisu":{{"source":0}}}},"sampler":0}},{{"extensions":{{"KHR_texture_basisu":{{"source":1}}}},"sampler":0}},{{"extensions":{{"KHR_texture_basisu":{{"source":2}}}},"sampler":1}}]}}"#,
		indices.len(),
		data.len(),
		MAPS[0].name(),
		MAPS[1].name(),
		MAPS[2].name(),
	);

	let mut text = json_str.into_bytes();
	text.resize(text.len().next_multiple_of(4), b' ');
	let total_len = HEADER_BYTES + text.len() + data.len();
	let mut bytes = Vec::with_capacity(total_len);
	bytes.extend_from_slice(b"glTF");
	bytes.extend_from_slice(&2u32.to_le_bytes());
	bytes.extend_from_slice(&(total_len as u32).to_le_bytes());

	for (tag, chunk) in [(b"JSON", text.as_slice()), (b"BIN\0", data.as_slice())] {
		bytes.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
		bytes.extend_from_slice(tag);
		bytes.extend_from_slice(chunk);
	}

	bytes
}

// Inspects node identity and KHR_texture_basisu bindings in the raw GLB JSON.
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

	const EDGE_BOUNDS_METRES: [f32; 3] = [0.086, 0.024, 0.06];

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
		let size = Vec3::from_array(EDGE_BOUNDS_METRES);

		for limit in [1550, 220] {
			assert!(measure(size, limit, limit).is_ok());
			assert!(measure(size, limit + 1, limit).is_err());
			assert!(measure(size + Vec3::X * 0.0001, limit, limit).is_err());
		}
	}
}
