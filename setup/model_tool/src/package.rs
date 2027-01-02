//! One node, one primitive, textures beside the file. What is published is measured
//! from the bytes the game loader accepted, never from the mesh that produced them.
#[cfg(feature = "host")]
use crate::{
	failure::{Code, Failure, Result},
	recipe,
};
use crate::{
	glb::{self, NORMAL_OFFSET, STRIDE, TANGENT_OFFSET, UV0_OFFSET, UV1_OFFSET},
	kernel::{self, Mesh},
};
use glam::Vec3;
#[cfg(feature = "host")]
use leptoskit_3d::Asset;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
#[cfg(feature = "host")]
use std::{cell::RefCell, collections::BTreeSet, fs, path::Path};

// glTF uses the numeric WebGL enums even on non-GL backends.
const UNSIGNED_SHORT: u32 = 5123;
const FLOAT: u32 = 5126;
const LINEAR: u32 = 9729;
const LINEAR_MIPMAP_LINEAR: u32 = 9987;
const CLAMP_TO_EDGE: u32 = 33071;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

const HEADER_BYTES: usize = 28;
const MAGIC: &[u8; 4] = b"LKMB";
const FORMAT: u32 = 1;
const PREFIX_BYTES: usize = 16;
const TENTHS_PER_METRE: f32 = 10_000.;

/// A level ready for export: interleaved vertices with visibility, and their indices.
#[derive(Debug, PartialEq)]
pub struct Buffers {
	vertices: Vec<u8>,
	indices: Vec<u16>,
}

/// How a surface is lit, with the files of its textures.
pub struct Surface<'a> {
	pub name: &'a str,
	pub roughness: f64,
	pub colour_factor: Option<[f64; 3]>,
	pub colour: Option<&'a str>,
	pub normal: Option<&'a str>,
	pub visibility: Option<&'a str>,
}

/// What the reloaded file holds.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
	pub triangles: usize,
	pub vertices: usize,
	/// Distinct positions, after welding the seams that export split.
	pub points: usize,
	/// Rounded to a tenth of a millimetre, X, Y, Z.
	pub size_mm: [f64; 3],
	pub bounds_m: [[f32; 3]; 2],
	pub area_m2: f64,
	/// The share of the area whose front faces away from the centre of the bounds: 1 for
	/// a surface seen from outside, 0 for one that is inside out.
	pub outward_share: f64,
	/// What a closed surface encloses, negative when it is inside out. None when open.
	pub volume_m3: Option<f64>,
	/// Edges with a face on one side only. Zero for a closed surface.
	pub boundary_edges: usize,
	/// Edges that more than two faces share, or that two faces cross the same way.
	pub tangled_edges: usize,
}

impl Buffers {
	pub fn of(mesh: &Mesh) -> Self {
		Self::from_visibility(mesh, &kernel::visibility(mesh))
	}

	pub fn from_visibility(mesh: &Mesh, visibility: &[f32]) -> Self {
		Self::within(mesh, visibility).expect("a lattice within its limits fits 16-bit indices")
	}

	/// None when seams and tangents split the points into more vertices than indices reach.
	pub fn within(mesh: &Mesh, visibility: &[f32]) -> Option<Self> {
		let (vertices, indices) = glb::vertex_data(mesh, visibility)?;
		Some(Self { vertices, indices })
	}

	pub fn vertices(&self) -> &[u8] {
		&self.vertices
	}

	pub fn indices(&self) -> &[u16] {
		&self.indices
	}

	pub fn to_bytes(&self) -> Vec<u8> {
		let mut bytes = MAGIC.to_vec();

		for number in [
			FORMAT,
			self.vertices.len() as u32,
			self.indices.len() as u32,
		] {
			bytes.extend(number.to_le_bytes());
		}

		bytes.extend(&self.vertices);
		bytes.extend(self.indices.iter().flat_map(|index| index.to_le_bytes()));
		bytes
	}

	/// Refuses anything but a complete buffer whose indices stay inside its vertices.
	pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
		let (prefix, data) = bytes.split_at_checked(PREFIX_BYTES)?;
		let number = |at: usize| Some(u32::from_le_bytes(prefix[at..at + 4].try_into().ok()?));

		if &prefix[..4] != MAGIC || number(4)? != FORMAT {
			return None;
		}

		let (vertices, indices) = data.split_at_checked(number(8)? as usize)?;
		let count = vertices.len() / STRIDE;
		let indices: Vec<_> = indices
			.as_chunks()
			.0
			.iter()
			.map(|&pair| u16::from_le_bytes(pair))
			.collect();
		let whole = vertices.len() % STRIDE == 0
			&& indices.len() == number(12)? as usize
			&& indices.len() % 3 == 0
			&& indices.iter().all(|&index| usize::from(index) < count);
		whole.then(|| Self {
			vertices: vertices.to_vec(),
			indices,
		})
	}

	fn bounds(&self) -> [[f32; 3]; 2] {
		let positions = self.vertices.as_chunks::<STRIDE>().0.iter().map(|vertex| {
			Vec3::from_array(std::array::from_fn(|axis| {
				f32::from_le_bytes(std::array::from_fn(|byte| vertex[axis * 4 + byte]))
			}))
		});
		kernel::bounds(positions).map(|corner| corner.to_array())
	}

	/// The binary glTF for one named node with one material.
	pub fn glb(&self, node: &str, surface: &Surface) -> Vec<u8> {
		let offset = self.vertices.len();
		let count = offset / STRIDE;
		let [min, max] = self.bounds();
		let mut data = self.vertices.clone();
		data.extend(self.indices.iter().flat_map(|index| index.to_le_bytes()));
		let accessor = |kind: &str, at: usize| {
			json!({
				"bufferView": 0, "componentType": FLOAT, "count": count, "type": kind,
				"byteOffset": at
			})
		};
		let mut doc = Map::new();
		let mut put = |key: &str, value: Value| doc.insert(key.to_owned(), value);
		put("asset", json!({"version": "2.0"}));
		put("scene", json!(0));
		put("scenes", json!([{"nodes": [0]}]));
		put("nodes", json!([{"name": node, "mesh": 0}]));
		put(
			"meshes",
			json!([{"primitives": [{
				"attributes": {
					"POSITION": 0, "NORMAL": 1, "TANGENT": 2, "TEXCOORD_0": 3, "TEXCOORD_1": 4
				},
				"indices": 5,
				"material": 0
			}]}]),
		);
		put("buffers", json!([{"byteLength": data.len()}]));
		put(
			"bufferViews",
			json!([
				{"buffer": 0, "byteLength": offset, "byteStride": STRIDE, "target": ARRAY_BUFFER},
				{
					"buffer": 0, "byteOffset": offset, "byteLength": data.len() - offset,
					"target": ELEMENT_ARRAY_BUFFER
				}
			]),
		);
		put(
			"accessors",
			json!([
				{
					"bufferView": 0, "componentType": FLOAT, "count": count, "type": "VEC3",
					"min": min, "max": max
				},
				accessor("VEC3", NORMAL_OFFSET),
				accessor("VEC4", TANGENT_OFFSET),
				accessor("VEC2", UV0_OFFSET),
				accessor("VEC2", UV1_OFFSET),
				{
					"bufferView": 1, "componentType": UNSIGNED_SHORT,
					"count": self.indices.len(), "type": "SCALAR"
				}
			]),
		);
		let (material, textures) = surface.document();
		doc.insert("materials".into(), json!([material]));
		doc.extend(textures);
		frame(Value::Object(doc).to_string().into_bytes(), data)
	}
}

impl Surface<'_> {
	// Colour and normals repeat and filter across mips. Visibility is a ramp read at
	// texel centres, so it clamps and never blends into a neighbouring mip. Returns
	// the material and the document fields that its textures need.
	fn document(&self) -> (Value, Map<String, Value>) {
		let slots = [
			(self.colour, false),
			(self.normal, false),
			(self.visibility, true),
		];
		let repeats = slots.iter().any(|(file, clamp)| file.is_some() && !clamp);
		let mut images = Vec::new();
		let mut textures = Vec::new();

		let [colour, normal, visibility] = slots.map(|(file, clamp)| {
			let file = file?;
			textures.push(json!({
				"sampler": usize::from(clamp && repeats),
				"extensions": {"KHR_texture_basisu": {"source": images.len()}}
			}));
			images.push(json!({"mimeType": "image/ktx2", "uri": file}));
			Some(json!({"index": textures.len() - 1}))
		});
		let mut metal = Map::new();
		metal.insert("metallicFactor".into(), json!(0));
		metal.insert("roughnessFactor".into(), json!(self.roughness));
		metal.extend(colour.map(|slot| ("baseColorTexture".to_owned(), slot)));

		if let Some([red, green, blue]) = self.colour_factor {
			metal.insert("baseColorFactor".into(), json!([red, green, blue, 1]));
		}

		let mut material = Map::new();
		material.insert("name".into(), json!(self.name));
		material.insert("pbrMetallicRoughness".into(), Value::Object(metal));
		material.extend(normal.map(|slot| ("normalTexture".to_owned(), slot)));

		if let Some(mut slot) = visibility {
			slot["texCoord"] = json!(1);
			material.insert("occlusionTexture".into(), slot);
		}

		let mut rest = Map::new();

		if images.is_empty() {
			return (Value::Object(material), rest);
		}

		let mut samplers = Vec::new();

		if repeats {
			samplers.push(json!({"minFilter": LINEAR_MIPMAP_LINEAR, "magFilter": LINEAR}));
		}

		if self.visibility.is_some() {
			samplers.push(json!({
				"minFilter": LINEAR, "magFilter": LINEAR,
				"wrapS": CLAMP_TO_EDGE, "wrapT": CLAMP_TO_EDGE
			}));
		}

		rest.insert("samplers".into(), json!(samplers));
		rest.insert("extensionsUsed".into(), json!(["KHR_texture_basisu"]));
		rest.insert("extensionsRequired".into(), json!(["KHR_texture_basisu"]));
		rest.insert("images".into(), json!(images));
		rest.insert("textures".into(), json!(textures));
		(Value::Object(material), rest)
	}

	#[cfg(feature = "host")]
	fn files(&self) -> impl Iterator<Item = &str> {
		[self.colour, self.normal, self.visibility]
			.into_iter()
			.flatten()
	}
}

/// A glTF binary from its JSON text and its one buffer.
pub fn frame(mut text: Vec<u8>, data: Vec<u8>) -> Vec<u8> {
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

#[cfg(feature = "host")]
fn rejected(file: &str, why: impl std::fmt::Display) -> Failure {
	Failure::new(
		Code::CheckFailed,
		format!("the game loader does not accept `{file}`: {why}"),
		"report this with the recipe: the tool wrote a file it cannot read back",
	)
}

/// What the loader gets for a texture that a model names: the file of that name beside the
/// model, and nothing from anywhere else.
#[cfg(feature = "host")]
pub fn beside(folder: &Path, name: &str) -> std::result::Result<Vec<u8>, String> {
	if !recipe::names_file(name, recipe::TEXTURE_FILE) {
		return Err(format!("`{name}` is not the name of a published texture"));
	}

	fs::read(folder.join(name)).map_err(|error| format!("{name}: {error}"))
}

/// A published file as the game loader decodes it.
#[cfg(feature = "host")]
pub struct Loaded {
	pub bytes: Vec<u8>,
	pub triangles: Vec<[Vec3; 3]>,
	/// Vertices in the file, where a seam or a tangent split one point into several.
	pub vertices: usize,
}

/// Reads `dir/file` with the game loader, which must find the one named node and
/// read every texture the surface names. `textures` gives it each one by its name.
#[cfg(feature = "host")]
pub fn reload(
	dir: &Path,
	file: &str,
	node: &str,
	surface: &Surface,
	textures: impl Fn(&str) -> std::result::Result<Vec<u8>, String>,
) -> Result<Loaded> {
	let path = dir.join(file);
	let bytes = fs::read(&path).map_err(|error| Failure::io("read", &path, &error))?;
	let asked = RefCell::new(BTreeSet::new());
	let asset = Asset::from_slice_with(&bytes, |name| {
		asked.borrow_mut().insert(name.to_owned());
		textures(name)
	})
	.map_err(|error| rejected(file, error))?;
	let mut pieces = asset.pieces();
	let piece = pieces
		.next()
		.ok_or_else(|| rejected(file, "it holds no mesh"))?;

	if piece.node() != node || piece.material() != surface.name || pieces.next().is_some() {
		return Err(rejected(file, format!("expected one node `{node}`")));
	}

	if let Some(missing) = surface.files().find(|name| !asked.borrow().contains(*name)) {
		return Err(rejected(file, format!("it never read `{missing}`")));
	}

	let triangles: Vec<_> = piece.triangles().collect();
	let vertices = vertex_count(&bytes).filter(|_| !triangles.is_empty());
	drop(pieces);
	Ok(Loaded {
		vertices: vertices.ok_or_else(|| rejected(file, "it holds no triangles"))?,
		triangles,
		bytes,
	})
}

#[cfg(feature = "host")]
fn vertex_count(glb: &[u8]) -> Option<usize> {
	let length = u32::from_le_bytes(glb.get(12..16)?.try_into().ok()?) as usize;
	let doc: Value = serde_json::from_slice(glb.get(20..20 + length)?).ok()?;
	Some(doc["accessors"][0]["count"].as_u64()? as usize)
}

/// A size in millimetres as every reply gives it: to a tenth, ties to even.
pub fn size_mm([lower, upper]: [Vec3; 2]) -> [f64; 3] {
	(upper - lower)
		.to_array()
		.map(|x| f64::from((x * TENTHS_PER_METRE).round_ties_even()) / 10.)
}

/// Counts and sizes of decoded triangles. Positions that match bit for bit are one point.
#[cfg(feature = "host")]
pub fn measure(loaded: &Loaded) -> Measured {
	measure_triangles(&loaded.triangles, loaded.vertices)
}

/// Counts and sizes of triangles without loading through the host file reader.
pub fn measure_triangles(triangles: &[[Vec3; 3]], vertices: usize) -> Measured {
	let mut ids = FxHashMap::default();
	let mut edges: FxHashMap<(u32, u32), u32> = FxHashMap::default();
	ids.reserve(vertices);
	edges.reserve(3 * triangles.len());
	let [lower, upper] = kernel::bounds(triangles.iter().flatten().copied());
	let centre = ((lower + upper) / 2.).as_dvec3();
	let (mut area, mut outward, mut volume) = (0., 0., 0.);

	for triangle in triangles {
		let corners = triangle.map(|corner| {
			let key = corner.to_array().map(|x| (x + 0.).to_bits());
			let next = ids.len() as u32;
			*ids.entry(key).or_insert(next)
		});

		for side in 0..3 {
			*edges
				.entry((corners[side], corners[(side + 1) % 3]))
				.or_default() += 1;
		}

		let [a, b, c] = triangle.map(Vec3::as_dvec3);
		let front = (b - a).cross(c - a);
		let face = front.length() / 2.;
		area += face;
		volume += a.dot(b.cross(c)) / 6.;

		if front.dot((a + b + c) / 3. - centre) > 0. {
			outward += face;
		}
	}

	let boundary = edges.keys().filter(|&&(a, b)| !edges.contains_key(&(b, a)));
	let boundary_edges = boundary.count();
	let tangled_edges = edges.values().filter(|&&faces| faces > 1).count();
	Measured {
		triangles: triangles.len(),
		vertices,
		points: ids.len(),
		size_mm: size_mm([lower, upper]),
		bounds_m: [lower, upper].map(|corner| corner.to_array()),
		area_m2: area,
		outward_share: if area > 0. { outward / area } else { 0. },
		volume_m3: (boundary_edges == 0 && tangled_edges == 0).then_some(volume),
		boundary_edges,
		tangled_edges,
	}
}
