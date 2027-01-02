//! The glTF 2.0 loader: binary `.glb` and JSON `.gltf` files, with
//! `EXT_meshopt_compression`, `KHR_mesh_quantization`,
//! `KHR_materials_emissive_strength`, `KHR_materials_unlit`, and
//! `KHR_texture_transform`.

mod ground;
mod json;
mod labels;
pub mod meshopt;

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

pub(crate) use labels::write as write_labels;

use crate::asset::*;
use crate::sanitize::*;

/// Maximum number of vertex-adjacency smoothing rings applied to welded
/// outline normals via [`LoadOptions::outline_smooth_rings`] or glTF
/// `extras.outlineSmoothRings`.
pub const MAX_OUTLINE_SMOOTH_RINGS: u8 = 8;

/// Options controlling how a glTF asset is prepared at load time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadOptions {
	/// How many rings of vertex-adjacency Laplacian smoothing to apply to
	/// welded outline normals (`0` leaves the default welded hull unchanged;
	/// clamped to [`MAX_OUTLINE_SMOOTH_RINGS`]).
	///
	/// When `None`, the loader reads `extras.outlineSmoothRings` from each
	/// mesh or from the document root, defaulting to `0` when absent.
	pub outline_smooth_rings: Option<u8>,
}

/// Why a model could not load.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
	/// The file is not glTF, or its JSON does not parse.
	#[error("the file is not valid glTF: {0}")]
	Format(String),
	/// The file needs an extension the loader does not implement.
	#[error("the file requires the unsupported extension {0}")]
	Extension(String),
	/// A part of the file refers to something that is not there, or holds
	/// data of the wrong shape.
	#[error("the file is malformed: {0}")]
	Malformed(String),
	/// The file is larger than the loader's limits allow.
	#[error("the file is too large: {0}")]
	TooLarge(&'static str),
	/// A buffer or image the file names could not be read.
	#[error("{0}")]
	Resource(String),
	/// The code asks something of a part that is not in the file, or that
	/// cannot do it.
	#[error("{0}")]
	Part(String),
	/// Compressed geometry did not decode.
	#[error(transparent)]
	Meshopt(#[from] meshopt::MeshoptError),
	/// An image did not decode.
	#[error("an image did not decode: {0}")]
	Image(String),
}

fn malformed(message: impl Into<String>) -> LoadError {
	LoadError::Malformed(message.into())
}

const SUPPORTED_EXTENSIONS: &[&str] = &[
	"EXT_meshopt_compression",
	"KHR_mesh_quantization",
	"KHR_materials_emissive_strength",
	"KHR_materials_unlit",
	"KHR_materials_ior",
	"KHR_materials_specular",
	"KHR_materials_clearcoat",
	"KHR_materials_sheen",
	"KHR_materials_anisotropy",
	"KHR_materials_iridescence",
	"KHR_materials_transmission",
	"KHR_materials_volume",
	"KHR_materials_diffuse_transmission",
	"KHR_materials_scatter",
	"KHR_texture_transform",
	"KHR_texture_basisu",
];

/// glTF's accessor component types, which are OpenGL's type enums.
const BYTE: u32 = 5120;
const UNSIGNED_BYTE: u32 = 5121;
const SHORT: u32 = 5122;
const UNSIGNED_SHORT: u32 = 5123;
const UNSIGNED_INT: u32 = 5125;
const FLOAT: u32 = 5126;

/// glTF's sampler enums, also OpenGL's.
const NEAREST: u32 = 9728;
const CLAMP_TO_EDGE: u32 = 33071;
const MIRRORED_REPEAT: u32 = 33648;

/// glTF's primitive modes that draw triangles.
const TRIANGLES: u32 = 4;
const TRIANGLE_STRIP: u32 = 5;
const TRIANGLE_FAN: u32 = 6;

/// A `.glb` starts with a 12-byte header (magic, version, length), and each
/// chunk with an 8-byte one (length, type).
const GLB_HEADER: usize = 12;
const GLB_CHUNK_HEADER: usize = 8;
const GLB_VERSION: usize = 2;

/// Floats in a 4×4 matrix.
const MAT4_FLOATS: usize = 16;

/// Splits a `.glb` into its JSON and binary chunks; any other bytes are
/// taken to be JSON.
/// The embedded binary chunk of a `.glb` file alongside its byte offset.
struct BinChunk<'a> {
	offset: usize,
	bytes: &'a [u8],
}

/// Splits a `.glb` container into its JSON and optional BIN chunk (with its
/// byte offset inside `bytes`), or returns plain `.gltf` JSON with no BIN chunk.
fn container(bytes: &[u8]) -> Result<(&[u8], Option<BinChunk<'_>>), LoadError> {
	if !bytes.starts_with(b"glTF") {
		return Ok((bytes, None));
	}

	let word = |offset: usize| -> Result<usize, LoadError> {
		bytes
			.get(offset..offset + 4)
			.map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]) as usize)
			.ok_or_else(|| LoadError::Format("the binary header ends early".into()))
	};

	if word(4)? != GLB_VERSION {
		return Err(LoadError::Format(
			"only glTF 2 binaries are supported".into(),
		));
	}

	let length = word(GLB_HEADER - 4)?.min(bytes.len());
	let mut offset = GLB_HEADER;
	let mut json = None;

	let mut bin = None;

	while offset + GLB_CHUNK_HEADER <= length {
		let size = word(offset)?;
		let kind = word(offset + 4)?;
		let start = offset + GLB_CHUNK_HEADER;
		let end = start
			.checked_add(size)
			.filter(|end| *end <= length)
			.ok_or_else(|| LoadError::Format("a chunk runs past the end of the file".into()))?;

		match kind {
			0x4E4F_534A if json.is_none() => json = Some(&bytes[start..end]),

			0x004E_4942 if bin.is_none() => {
				bin = Some(BinChunk {
					offset: start,
					bytes: &bytes[start..end],
				});
			}
			_ => {}
		}

		offset = end.next_multiple_of(4);
	}

	let json = json.ok_or_else(|| LoadError::Format("the binary has no JSON chunk".into()))?;
	Ok((json, bin))
}

/// Decodes standard or URL-safe base64, ignoring whitespace and padding.
fn decode_base64(text: &str) -> Result<Vec<u8>, LoadError> {
	fn value(byte: u8) -> Option<u32> {
		Some(u32::from(match byte {
			b'A'..=b'Z' => byte - b'A',
			b'a'..=b'z' => byte - b'a' + 26,
			b'0'..=b'9' => byte - b'0' + 52,
			b'+' | b'-' => 62,
			b'/' | b'_' => 63,
			_ => return None,
		}))
	}
	let digits: Vec<u8> = text
		.bytes()
		.filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=')
		.collect();
	let mut output = Vec::with_capacity(digits.len() * 3 / 4);

	for chunk in digits.chunks(4) {
		let mut word = 0;

		for (index, byte) in chunk.iter().enumerate() {
			word |= value(*byte).ok_or_else(|| malformed("a data URI is not base64"))?
				<< (18 - index * 6);
		}

		let bytes = word.to_be_bytes();
		output.extend_from_slice(&bytes[1..chunk.len()]);
	}

	Ok(output)
}

/// Reads a buffer or image URI: an embedded `data:` URI, or a file beside the
/// model through `resolve`.
fn read_uri(
	uri: &str,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, LoadError> {
	if let Some(data) = uri.strip_prefix("data:") {
		let (header, payload) = data
			.split_once(',')
			.ok_or_else(|| malformed("a data URI has no comma"))?;

		if !header.ends_with(";base64") {
			return Err(malformed("only base64 data URIs are supported"));
		}

		return decode_base64(payload);
	}

	let path = percent_decode(uri);

	if !is_safe_asset_path(&path) {
		return Err(LoadError::Resource(format!(
			"the file refers to {path:?}, which is outside its folder"
		)));
	}

	resolve(&path).map_err(LoadError::Resource)
}

fn percent_decode(uri: &str) -> String {
	let bytes = uri.as_bytes();
	let mut output = Vec::with_capacity(bytes.len());
	let mut index = 0;

	while index < bytes.len() {
		if bytes[index] == b'%'
			&& let Some(hex) = uri.get(index + 1..index + 3)
			&& let Ok(byte) = u8::from_str_radix(hex, 16)
		{
			output.push(byte);
			index += 3;
		} else {
			output.push(bytes[index]);
			index += 1;
		}
	}

	String::from_utf8_lossy(&output).into_owned()
}

struct Document<'a> {
	reload: Option<crate::image::Reader>,
	embedded_reload: Option<(String, crate::image::RangeReader)>,
	bin_offset: Option<usize>,
	root: json::Root,
	buffers: Vec<Cow<'a, [u8]>>,
	views: Vec<Option<Vec<u8>>>,
}

fn components(kind: &str) -> Result<usize, LoadError> {
	Ok(match kind {
		"SCALAR" => 1,
		"VEC2" => 2,
		"VEC3" => 3,
		"VEC4" | "MAT2" => 4,
		"MAT3" => 9,
		"MAT4" => MAT4_FLOATS,
		_ => return Err(malformed(format!("unknown accessor type {kind}"))),
	})
}

fn component_size(component_type: u32) -> Result<usize, LoadError> {
	Ok(match component_type {
		BYTE | UNSIGNED_BYTE => 1,
		SHORT | UNSIGNED_SHORT => 2,
		UNSIGNED_INT | FLOAT => 4,
		_ => {
			return Err(malformed(format!(
				"unknown component type {component_type}"
			)));
		}
	})
}

/// Reads one component as a float, normalizing integers when asked.
fn component(bytes: &[u8], component_type: u32, normalized: bool) -> f32 {
	match (component_type, normalized) {
		(BYTE, true) => (f32::from(bytes[0] as i8) / f32::from(i8::MAX)).max(-1.0),
		(BYTE, false) => f32::from(bytes[0] as i8),
		(UNSIGNED_BYTE, true) => f32::from(bytes[0]) / f32::from(u8::MAX),
		(UNSIGNED_BYTE, false) => f32::from(bytes[0]),
		(SHORT, true) => {
			(f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / f32::from(i16::MAX)).max(-1.0)
		}
		(SHORT, false) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])),
		(UNSIGNED_SHORT, true) => {
			f32::from(u16::from_le_bytes([bytes[0], bytes[1]])) / f32::from(u16::MAX)
		}
		(UNSIGNED_SHORT, false) => f32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
		(UNSIGNED_INT, _) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32,
		_ => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
	}
}

fn integer(bytes: &[u8], component_type: u32) -> u32 {
	match component_type {
		BYTE | UNSIGNED_BYTE => u32::from(bytes[0]),
		SHORT | UNSIGNED_SHORT => u32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
		_ => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
	}
}

impl<'a> Document<'a> {
	/// Parses the JSON, checks it against the limits and the extensions
	/// this loader implements, then reads every buffer and decompresses
	/// every meshopt view once, so accessors read plain bytes.
	fn parse(
		bytes: &'a [u8],
		resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
	) -> Result<Self, LoadError> {
		if bytes.len() > MAX_ASSET_BYTES {
			return Err(LoadError::TooLarge("the file is larger than 128 MiB"));
		}

		let (json, bin_chunk) = container(bytes)?;
		let (bin_offset, bin) = match bin_chunk {
			Some(chunk) => (Some(chunk.offset), Some(chunk.bytes)),
			None => (None, None),
		};
		let root: json::Root =
			serde_json::from_slice(json).map_err(|error| LoadError::Format(error.to_string()))?;

		if !root.asset.version.starts_with('2') {
			return Err(LoadError::Format("only glTF 2.0 is supported".into()));
		}

		if let Some(extension) = root
			.extensions_required
			.iter()
			.find(|extension| !SUPPORTED_EXTENSIONS.contains(&extension.as_str()))
		{
			return Err(LoadError::Extension(extension.clone()));
		}

		if root.nodes.len() > MAX_ASSET_NODES {
			return Err(LoadError::TooLarge("the file has too many nodes"));
		}

		if root.animations.len() > MAX_CLIPS {
			return Err(LoadError::TooLarge("the file has too many animations"));
		}

		let mut buffers = Vec::with_capacity(root.buffers.len());
		let mut total = 0_usize;

		for (index, buffer) in root.buffers.iter().enumerate() {
			let data: Cow<'a, [u8]> = match (&buffer.uri, bin) {
				(Some(uri), _) => Cow::Owned(read_uri(uri, resolve)?),

				(None, Some(bin)) if index == 0 => Cow::Borrowed(bin),
				// A buffer with neither is a meshopt fallback, which the
				// compressed views replace.
				(None, _) => Cow::Borrowed(&[]),
			};

			total = total.saturating_add(data.len());

			if total > MAX_ASSET_BYTES {
				return Err(LoadError::TooLarge("the buffers are larger than 128 MiB"));
			}

			buffers.push(data);
		}

		let views = (0..root.buffer_views.len()).map(|_| None).collect();
		let mut document = Self {
			reload: None,
			embedded_reload: None,
			bin_offset,
			root,
			buffers,
			views,
		};
		document.decompress()?;
		Ok(document)
	}

	/// Decodes every meshopt-compressed buffer view up front.
	fn decompress(&mut self) -> Result<(), LoadError> {
		let mut total = 0_usize;

		for (index, view) in self.root.buffer_views.iter().enumerate() {
			let Some(compressed) = view
				.extensions
				.as_ref()
				.and_then(|ext| ext.meshopt.as_ref())
			else {
				continue;
			};
			let source = self
				.buffers
				.get(compressed.buffer)
				.and_then(|buffer| {
					buffer.get(
						compressed.byte_offset
							..compressed.byte_offset.checked_add(compressed.byte_length)?,
					)
				})
				.ok_or_else(|| malformed("a compressed view runs past its buffer"))?;
			let size = compressed
				.count
				.checked_mul(compressed.byte_stride)
				.ok_or(LoadError::TooLarge("a compressed view is too large"))?;
			total = total.saturating_add(size);

			if total > MAX_ASSET_BYTES * 2 {
				return Err(LoadError::TooLarge("the decompressed views are too large"));
			}

			let mode = match compressed.mode.as_str() {
				"ATTRIBUTES" => meshopt::Mode::Attributes,
				"TRIANGLES" => meshopt::Mode::Triangles,
				"INDICES" => meshopt::Mode::Indices,
				_ => return Err(malformed("an unknown meshopt mode")),
			};

			let filter = match compressed.filter.as_deref().unwrap_or("NONE") {
				"NONE" => meshopt::Filter::None,
				"OCTAHEDRAL" => meshopt::Filter::Octahedral,
				"QUATERNION" => meshopt::Filter::Quaternion,
				"EXPONENTIAL" => meshopt::Filter::Exponential,
				_ => return Err(malformed("an unknown meshopt filter")),
			};

			let decoded = meshopt::decode(
				source,
				compressed.count,
				compressed.byte_stride,
				mode,
				filter,
			)?;
			self.views[index] = Some(decoded);
		}

		Ok(())
	}

	fn view(&self, index: usize) -> Result<(&[u8], Option<usize>), LoadError> {
		let view = self
			.root
			.buffer_views
			.get(index)
			.ok_or_else(|| malformed("an accessor names a missing buffer view"))?;

		if let Some(decoded) = &self.views[index] {
			return Ok((decoded, view.byte_stride));
		}

		let buffer = self
			.buffers
			.get(view.buffer)
			.ok_or_else(|| malformed("a buffer view names a missing buffer"))?;
		let end = view
			.byte_offset
			.checked_add(view.byte_length)
			.ok_or_else(|| malformed("a buffer view overflows"))?;
		let bytes = buffer
			.get(view.byte_offset..end)
			.ok_or_else(|| malformed("a buffer view runs past its buffer"))?;
		Ok((bytes, view.byte_stride))
	}

	/// Returns the exact byte range of `view_index` inside the original `.glb` file
	/// when it points directly into the embedded BIN chunk (uncompressed).
	fn embedded_range(&self, view_index: usize) -> Option<std::ops::Range<usize>> {
		let bin_offset = self.bin_offset?;

		if self.views.get(view_index)?.is_some() {
			return None;
		}

		let view = self.root.buffer_views.get(view_index)?;

		if view.buffer != 0 || self.root.buffers.first()?.uri.is_some() {
			return None;
		}

		let start = bin_offset.checked_add(view.byte_offset)?;
		let end = start.checked_add(view.byte_length)?;
		Some(start..end)
	}

	fn accessor(&self, index: usize) -> Result<&json::Accessor, LoadError> {
		self.root
			.accessors
			.get(index)
			.ok_or_else(|| malformed("a missing accessor"))
	}

	/// Calls `each` with every element's bytes, in order, sparse values
	/// included.
	fn elements(
		&self,
		index: usize,
		mut each: impl FnMut(usize, &[u8]),
	) -> Result<(usize, &json::Accessor), LoadError> {
		let accessor = self.accessor(index)?;
		let width = components(&accessor.kind)?;
		let size = component_size(accessor.component_type)?;
		let element = width * size;

		if accessor.count > MAX_ASSET_INDICES {
			return Err(LoadError::TooLarge("an accessor has too many elements"));
		}

		if let Some(view) = accessor.buffer_view {
			let (bytes, stride) = self.view(view)?;
			let stride = stride.unwrap_or(element).max(element);

			// The last element ends `element` bytes past its stride, not a
			// whole stride.
			let end = match accessor.count {
				0 => 0,
				count => accessor
					.byte_offset
					.checked_add(stride * (count - 1) + element)
					.ok_or_else(|| malformed("an accessor overflows"))?,
			};

			if end > bytes.len() {
				return Err(malformed("an accessor runs past its buffer view"));
			}

			for item in 0..accessor.count {
				let start = accessor.byte_offset + item * stride;
				each(item, &bytes[start..start + element]);
			}
		} else {
			let zeros = vec![0; element];

			for item in 0..accessor.count {
				each(item, &zeros);
			}
		}

		if let Some(sparse) = &accessor.sparse {
			if sparse.count > accessor.count {
				return Err(malformed("a sparse accessor replaces more than it holds"));
			}

			let (indices, _) = self.view(sparse.indices.buffer_view)?;
			let (values, _) = self.view(sparse.values.buffer_view)?;
			let index_size = component_size(sparse.indices.component_type)?;

			for item in 0..sparse.count {
				let index_offset = sparse.indices.byte_offset + item * index_size;
				let target = indices
					.get(index_offset..index_offset + index_size)
					.map(|bytes| integer(bytes, sparse.indices.component_type) as usize)
					.filter(|target| *target < accessor.count)
					.ok_or_else(|| malformed("a sparse index is out of range"))?;
				let value_offset = sparse.values.byte_offset + item * element;
				let value = values
					.get(value_offset..value_offset + element)
					.ok_or_else(|| malformed("a sparse value runs past its view"))?;
				each(target, value);
			}
		}

		Ok((width, accessor))
	}

	/// Reads an accessor as floats, `width` per element.
	fn floats(&self, index: usize) -> Result<(Vec<f32>, usize), LoadError> {
		let accessor = self.accessor(index)?;
		let width = components(&accessor.kind)?;
		let size = component_size(accessor.component_type)?;
		let (component_type, normalized) = (accessor.component_type, accessor.normalized);
		let mut values = vec![0.0; accessor.count * width];
		self.elements(index, |item, bytes| {
			for (slot, chunk) in values[item * width..(item + 1) * width]
				.iter_mut()
				.zip(bytes.chunks_exact(size))
			{
				*slot = component(chunk, component_type, normalized);
			}
		})?;
		Ok((values, width))
	}

	/// Reads an accessor of unsigned integers, `width` per element.
	fn integers(&self, index: usize) -> Result<(Vec<u32>, usize), LoadError> {
		let accessor = self.accessor(index)?;
		let width = components(&accessor.kind)?;
		let size = component_size(accessor.component_type)?;
		let component_type = accessor.component_type;

		if component_type == FLOAT {
			return Err(malformed("indices or joints must be integers"));
		}

		let mut values = vec![0; accessor.count * width];
		self.elements(index, |item, bytes| {
			for (slot, chunk) in values[item * width..(item + 1) * width]
				.iter_mut()
				.zip(bytes.chunks_exact(size))
			{
				*slot = integer(chunk, component_type);
			}
		})?;

		Ok((values, width))
	}

	fn count(&self, index: usize) -> Result<usize, LoadError> {
		Ok(self.accessor(index)?.count)
	}
}

/// Loads a model from the bytes of a `.glb` or `.gltf` file with default
/// [`LoadOptions`]. `resolve` reads a file the model refers to by a relative
/// path, such as a `.bin` buffer or a texture beside a `.gltf`; it is never
/// asked for a path outside the model's folder.
pub(crate) fn load(
	bytes: &[u8],
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Asset, LoadError> {
	load_with_options(bytes, LoadOptions::default(), resolve)
}

/// Loads a model from `.glb` or `.gltf` bytes with explicit [`LoadOptions`].
pub(crate) fn load_with_options(
	bytes: &[u8],
	options: LoadOptions,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Asset, LoadError> {
	load_model(bytes, options, resolve, None, None)
}

pub(crate) fn load_model(
	bytes: &[u8],
	options: LoadOptions,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
	reload: Option<crate::image::Reader>,
	embedded_reload: Option<(String, crate::image::RangeReader)>,
) -> Result<Asset, LoadError> {
	let mut document = Document::parse(bytes, resolve)?;
	document.reload = reload;
	document.embedded_reload = embedded_reload;
	let mut asset = Asset::default();
	load_nodes(&document, &mut asset)?;
	load_materials(&document, &mut asset, resolve)?;
	load_meshes(&document, &mut asset)?;
	load_skins(&document, &mut asset)?;
	load_clips(&document, &mut asset)?;
	asset.units = rest_units(&asset);
	smooth_outline_normals(&document, &mut asset, options);
	build_knockout_vertices(&mut asset);
	asset.trim();
	Ok(asset)
}

/// How long one unit of each node's mesh space is, in the model's metres,
/// in its rest pose: the scale a quantized mesh's node or skin undoes. Ink
/// drawn on a surface measures its noise and hatching in these units, so it
/// keeps one size whatever the file's units, and stays fixed to the surface
/// however the model moves.
fn rest_units(asset: &Asset) -> Vec<f32> {
	let scale = |matrix: Mat4| {
		let scale = matrix.determinant().abs().cbrt();

		if scale.is_finite() && scale > 0.0 {
			scale
		} else {
			1.0
		}
	};

	asset.rest_places().into_iter().map(scale).collect()
}

/// Standard IEEE CRC-32, used to derive deterministic per-part seeds from
/// node names without adding a crate dependency.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
	let mut crc = 0xFFFF_FFFF_u32;

	for &byte in bytes {
		crc ^= u32::from(byte);

		for _ in 0..8 {
			let mask = (crc & 1).wrapping_neg();
			crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
		}
	}

	!crc
}

fn load_nodes(document: &Document<'_>, asset: &mut Asset) -> Result<(), LoadError> {
	let root = &document.root;
	let mut parents = vec![None; root.nodes.len()];

	for (index, node) in root.nodes.iter().enumerate() {
		for &child in &node.children {
			if child >= root.nodes.len() || child == index {
				return Err(malformed("a node has a missing child"));
			}

			if parents[child].replace(index).is_some() {
				return Err(malformed("a node has two parents"));
			}
		}
	}

	for (index, node) in root.nodes.iter().enumerate() {
		let (scale, rotation, translation) = match node.matrix {
			Some(matrix) => Mat4::from_cols_array(&matrix).to_scale_rotation_translation(),
			None => (
				Vec3::from(node.scale.unwrap_or([1.0; 3])),
				Quat::from_array(node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0])).normalize(),
				Vec3::from(node.translation.unwrap_or([0.0; 3])),
			),
		};

		if node.mesh.is_some_and(|mesh| mesh >= root.meshes.len())
			|| node.skin.is_some_and(|skin| skin >= root.skins.len())
		{
			return Err(malformed("a node names a missing mesh or skin"));
		}

		let rotation = if rotation.is_finite() {
			rotation
		} else {
			Quat::IDENTITY
		};

		let name = node.name.clone().unwrap_or_else(|| format!("node{index}"));
		asset.seeds.push(crc32(name.as_bytes()));
		asset.names.entry(name.clone()).or_insert(index);
		asset.nodes.push(AssetNode {
			name,
			parent: parents[index],
			children: node.children.clone(),
			translation,
			rotation,

			scale,
			mesh: node.mesh,
			skin: node.skin,
			weights: node.weights.clone(),
		});
	}

	// A cycle leaves nodes with parents but never reached from a root.
	let scene = root
		.scene
		.and_then(|scene| root.scenes.get(scene))
		.or(root.scenes.first());

	asset.roots = match scene {
		Some(scene) => scene.nodes.clone(),
		None => (0..root.nodes.len())
			.filter(|index| parents[*index].is_none())
			.collect(),
	};

	if asset
		.roots
		.iter()
		.any(|root| *root >= asset.nodes.len() || parents[*root].is_some())
	{
		return Err(malformed("a scene's root is missing or has a parent"));
	}
	let mut reached = vec![false; asset.nodes.len()];
	let mut stack = asset.roots.clone();

	while let Some(index) = stack.pop() {
		if std::mem::replace(&mut reached[index], true) {
			return Err(malformed("the node tree has a cycle"));
		}

		stack.extend(asset.nodes[index].children.iter().copied());
	}

	Ok(())
}

fn texture_ref(
	document: &Document<'_>,
	index: usize,
	tex_coord: u32,
) -> Result<Option<TextureRef>, LoadError> {
	if tex_coord > 1 {
		return Ok(None);
	}

	let texture = document
		.root
		.textures
		.get(index)
		.ok_or_else(|| malformed("a material names a missing texture"))?;
	let Some(image) = texture
		.extensions
		.basisu
		.as_ref()
		.and_then(|b| b.source)
		.or(texture.source)
	else {
		return Ok(None);
	};

	if image >= document.root.images.len() {
		return Err(malformed("a texture names a missing image"));
	}

	let sampler = texture
		.sampler
		.and_then(|sampler| document.root.samplers.get(sampler));

	let wrap = |mode: Option<u32>| match mode {
		Some(CLAMP_TO_EDGE) => 0,
		Some(MIRRORED_REPEAT) => 2,
		_ => 1,
	};

	Ok(Some(TextureRef {
		image,
		sampler: SamplerDesc {
			nearest: sampler.and_then(|sampler| sampler.mag_filter) == Some(NEAREST),
			repeat_u: wrap(sampler.and_then(|sampler| sampler.wrap_s)),
			repeat_v: wrap(sampler.and_then(|sampler| sampler.wrap_t)),
		},
		tex_coord: tex_coord as u8,
	}))
}

/// The texture coordinate set a texture reads: its own, unless its
/// `KHR_texture_transform` names another.
fn coordinate_set(tex_coord: u32, extensions: &json::TextureInfoExtensions) -> u32 {
	extensions
		.texture_transform
		.as_ref()
		.and_then(|transform| transform.tex_coord)
		.unwrap_or(tex_coord)
}

/// A `KHR_texture_transform`, baked into a primitive's texture coordinates
/// as they load. Every texture of a material samples the one set the
/// loader reads, so one transform serves them all: that of the first
/// texture reading the set, looking at the base color texture first, then
/// the emissive, metallic-roughness, normal and occlusion ones. gltfpack
/// gives every texture of a material the same one, the scale and offset
/// that undo its quantization.
#[derive(Clone, Copy, Debug, PartialEq)]
struct UvTransform {
	offset: [f32; 2],
	rotation: f32,
	scale: [f32; 2],
}

impl UvTransform {
	fn of_primitive(document: &Document<'_>, primitive: &json::Primitive) -> Option<Self> {
		let material = document.root.materials.get(primitive.material?)?;
		let pbr = &material.pbr_metallic_roughness;
		let infos = [
			pbr.base_color_texture
				.as_ref()
				.map(|t| (t.tex_coord, &t.extensions)),
			material
				.emissive_texture
				.as_ref()
				.map(|t| (t.tex_coord, &t.extensions)),
			pbr.metallic_roughness_texture
				.as_ref()
				.map(|t| (t.tex_coord, &t.extensions)),
			material
				.normal_texture
				.as_ref()
				.map(|t| (t.tex_coord, &t.extensions)),
			material
				.occlusion_texture
				.as_ref()
				.map(|t| (t.tex_coord, &t.extensions)),
		];

		infos
			.into_iter()
			.flatten()
			.find(|(tex_coord, extensions)| coordinate_set(*tex_coord, extensions) == 0)
			.and_then(|(_, extensions)| extensions.texture_transform.as_ref())
			.map(Self::new)
	}

	fn new(transform: &json::TextureTransform) -> Self {
		Self {
			offset: transform.offset.map(|value| finite(value, 0.0)),
			rotation: finite(transform.rotation, 0.0),
			scale: transform.scale.map(|value| finite(value, 1.0)),
		}
	}

	/// The specification's matrix: translation, then rotation, then scale.
	fn apply(self, [u, v]: [f32; 2]) -> [f32; 2] {
		let (sin, cos) = self.rotation.sin_cos();
		let (u, v) = (u * self.scale[0], v * self.scale[1]);

		[
			self.offset[0] + cos * u + sin * v,
			self.offset[1] - sin * u + cos * v,
		]
	}
}

/// `value`, or `fallback` if it is no number.
fn finite(value: f32, fallback: f32) -> f32 {
	if value.is_finite() { value } else { fallback }
}

/// What becomes of the light that gets into a material.
struct Inside {
	/// The share that comes out as through glass.
	transmission: f32,
	thin: Option<Thin>,
	scatter: Option<Scatter>,
}

/// Reads what `extensions` say of the light that gets in, with `texture` to look up
/// their textures.
fn inside_of(
	extensions: &json::MaterialExtensions,
	mut texture: impl FnMut(&Option<json::TextureInfo>) -> Result<Option<TextureRef>, LoadError>,
) -> Result<Inside, LoadError> {
	let transmission = extensions
		.transmission
		.as_ref()
		.map_or(0.0, |v| finite(v.transmission_factor, 0.0).clamp(0.0, 1.0));
	let thin = match &extensions.diffuse_transmission {
		Some(sheet) if sheet.diffuse_transmission_factor > 0.0 => Some(Thin {
			share: sheet.diffuse_transmission_factor.min(1.0),
			share_texture: texture(&sheet.diffuse_transmission_texture)?,
			color: sheet
				.diffuse_transmission_color_factor
				.map(|value| finite(value, 1.0).clamp(0.0, 1.0)),
			color_texture: texture(&sheet.diffuse_transmission_color_texture)?,
		}),
		_ => None,
	};
	let clear = Inside {
		transmission,
		thin,
		scatter: None,
	};
	let Some(scatter) = &extensions.scatter else {
		return Ok(clear);
	};

	if transmission <= 0.0 || scatter.scatter_strength_factor <= 0.0 {
		return Ok(clear);
	}

	let strength = scatter.scatter_strength_factor.min(1.0);
	let forward = finite(scatter.scatter_anisotropy, 0.0).clamp(-0.999, 0.999);
	let mut sheet = Thin {
		share: transmission,
		share_texture: None,
		color: scatter
			.multiscatter_color_factor
			.map(|value| finite(value, 1.0).clamp(0.0, 1.0)),
		color_texture: texture(&scatter.multiscatter_color_texture)?,
	};
	let body = extensions.volume.as_ref();

	let Some(volume) = body.filter(|volume| volume.thickness_factor > 0.0) else {
		// Without a volume it is a sheet that lets some of what it scatters through,
		// and the rest of what gets in as glass does.
		sheet.share *= strength * (1.0 + forward) / 2.0;
		return Ok(Inside {
			transmission: transmission * (1.0 - strength),
			thin: Some(sheet),
			scatter: None,
		});
	};
	let path = Scatter::path(
		finite(volume.attenuation_distance, f32::MAX).max(0.0),
		volume.attenuation_color.map(|value| finite(value, 1.0)),
		forward,
	);
	sheet.color = sheet.color.map(|value| value * strength);

	Ok(Inside {
		// What gets in does not come out as through glass.
		transmission: 0.0,
		thin: clear.thin,
		scatter: Some(Scatter {
			sheet,
			path,
			thickness: volume.thickness_factor.min(Scatter::THICKEST),
			thickness_texture: texture(&volume.thickness_texture)?,
		}),
	})
}

/// What the file says about the shadow of a cut-out `material`.
fn mask_shadow(material: &json::Material) -> MaskShadow {
	let extras = material.extras.as_ref();
	let by_alpha = extras.and_then(|extras| extras.get("shadow_by_alpha"));

	match by_alpha {
		Some(serde_json::Value::Bool(true)) => MaskShadow::ByAlpha,
		_ => MaskShadow::AtCutoff,
	}
}

/// Reads the materials, then appends a default one for primitives that
/// name none.
#[allow(clippy::too_many_lines)]
fn load_materials(
	document: &Document<'_>,
	asset: &mut Asset,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<(), LoadError> {
	let mut used = vec![false; document.root.images.len()];
	let mut grounds = ground::Grounds::default();

	for material in &document.root.materials {
		let pbr = &material.pbr_metallic_roughness;
		let ext = &material.extensions;
		let mut slot = |info: Option<(usize, u32)>| -> Result<Option<TextureRef>, LoadError> {
			let Some((index, tex_coord)) = info else {
				return Ok(None);
			};
			let texture = texture_ref(document, index, tex_coord)?;

			if let Some(texture) = texture {
				used[texture.image] = true;
			}

			Ok(texture)
		};
		let mut texture = |info: &Option<json::TextureInfo>| {
			let info = info.as_ref();
			slot(info.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))))
		};
		let Inside {
			transmission,
			thin,
			scatter,
		} = inside_of(ext, &mut texture)?;

		asset.materials.push(Material {
			name: material.name.clone().unwrap_or_default(),
			base_color: pbr
				.base_color_factor
				.map(|value| finite(value, 1.0).clamp(0.0, 1.0)),
			base_color_texture: slot(
				pbr.base_color_texture
					.as_ref()
					.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))),
			)?,
			metallic: finite(pbr.metallic_factor, 1.0).clamp(0.0, 1.0),
			roughness: finite(pbr.roughness_factor, 1.0).clamp(0.0, 1.0),
			metallic_roughness_texture: slot(
				pbr.metallic_roughness_texture
					.as_ref()
					.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))),
			)?,
			normal_texture: slot(
				material
					.normal_texture
					.as_ref()
					.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))),
			)?,
			normal_scale: material
				.normal_texture
				.as_ref()
				.map_or(1.0, |t| finite(t.scale, 1.0)),
			occlusion_texture: slot(
				material
					.occlusion_texture
					.as_ref()
					.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))),
			)?,
			occlusion_strength: material
				.occlusion_texture
				.as_ref()
				.map_or(1.0, |t| finite(t.strength, 1.0).clamp(0.0, 1.0)),
			emissive: material
				.emissive_factor
				.map(|value| finite(value, 0.0).clamp(0.0, 1.0)),
			emissive_texture: slot(
				material
					.emissive_texture
					.as_ref()
					.map(|t| (t.index, coordinate_set(t.tex_coord, &t.extensions))),
			)?,
			emissive_strength: ext.emissive_strength.as_ref().map_or(1.0, |strength| {
				finite(strength.emissive_strength, 1.0).clamp(0.0, MAX_INTENSITY)
			}),
			alpha: match material.alpha_mode.as_str() {
				"MASK" => AlphaMode::Mask(finite(material.alpha_cutoff, 0.5).clamp(0.0, 1.0)),
				"BLEND" => AlphaMode::Blend,
				_ => AlphaMode::Opaque,
			},
			mask_shadow: mask_shadow(material),
			double_sided: material.double_sided,
			unlit: ext.unlit.is_some(),
			tidal: false,
			ior: ext
				.ior
				.as_ref()
				.map_or(1.5, |v| finite(v.ior, 1.5).clamp(1.0, 3.0)),
			specular_factor: ext
				.specular
				.as_ref()
				.map_or(1.0, |v| finite(v.specular_factor, 1.0).clamp(0.0, 1.0)),
			specular_texture: ext
				.specular
				.as_ref()
				.and_then(|v| v.specular_texture.as_ref())
				.map(|t| {
					texture_ref(
						document,
						t.index,
						coordinate_set(t.tex_coord, &t.extensions),
					)
				})
				.transpose()?
				.flatten(),
			specular_color: ext.specular.as_ref().map_or([1.0; 3], |v| {
				v.specular_color_factor
					.map(|c| finite(c, 1.0).clamp(0.0, 1.0))
			}),
			clearcoat: ext
				.clearcoat
				.as_ref()
				.map_or(0.0, |v| finite(v.clearcoat_factor, 0.0).clamp(0.0, 1.0)),
			clearcoat_roughness: ext.clearcoat.as_ref().map_or(0.0, |v| {
				finite(v.clearcoat_roughness_factor, 0.0).clamp(0.0, 1.0)
			}),
			sheen_color: ext.sheen.as_ref().map_or([0.0; 3], |v| {
				v.sheen_color_factor.map(|c| finite(c, 0.0).clamp(0.0, 1.0))
			}),
			sheen_roughness: ext.sheen.as_ref().map_or(0.0, |v| {
				finite(v.sheen_roughness_factor, 0.0).clamp(0.0, 1.0)
			}),
			anisotropy: ext
				.anisotropy
				.as_ref()
				.map_or(0.0, |v| finite(v.anisotropy_strength, 0.0).clamp(-1.0, 1.0)),
			anisotropy_rotation: ext
				.anisotropy
				.as_ref()
				.map_or(0.0, |v| finite(v.anisotropy_rotation, 0.0)),
			iridescence: ext
				.iridescence
				.as_ref()
				.map_or(0.0, |v| finite(v.iridescence_factor, 0.0).clamp(0.0, 1.0)),
			iridescence_ior: ext
				.iridescence
				.as_ref()
				.map_or(1.3, |v| finite(v.iridescence_ior, 1.3).clamp(1.0, 3.0)),
			iridescence_thickness: ext.iridescence.as_ref().map_or(400.0, |v| {
				finite(v.iridescence_thickness_maximum, 400.0).clamp(100.0, 1200.0)
			}),
			transmission,
			thickness: ext
				.volume
				.as_ref()
				.map_or(0.0, |v| finite(v.thickness_factor, 0.0).max(0.0)),
			attenuation_distance: ext.volume.as_ref().map_or(f32::INFINITY, |v| {
				if v.attenuation_distance.is_finite() && v.attenuation_distance > 0.0 {
					v.attenuation_distance
				} else {
					f32::INFINITY
				}
			}),
			attenuation_color: ext.volume.as_ref().map_or([1.0; 3], |v| {
				v.attenuation_color.map(|c| finite(c, 1.0).clamp(0.0, 1.0))
			}),
			thin,
			scatter,
			ground: grounds.read(material, document, resolve)?,
		});
	}

	asset.grounds = grounds.loaded;

	// The default material, for primitives that name none.
	asset.materials.push(Material::default());

	for (index, image) in document.root.images.iter().enumerate() {
		asset.images.push(if used[index] {
			load_image(document, image, resolve)?
		} else {
			Image::from_pixels(1, 1, vec![255; 4]).into()
		});
	}

	Ok(())
}

fn load_image(
	document: &Document<'_>,
	image: &json::Image,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<NamedImage, LoadError> {
	let owned;

	let bytes: &[u8] = match (&image.uri, image.buffer_view) {
		(_, Some(view)) => document.view(view)?.0,
		(Some(uri), None) => {
			owned = read_uri(uri, resolve)?;
			&owned
		}
		(None, None) => return Err(malformed("an image has neither a URI nor a buffer view")),
	};

	// A `data:` URI is the whole image, not a name for it.
	let uri = image.uri.as_deref().filter(|uri| !uri.starts_with("data:"));
	let name = image.name.as_deref().or(uri).unwrap_or_default().to_owned();

	if let Some(view) = image.buffer_view {
		let loader = document
			.embedded_reload
			.as_ref()
			.zip(document.embedded_range(view))
			.map(|((label, reader), range)| {
				let reader = reader.clone();
				let load: crate::image::BytesLoader =
					std::sync::Arc::new(move || reader(range.clone()));
				(format!("{label}#{view}"), load)
			});

		return NamedImage::new_with_loader(name, bytes, loader).map_err(LoadError::Image);
	}

	let reload = uri
		.zip(document.reload.as_ref())
		.map(|(path, read)| (percent_decode(path), read.clone()));
	NamedImage::new(name, bytes, reload).map_err(LoadError::Image)
}

/// The vertex count of a primitive: its `POSITION` accessor's.
fn primitive_vertices(
	document: &Document<'_>,
	primitive: &json::Primitive,
) -> Result<usize, LoadError> {
	let position = primitive
		.attributes
		.get("POSITION")
		.ok_or_else(|| malformed("a primitive has no positions"))?;
	document.count(*position)
}

/// Turns strips and fans into a triangle list.
fn triangle_list(mode: u32, indices: Vec<u32>) -> Vec<u32> {
	// A strip flips every other triangle's winding, which the list keeps by
	// swapping that triangle's first two corners.
	let strip = |index: usize| {
		let [first, second] = if index.is_multiple_of(2) {
			[index, index + 1]
		} else {
			[index + 1, index]
		};

		[indices[first], indices[second], indices[index + 2]]
	};

	match mode {
		TRIANGLE_STRIP => (0..indices.len().saturating_sub(2))
			.flat_map(strip)
			.collect(),
		TRIANGLE_FAN => (1..indices.len().saturating_sub(1))
			.flat_map(|index| [indices[0], indices[index], indices[index + 1]])
			.collect(),
		_ => {
			let mut indices = indices;
			indices.truncate(indices.len() / 3 * 3);
			indices
		}
	}
}

/// Smooth normals weighted by triangle area, for meshes that have none.
fn computed_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
	let mut normals = vec![Vec3::ZERO; positions.len()];

	for triangle in indices.as_chunks::<3>().0 {
		let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(|index| index as usize);
		let normal = (positions[b] - positions[a]).cross(positions[c] - positions[a]);

		for index in [a, b, c] {
			normals[index] += normal;
		}
	}

	normals
		.into_iter()
		.map(|normal| normal.try_normalize().unwrap_or(Vec3::Y))
		.collect()
}

/// Reads a primitive's vertex attributes, each checked to hold one element
/// per vertex.
struct Attributes<'a, 'd> {
	document: &'a Document<'d>,
	primitive: &'a json::Primitive,
	count: usize,
}

impl Attributes<'_, '_> {
	fn attribute(&self, name: &str) -> Option<usize> {
		self.primitive.attributes.get(name).copied()
	}

	/// Reads an attribute as `width` floats per vertex, dropping any
	/// components past `width`.
	fn read(&self, index: usize, width: usize) -> Result<Vec<f32>, LoadError> {
		let (values, actual) = self.document.floats(index)?;

		if values.len() / actual.max(1) != self.count || actual < width {
			return Err(malformed("an attribute's count or type does not match"));
		}

		Ok(values
			.chunks_exact(actual)
			.flat_map(|chunk| chunk[..width].to_vec())
			.collect())
	}

	/// Vertex colours as RGBA bytes; white where the primitive has none.
	fn colors(&self) -> Result<Vec<[u8; 4]>, LoadError> {
		let Some(index) = self.attribute("COLOR_0") else {
			return Ok(vec![[u8::MAX; 4]; self.count]);
		};
		let (values, width) = self.document.floats(index)?;

		if values.len() / width.max(1) != self.count || !(3..=4).contains(&width) {
			return Err(malformed("COLOR_0 must be VEC3 or VEC4 per vertex"));
		}

		let byte = |value: f32| (value.clamp(0.0, 1.0) * f32::from(u8::MAX)).round() as u8;

		// A missing alpha is opaque.
		Ok(values
			.chunks_exact(width)
			.map(|chunk| [0, 1, 2, 3].map(|index| byte(chunk.get(index).copied().unwrap_or(1.0))))
			.collect())
	}

	/// Each vertex's ink weight, as [`InkVertex::weight`] stores it: twice
	/// `COLOR_1`'s red channel, so 0.5 is the part's line, 0 none, and 1 a
	/// line twice as heavy. `COLOR_1`'s green, blue, and alpha channels are
	/// reserved for app-specific masks and ignored by the renderer. A
	/// primitive without `COLOR_1` has the part's line throughout.
	fn ink_weights(&self) -> Result<Vec<i8>, LoadError> {
		let Some(index) = self.attribute("COLOR_1") else {
			return Ok(vec![0; self.count]);
		};
		let (values, width) = self.document.floats(index)?;

		if values.len() / width.max(1) != self.count || !(3..=4).contains(&width) {
			return Err(malformed("COLOR_1 must be VEC3 or VEC4 per vertex"));
		}

		Ok(values
			.chunks_exact(width)
			.map(|chunk| ink_weight_byte(chunk[0]))
			.collect())
	}
}

/// `COLOR_1`'s red channel as an ink weight minus one, in signed normalized
/// bytes: 0 is -127 (no line), 0.5 is 0 (the part's line), 1 is 127.
fn ink_weight_byte(red: f32) -> i8 {
	let red = if red.is_finite() {
		red.clamp(0.0, 1.0)
	} else {
		0.5
	};

	((red * 2.0 - 1.0) * 127.0).round() as i8
}

fn find_root(parent: &mut [usize], mut index: usize) -> usize {
	while parent[index] != index {
		parent[index] = parent[parent[index]];
		index = parent[index];
	}

	index
}

fn union_roots(parent: &mut [usize], a: usize, b: usize) {
	let root_a = find_root(parent, a);
	let root_b = find_root(parent, b);

	if root_a != root_b {
		parent[root_b] = root_a;
	}
}

fn f64_point(point: Vec3) -> [f64; 3] {
	[f64::from(point.x), f64::from(point.y), f64::from(point.z)]
}

fn dist2_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
	let dx = a[0] - b[0];
	let dy = a[1] - b[1];
	let dz = a[2] - b[2];
	dx * dx + dy * dy + dz * dz
}

fn boundary_offsets(frac: f64) -> &'static [i64] {
	if frac < 0.26 {
		&[0, -1]
	} else if frac > 0.74 {
		&[0, 1]
	} else {
		&[0]
	}
}

fn weld_boundary_neighbors(
	index: usize,
	key: [i64; 3],
	frac: [f64; 3],
	positions: &[Vec3],
	cells: &HashMap<[i64; 3], Vec<usize>>,
	tol2: f64,
	parent: &mut [usize],
) {
	let dx = boundary_offsets(frac[0]);
	let dy = boundary_offsets(frac[1]);
	let dz = boundary_offsets(frac[2]);

	if dx.len() == 1 && dy.len() == 1 && dz.len() == 1 {
		return;
	}

	let point = f64_point(positions[index]);

	for &ox in dx {
		for &oy in dy {
			for &oz in dz {
				if ox == 0 && oy == 0 && oz == 0 {
					continue;
				}

				let neighbor = [key[0] + ox, key[1] + oy, key[2] + oz];
				let Some(other) = cells.get(&neighbor) else {
					continue;
				};

				if other.len() > MAX_WELD_CELL {
					continue;
				}

				for &other_index in other {
					if dist2_f64(point, f64_point(positions[other_index])) <= tol2 {
						union_roots(parent, index, other_index);
					}
				}
			}
		}
	}
}

/// The most distinct points one weld cell compares pairwise. A cell is four
/// weld tolerances across, so a real mesh holds a handful of points in one;
/// a denser cell, which only a broken or hostile file makes, welds just its
/// exact copies, keeping a load linear in its vertices rather than quadratic.
const MAX_WELD_CELL: usize = 128;

/// The diagonal of the finite points' bounds, measured in `f64` so extreme
/// finite `f32` coordinates cannot overflow, or `None` when no point is
/// finite or the diagonal is not.
fn finite_span(positions: &[Vec3]) -> Option<f64> {
	let mut min = [f64::INFINITY; 3];
	let mut max = [f64::NEG_INFINITY; 3];

	for point in positions.iter().filter(|point| point.is_finite()) {
		let point = f64_point(*point);

		for axis in 0..3 {
			min[axis] = min[axis].min(point[axis]);
			max[axis] = max[axis].max(point[axis]);
		}
	}

	let span = dist2_f64(max, min).sqrt();
	span.is_finite().then_some(span)
}

/// Groups the positions closer than `tol` to one another, transitively:
/// each position's group, as the index of one position in it. Non-finite
/// positions stay alone.
///
/// Exact copies are found by their bits, then the distinct points are hashed
/// into cells four tolerances wide and compared within a cell, and with the
/// neighbouring cell wherever a point lies within a tolerance of a cell's
/// face, so copies straddling a cell boundary still weld.
fn weld_groups(positions: &[Vec3], tol: f64) -> Vec<usize> {
	let count = positions.len();
	let mut parent: Vec<usize> = (0..count).collect();
	let mut first_at: HashMap<[u32; 3], usize> = HashMap::with_capacity(count);
	let mut distinct = Vec::with_capacity(count);
	let mut min = [f64::INFINITY; 3];

	for (index, point) in positions.iter().enumerate() {
		if !point.is_finite() {
			continue;
		}

		// Adding zero turns -0 into 0, which compares equal to it.
		match first_at.entry((*point + Vec3::ZERO).to_array().map(f32::to_bits)) {
			Entry::Occupied(first) => union_roots(&mut parent, *first.get(), index),
			Entry::Vacant(slot) => {
				slot.insert(index);
				distinct.push(index);
				let point = f64_point(*point);

				for axis in 0..3 {
					min[axis] = min[axis].min(point[axis]);
				}
			}
		}
	}

	if distinct.len() > 1 && tol.is_finite() && tol > 0.0 {
		let tol2 = tol * tol;
		let cell = 4.0 * tol;
		let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
		let mut coords = vec![([0_i64; 3], [0.0_f64; 3]); count];

		for &index in &distinct {
			let point = f64_point(positions[index]);
			let u = [0, 1, 2].map(|axis| (point[axis] - min[axis]) / cell);
			let floor = u.map(f64::floor);
			let key = floor.map(|value| value as i64);
			coords[index] = (key, [0, 1, 2].map(|axis| u[axis] - floor[axis]));
			cells.entry(key).or_default().push(index);
		}

		for reps in cells.values().filter(|reps| reps.len() <= MAX_WELD_CELL) {
			for a in 0..reps.len() {
				let pa = f64_point(positions[reps[a]]);

				for b in (a + 1)..reps.len() {
					if dist2_f64(pa, f64_point(positions[reps[b]])) <= tol2 {
						union_roots(&mut parent, reps[a], reps[b]);
					}
				}
			}

			for &index in reps {
				let (key, frac) = coords[index];
				weld_boundary_neighbors(index, key, frac, positions, &cells, tol2, &mut parent);
			}
		}
	}

	(0..count)
		.map(|index| find_root(&mut parent, index))
		.collect()
}

/// Outline normals for a mesh: at each position, the mean of the distinct
/// normals its vertices carry there. Vertices split at a hard edge, at a
/// seam, or between primitives share a position, so they get one normal and
/// a line pushed out along it stays closed; a smooth vertex keeps its own.
///
/// The normals are the file's, made before the mesh was quantized. The
/// faces' own are not to be trusted: quantizing tilts the smallest
/// triangles every which way, and a line pushed along them splinters.
/// Copies whose normals cancel, as the two sides of a thin sheet do, keep
/// their own.
pub(crate) fn welded_normals(positions: &[Vec3], normals: &[Vec3]) -> Vec<Vec3> {
	let count = positions.len().min(normals.len());
	let mut welded = normals.to_vec();

	if count < 2 {
		return welded;
	}

	let Some(span) = finite_span(&positions[..count]) else {
		return welded;
	};

	// Positions closer than a hundred-thousandth of the mesh's size weld.
	let groups = weld_groups(&positions[..count], (span * 1.0e-5).max(1.0e-12));

	// Each vertex by its welded group, then by its normal in bytes, so the
	// copies at a position sit together and each distinct normal counts once.
	let mut order: Vec<(usize, [i8; 3], usize)> = (0..count)
		.map(|index| (groups[index], snorm(normals[index]), index))
		.collect();
	order.sort_unstable();

	for copies in order.chunk_by(|a, b| a.0 == b.0) {
		let sum: Vec3 = copies
			.chunk_by(|a, b| a.1 == b.1)
			.map(|same| normals[same[0].2].normalize_or_zero())
			.sum();

		if copies.len() < 2 || sum.length_squared() < 0.01 {
			continue;
		}

		let normal = sum.normalize();

		for (.., index) in copies {
			welded[*index] = normal;
		}
	}

	welded
}

/// Writes the outline normals of the mesh whose vertices start at
/// `first_vertex` and run to the end of the asset's.
fn weld_mesh(asset: &mut Asset, first_vertex: usize) {
	let vertices = &asset.vertices[first_vertex..];
	let positions: Vec<Vec3> = vertices
		.iter()
		.map(|vertex| Vec3::from(vertex.position))
		.collect();
	let normals: Vec<Vec3> = vertices
		.iter()
		.map(|vertex| Vec3::from(vertex.normal))
		.collect();

	for (ink, normal) in asset.ink_vertices[first_vertex..]
		.iter_mut()
		.zip(welded_normals(&positions, &normals))
	{
		ink.normal = snorm(normal);
	}
}

/// The inclusive-start, exclusive-end vertex range covered by `primitives`.
fn mesh_vertex_range(primitives: &[Primitive], vertex_len: usize) -> Option<(usize, usize)> {
	if primitives.is_empty() {
		return None;
	}

	let first = primitives
		.iter()
		.map(|primitive| primitive.base_vertex as usize)
		.min()?;
	let end = primitives
		.iter()
		.map(|primitive| primitive.base_vertex as usize + primitive.vertex_count as usize)
		.max()?;
	(end > first && end <= vertex_len).then_some((first, end))
}

/// Bounding-box diagonal of `vertices` computed in `f64` so extreme finite
/// `f32` spans never overflow to `Inf`.
fn mesh_extent_diagonal(vertices: &[Vertex]) -> f64 {
	let mut min = [f64::INFINITY; 3];
	let mut max = [f64::NEG_INFINITY; 3];

	for vertex in vertices {
		for axis in 0..3 {
			let value = f64::from(vertex.position[axis]);

			if value.is_finite() {
				min[axis] = min[axis].min(value);
				max[axis] = max[axis].max(value);
			}
		}
	}

	let extent = [
		(max[0] - min[0]).max(0.0),
		(max[1] - min[1]).max(0.0),
		(max[2] - min[2]).max(0.0),
	];
	(extent[0] * extent[0] + extent[1] * extent[1] + extent[2] * extent[2]).sqrt()
}

/// The weld group of each of `vertices`, named by one of its members:
/// copies closer than a hundred-thousandth of the bounds' diagonal `diag`
/// weld, as the outline normals' do, wherever they fall against a grid.
fn weld_vertex_copies(vertices: &[Vertex], diag: f64) -> Vec<usize> {
	let positions: Vec<Vec3> = vertices
		.iter()
		.map(|vertex| Vec3::from(vertex.position))
		.collect();
	let tol = if diag.is_finite() && diag > 0.0 {
		(diag * 1.0e-5).max(1.0e-12)
	} else {
		0.0
	};

	weld_groups(&positions, tol)
}

fn quantize_position(position: [f32; 3], cell: f64) -> [i64; 3] {
	position.map(|value| {
		let scaled = f64::from(value) / cell;
		if scaled.is_finite() {
			scaled.round() as i64
		} else {
			0
		}
	})
}

/// Optional vertex-adjacency Laplacian smoothing of welded outline normals.
/// Runs only when `LoadOptions::outline_smooth_rings` or glTF
/// `extras.outlineSmoothRings` resolves to `rings > 0`; at `0` (the default),
/// `asset.ink_vertices` stays byte-for-byte identical to [`weld_mesh`].
fn smooth_outline_normals(document: &Document<'_>, asset: &mut Asset, options: LoadOptions) {
	let root_rings = document
		.root
		.extras
		.as_ref()
		.and_then(|extras| extras.outline_smooth_rings);

	for mesh_index in 0..asset.meshes.len() {
		let mesh_rings = document
			.root
			.meshes
			.get(mesh_index)
			.and_then(|mesh| mesh.extras.as_ref())
			.and_then(|extras| extras.outline_smooth_rings);
		let rings = options
			.outline_smooth_rings
			.or(mesh_rings)
			.or(root_rings)
			.unwrap_or(0)
			.min(MAX_OUTLINE_SMOOTH_RINGS);

		if rings > 0 {
			smooth_mesh_outline_normals(asset, mesh_index, rings);
		}
	}
}

/// The smoothing grid's cell, in the mesh's own units, for a mesh whose
/// bounds' diagonal is `diag` and whose unit is `unit_scale` metres: 1.2 mm,
/// kept between a hundred-thousandth and a hundredth of the diagonal. The
/// unit is floored only against zero, as the renderer floors it when it
/// packs units, since quantized meshes use units of a few hundredths of a
/// millimetre.
fn smoothing_cell(diag: f64, unit_scale: f32) -> f64 {
	if !(diag.is_finite() && diag > 0.0) {
		return 1.0;
	}

	let weld = 1.2e-3_f64 / f64::from(unit_scale).max(1.0e-12);
	(diag * 1.0e-5).max(weld).min(diag * 0.01).max(1.0e-12)
}

fn smooth_mesh_outline_normals(asset: &mut Asset, mesh_index: usize, rings: u8) {
	let Some((first_vertex, end_vertex)) =
		mesh_vertex_range(&asset.meshes[mesh_index].primitives, asset.vertices.len())
	else {
		return;
	};
	let unit_scale = asset
		.nodes
		.iter()
		.enumerate()
		.find_map(|(node_idx, node)| {
			(node.mesh == Some(mesh_index))
				.then(|| asset.units.get(node_idx).copied().unwrap_or(1.0))
		})
		.unwrap_or(1.0);
	let diag = mesh_extent_diagonal(&asset.vertices[first_vertex..end_vertex]);
	let cell = smoothing_cell(diag, unit_scale);

	let local_count = end_vertex - first_vertex;
	let vertices = &asset.vertices[first_vertex..end_vertex];
	// Every copy of a corner snaps to the grid from one shared position, so
	// copies a rounding apart on either side of a cell boundary still share
	// a cell. Only copies weld across cells: the
	// cell is far wider than a weld, and welding it transitively would chain
	// a dense mesh's neighbouring vertices into one blob.
	let welded = weld_vertex_copies(vertices, diag);
	let mut order: Vec<([i64; 3], [i8; 3], usize)> = vertices
		.iter()
		.enumerate()
		.map(|(offset, vertex)| {
			(
				quantize_position(vertices[welded[offset]].position, cell),
				snorm(Vec3::from(vertex.normal)),
				offset,
			)
		})
		.collect();
	order.sort_unstable();

	let mut group_of = vec![0_usize; local_count];
	let mut group_normals: Vec<Vec3> = Vec::new();
	let mut group_valid: Vec<bool> = Vec::new();

	for copies in order.chunk_by(|a, b| a.0 == b.0) {
		let group = group_normals.len();
		let sum: Vec3 = copies
			.chunk_by(|a, b| a.1 == b.1)
			.map(|same| {
				Vec3::from(asset.vertices[first_vertex + same[0].2].normal).normalize_or_zero()
			})
			.sum();
		let valid = sum.length_squared() >= 0.01;

		group_normals.push(if valid { sum.normalize() } else { Vec3::ZERO });
		group_valid.push(valid);

		for (.., offset) in copies {
			group_of[*offset] = group;
		}
	}

	let group_count = group_normals.len();
	let neighbors = build_group_neighbors(
		&asset.meshes[mesh_index].primitives,
		&asset.indices,
		&group_of,
		group_count,
		first_vertex,
		end_vertex,
	);

	let mut current = group_normals;
	let mut next = vec![Vec3::ZERO; group_count];

	for _ in 0..rings {
		for g in 0..group_count {
			if !group_valid[g] {
				next[g] = Vec3::ZERO;
				continue;
			}

			let mut sum = current[g];

			let mut count = 1_u32;

			for &nbr in &neighbors[g] {
				if group_valid[nbr] {
					sum += current[nbr];
					count += 1;
				}
			}

			next[g] = sum / count as f32;
		}

		std::mem::swap(&mut current, &mut next);
	}

	for (offset, &g) in group_of.iter().enumerate().take(local_count) {
		if group_valid[g] && current[g].length_squared() > 1.0e-6 {
			asset.ink_vertices[first_vertex + offset].normal = snorm(current[g].normalize());
		}
	}
}

fn build_group_neighbors(
	primitives: &[Primitive],
	indices: &[u32],
	group_of: &[usize],
	group_count: usize,
	first_vertex: usize,
	end_vertex: usize,
) -> Vec<Vec<usize>> {
	let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); group_count];

	for primitive in primitives {
		let base = primitive.base_vertex as usize;
		let start = primitive.first_index as usize;
		let end = start + primitive.index_count as usize;

		for &[i0, i1, i2] in indices[start..end].as_chunks::<3>().0 {
			let va = base + i0 as usize;
			let vb = base + i1 as usize;
			let vc = base + i2 as usize;

			if va < first_vertex
				|| vb < first_vertex
				|| vc < first_vertex
				|| va >= end_vertex
				|| vb >= end_vertex
				|| vc >= end_vertex
			{
				continue;
			}
			let ga = group_of[va - first_vertex];
			let gb = group_of[vb - first_vertex];
			let gc = group_of[vc - first_vertex];

			for (u, v) in [(ga, gb), (gb, gc), (gc, ga)] {
				if u != v {
					neighbors[u].push(v);
					neighbors[v].push(u);
				}
			}
		}
	}

	for list in &mut neighbors {
		list.sort_unstable();
		list.dedup();
	}

	neighbors
}

/// Detects open boundary edges per mesh and builds `asset.knockout_vertices`
/// when any primitive has open edges (such as a single-sided robe hem or
/// sheet). Closed meshes leave `asset.knockout_vertices` empty and reuse
/// `ink_vertices`.
fn build_knockout_vertices(asset: &mut Asset) {
	for mesh_index in 0..asset.meshes.len() {
		build_mesh_knockout_vertices(asset, mesh_index);
	}
}

fn build_mesh_knockout_vertices(asset: &mut Asset, mesh_index: usize) {
	let Some((first_vertex, end_vertex)) =
		mesh_vertex_range(&asset.meshes[mesh_index].primitives, asset.vertices.len())
	else {
		return;
	};
	let vertices = &asset.vertices[first_vertex..end_vertex];
	// Each group is named by one of its vertices, so the vertices' count
	// covers every name.
	let group_of = weld_vertex_copies(vertices, mesh_extent_diagonal(vertices));
	let group_count = group_of.len();

	let edge_counts = count_mesh_edges(
		&asset.meshes[mesh_index].primitives,
		&asset.indices,
		&group_of,
		first_vertex,
		end_vertex,
	);

	if !edge_counts.values().any(|&count| count == 1) {
		return;
	}

	let boundary_outward = collect_boundary_outward(
		&mut asset.meshes[mesh_index].primitives,
		&asset.vertices,
		&asset.indices,
		&group_of,
		group_count,
		first_vertex,
		end_vertex,
		&edge_counts,
	);

	if asset.knockout_vertices.is_empty() {
		asset.knockout_vertices = asset.ink_vertices.clone();
	}

	for primitive in &asset.meshes[mesh_index].primitives {
		if !primitive.has_open_edges {
			continue;
		}

		let start = primitive.base_vertex as usize;
		let end = start + primitive.vertex_count as usize;

		for v in start..end {
			let out_sum = boundary_outward[group_of[v - first_vertex]];

			if out_sum.length_squared() <= 1.0e-6 {
				continue;
			}

			let out_dir = out_sum.normalize();
			let surf_n = Vec3::from(
				asset.ink_vertices[v]
					.normal
					.map(|channel| f32::from(channel) / 127.0),
			)
			.normalize_or_zero();
			let combined = (out_dir + surf_n * 0.20).normalize_or_zero();

			if combined.length_squared() > 0.0 {
				asset.knockout_vertices[v].normal = snorm(combined);
			}
		}
	}
}

fn count_mesh_edges(
	primitives: &[Primitive],
	indices: &[u32],
	group_of: &[usize],
	first_vertex: usize,
	end_vertex: usize,
) -> HashMap<(usize, usize), u32> {
	let mut edge_counts: HashMap<(usize, usize), u32> = HashMap::new();

	for primitive in primitives {
		let base = primitive.base_vertex as usize;
		let start = primitive.first_index as usize;
		let end = start + primitive.index_count as usize;

		for &[i0, i1, i2] in indices[start..end].as_chunks::<3>().0 {
			let va = base + i0 as usize;
			let vb = base + i1 as usize;
			let vc = base + i2 as usize;

			if va < first_vertex
				|| vb < first_vertex
				|| vc < first_vertex
				|| va >= end_vertex
				|| vb >= end_vertex
				|| vc >= end_vertex
			{
				continue;
			}
			let ga = group_of[va - first_vertex];
			let gb = group_of[vb - first_vertex];
			let gc = group_of[vc - first_vertex];

			if ga == gb || gb == gc || gc == ga {
				continue;
			}

			for (u, v) in [(ga, gb), (gb, gc), (gc, ga)] {
				let edge = if u < v { (u, v) } else { (v, u) };
				*edge_counts.entry(edge).or_insert(0) += 1;
			}
		}
	}

	edge_counts
}

#[allow(clippy::too_many_arguments)]
fn collect_boundary_outward(
	primitives: &mut [Primitive],
	vertices: &[Vertex],
	indices: &[u32],
	group_of: &[usize],
	group_count: usize,
	first_vertex: usize,
	end_vertex: usize,
	edge_counts: &HashMap<(usize, usize), u32>,
) -> Vec<Vec3> {
	let mut boundary_outward = vec![Vec3::ZERO; group_count];

	for primitive in primitives {
		let base = primitive.base_vertex as usize;
		let start = primitive.first_index as usize;
		let end = start + primitive.index_count as usize;
		let mut prim_open = false;

		for &[i0, i1, i2] in indices[start..end].as_chunks::<3>().0 {
			let va = base + i0 as usize;
			let vb = base + i1 as usize;
			let vc = base + i2 as usize;

			if va < first_vertex
				|| vb < first_vertex
				|| vc < first_vertex
				|| va >= end_vertex
				|| vb >= end_vertex
				|| vc >= end_vertex
			{
				continue;
			}
			let ga = group_of[va - first_vertex];

			let gb = group_of[vb - first_vertex];
			let gc = group_of[vc - first_vertex];

			if ga == gb || gb == gc || gc == ga {
				continue;
			}

			let verts = [(va, ga), (vb, gb), (vc, gc)];

			for edge_idx in 0..3 {
				let (v0, g0) = verts[edge_idx];
				let (v1, g1) = verts[(edge_idx + 1) % 3];
				let (v2, _) = verts[(edge_idx + 2) % 3];
				let edge = if g0 < g1 { (g0, g1) } else { (g1, g0) };

				if edge_counts.get(&edge).copied() != Some(1) {
					continue;
				}

				prim_open = true;
				let p0 = Vec3::from(vertices[v0].position);
				let p1 = Vec3::from(vertices[v1].position);
				let p2 = Vec3::from(vertices[v2].position);
				let e = p1 - p0;
				let len2 = e.length_squared();

				if len2 > 1.0e-20 {
					let to_opp = p2 - p0;
					let perp = to_opp - e * (to_opp.dot(e) / len2);
					let outward = (-perp).normalize_or_zero();
					boundary_outward[g0] += outward;
					boundary_outward[g1] += outward;
				}
			}
		}

		primitive.has_open_edges = prim_open;
	}

	boundary_outward
}

/// Reads one primitive's vertices and indices into the asset's shared
/// arrays. Strips and fans become lists, missing normals are computed, and
/// skin weights are renormalized, so the renderer sees one vertex layout.
fn load_primitive(
	document: &Document<'_>,
	asset: &mut Asset,
	primitive: &json::Primitive,
	target_count: usize,
) -> Result<Option<Primitive>, LoadError> {
	let mode = primitive.mode.unwrap_or(TRIANGLES);

	if !matches!(mode, TRIANGLES | TRIANGLE_STRIP | TRIANGLE_FAN) {
		// Points and lines are not drawn.
		return Ok(None);
	}

	let count = primitive_vertices(document, primitive)?;

	if asset.vertices.len() + count > MAX_ASSET_VERTICES {
		return Err(LoadError::TooLarge("the meshes have too many vertices"));
	}

	let reader = Attributes {
		document,
		primitive,
		count,
	};
	let positions: Vec<Vec3> = reader
		.read(reader.attribute("POSITION").unwrap_or_default(), 3)?
		.as_chunks::<3>()
		.0
		.iter()
		.map(|chunk| {
			let point = Vec3::from_slice(chunk);
			if point.is_finite() { point } else { Vec3::ZERO }
		})
		.collect();

	let indices = match primitive.indices {
		Some(index) => document.integers(index)?.0,
		None => (0..count as u32).collect(),
	};

	if indices.iter().any(|index| *index as usize >= count) {
		return Err(malformed("an index is past the end of its vertices"));
	}

	let indices = triangle_list(mode, indices);

	if asset.indices.len() + indices.len() > MAX_ASSET_INDICES {
		return Err(LoadError::TooLarge("the meshes have too many indices"));
	}

	let normals: Vec<Vec3> = match reader.attribute("NORMAL") {
		Some(index) => reader
			.read(index, 3)?
			.as_chunks::<3>()
			.0
			.iter()
			.map(|chunk| Vec3::from_slice(chunk).try_normalize().unwrap_or(Vec3::Y))
			.collect(),
		None => computed_normals(&positions, &indices),
	};

	let mut uvs = match reader.attribute("TEXCOORD_0") {
		Some(index) => reader.read(index, 2)?,
		None => vec![0.0; count * 2],
	};

	if let Some(transform) = UvTransform::of_primitive(document, primitive) {
		for uv in uvs.as_chunks_mut::<2>().0 {
			*uv = transform.apply(*uv);
		}
	}

	let uvs1 = match reader.attribute("TEXCOORD_1") {
		Some(index) => reader.read(index, 2)?,
		None => uvs.clone(),
	};

	// Tangents follow the coordinates that the normal map is laid out on.
	let normal_uvs = primitive
		.material
		.and_then(|material| asset.materials.get(material)?.normal_texture)
		.filter(|normals| normals.tex_coord == 1)
		.map_or(&uvs, |_| &uvs1);

	let tangents: Vec<[i8; 4]> = if let Some(index) = reader.attribute("TANGENT") {
		reader
			.read(index, 4)?
			.as_chunks::<4>()
			.0
			.iter()
			.map(|chunk| crate::tangent::pack_tangent(glam::Vec4::from_slice(chunk)))
			.collect()
	} else {
		let normal_uvs: Vec<glam::Vec2> = normal_uvs
			.as_chunks::<2>()
			.0
			.iter()
			.map(|uv| glam::Vec2::from_slice(uv))
			.collect();
		crate::tangent::generate_tangents(&positions, &normals, &normal_uvs, &indices)
	};

	let colors = reader.colors()?;
	let ink_weights = reader.ink_weights()?;

	let mut bounds = Aabb::EMPTY;

	for point in &positions {
		bounds.grow(*point);
	}

	let base_vertex = asset.vertices.len() as u32;

	for index in 0..count {
		asset.vertices.push(Vertex {
			position: positions[index].to_array(),
			normal: normals[index].to_array(),
			uv: [
				uvs[index * 2],
				uvs[index * 2 + 1],
				uvs1[index * 2],
				uvs1[index * 2 + 1],
			],
			color: colors[index],
			tangent: tangents[index],
		});
		asset.ink_vertices.push(InkVertex {
			normal: snorm(normals[index]),
			weight: ink_weights[index],
		});
	}

	let skin_base = load_skin(&reader, asset)?;
	let morph = load_morphs(&reader, asset, target_count, &positions, &mut bounds)?;

	let first_index = asset.indices.len() as u32;
	let bvh = crate::bvh::MeshBvh::build(&asset.vertices, base_vertex, &indices);
	asset.indices.extend_from_slice(&indices);
	let default_material = asset.materials.len() - 1;
	Ok(Some(Primitive {
		base_vertex,
		vertex_count: count as u32,
		first_index,
		index_count: indices.len() as u32,
		material: primitive
			.material
			.filter(|material| *material < default_material)
			.unwrap_or(default_material),
		bounds,
		skin_base,
		morph,
		slopes: None,
		has_open_edges: false,
		bvh,
	}))
}

/// Reads a primitive's joints and weights (`JOINTS_0`/`WEIGHTS_0`, plus optional
/// `JOINTS_1`/`WEIGHTS_1` for up to 8 bones per vertex). Full 8-bone influences
/// are jointly normalized and stored in `asset.skin_vertices_8`, if any vertex has more
/// than 4, while the
/// strongest 4 influences are renormalized into `asset.skin_vertices` for
/// WebGL2/Compat vertex shaders.
fn load_skin(reader: &Attributes<'_, '_>, asset: &mut Asset) -> Result<Option<u32>, LoadError> {
	let (Some(joints0_idx), Some(weights0_idx)) =
		(reader.attribute("JOINTS_0"), reader.attribute("WEIGHTS_0"))
	else {
		return Ok(None);
	};
	let (joints0, joint_width0) = reader.document.integers(joints0_idx)?;
	let weights0 = reader.read(weights0_idx, 4)?;

	if joint_width0 != 4 || joints0.len() != reader.count * 4 {
		return Err(malformed("JOINTS_0 must be VEC4 per vertex"));
	}

	let extra_skin = if let (Some(joints1_idx), Some(weights1_idx)) =
		(reader.attribute("JOINTS_1"), reader.attribute("WEIGHTS_1"))
	{
		let (joints1, joint_width1) = reader.document.integers(joints1_idx)?;
		let weights1 = reader.read(weights1_idx, 4)?;

		if joint_width1 != 4 || joints1.len() != reader.count * 4 {
			return Err(malformed("JOINTS_1 must be VEC4 per vertex"));
		}

		Some((joints1, weights1))
	} else {
		None
	};

	let base = asset.skin_vertices.len() as u32;
	// All eight are only kept if some vertex of the model follows more than four, and
	// then for each.
	let mut eight = Vec::with_capacity(if extra_skin.is_some() {
		reader.count
	} else {
		0
	});
	let j0_chunks = joints0.as_chunks::<4>().0;
	let w0_chunks = weights0.as_chunks::<4>().0;

	for idx in 0..reader.count {
		let j0 = j0_chunks[idx].map(|j| j.min(u32::from(u16::MAX)) as u16);
		let w0_raw = w0_chunks[idx];
		let (j1, w1_raw) = if let Some((ref joints1, ref weights1)) = extra_skin {
			let j1 =
				[0, 1, 2, 3].map(|slot| joints1[idx * 4 + slot].min(u32::from(u16::MAX)) as u16);
			let w1 = [0, 1, 2, 3].map(|slot| weights1[idx * 4 + slot]);
			(j1, w1)
		} else {
			([0; 4], [0.0; 4])
		};

		let clean = |val: f32| if val.is_finite() { val.max(0.0) } else { 0.0 };
		let mut all_w = [
			clean(w0_raw[0]),
			clean(w0_raw[1]),
			clean(w0_raw[2]),
			clean(w0_raw[3]),
			clean(w1_raw[0]),
			clean(w1_raw[1]),
			clean(w1_raw[2]),
			clean(w1_raw[3]),
		];
		let sum8: f32 = all_w.iter().sum();

		if sum8 > 0.0 {
			for w in &mut all_w {
				*w /= sum8;
			}
		} else {
			all_w[0] = 1.0;
		}

		let quant = |val: f32| (val.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;

		if extra_skin.is_some() {
			eight.push(SkinVertex8 {
				joints0: j0,
				weights0: [
					quant(all_w[0]),
					quant(all_w[1]),
					quant(all_w[2]),
					quant(all_w[3]),
				],
				joints1: j1,
				weights1: [
					quant(all_w[4]),
					quant(all_w[5]),
					quant(all_w[6]),
					quant(all_w[7]),
				],
			});
			// Pick the 4 strongest influences for the 4-bone Compat vertex path.
			let mut pairs = [
				(j0[0], all_w[0]),
				(j0[1], all_w[1]),
				(j0[2], all_w[2]),
				(j0[3], all_w[3]),
				(j1[0], all_w[4]),
				(j1[1], all_w[5]),
				(j1[2], all_w[6]),
				(j1[3], all_w[7]),
			];
			pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
			let top4_w = [pairs[0].1, pairs[1].1, pairs[2].1, pairs[3].1];
			asset.skin_vertices.push(SkinVertex {
				joints: [pairs[0].0, pairs[1].0, pairs[2].0, pairs[3].0],
				weights: skin_weights(&top4_w),
			});
		} else {
			asset.skin_vertices.push(SkinVertex {
				joints: j0,
				weights: skin_weights(&w0_raw),
			});
		}
	}

	let all = &mut asset.skin_vertices_8;

	if !all.is_empty() || eight.iter().any(|vertex| vertex.weights1 != [0; 4]) {
		let four = &asset.skin_vertices[all.len()..];
		let known = four.len() - eight.len();
		all.extend(four[..known].iter().map(SkinVertex8::from));
		all.append(&mut eight);
	}

	Ok(Some(base))
}

/// Weights as fractions of `u16::MAX` that sum to one. A vertex whose
/// weights are all zero, or not numbers, follows its first joint.
fn skin_weights(weights: &[f32]) -> [u16; 4] {
	let weight = [0, 1, 2, 3].map(|slot| {
		let value = weights[slot];
		if value.is_finite() {
			value.max(0.0)
		} else {
			0.0
		}
	});
	let sum: f32 = weight.iter().sum();
	let weight = if sum > 0.0 {
		weight.map(|value| value / sum)
	} else {
		[1.0, 0.0, 0.0, 0.0]
	};

	weight.map(|value| (value * f32::from(u16::MAX)).round() as u16)
}

/// Reads a primitive's morph targets into the asset's deltas: a position
/// and a normal delta per target and vertex, zero where a target has
/// none. Every primitive of a mesh gets `target_count` targets, so the
/// mesh's weights index each of them alike. The bounds grow to hold each
/// target fully applied.
fn load_morphs(
	reader: &Attributes<'_, '_>,
	asset: &mut Asset,
	target_count: usize,
	positions: &[Vec3],
	bounds: &mut Aabb,
) -> Result<Option<MorphRange>, LoadError> {
	let primitive_targets = &reader.primitive.targets;

	if primitive_targets.is_empty() {
		return Ok(None);
	}

	let count = reader.count;
	let targets = primitive_targets
		.len()
		.min(target_count.max(primitive_targets.len()));

	if targets > MAX_MORPH_TARGETS {
		return Err(LoadError::TooLarge("a mesh has too many morph targets"));
	}

	let texel = asset.morphs.vertices();

	if texel + targets * count > MAX_ASSET_VERTICES * 2 {
		return Err(LoadError::TooLarge("the morph targets are too large"));
	}

	let first = asset.morphs.len() as u32;
	let mut moves = vec![[0.0; 6]; count];

	for attributes in primitive_targets {
		moves.fill([0.0; 6]);

		for (slot, name) in [(0, "POSITION"), (1, "NORMAL")] {
			let Some(&index) = attributes.get(name) else {
				continue;
			};
			let deltas = reader.read(index, 3)?;

			for (moves, delta) in moves.iter_mut().zip(deltas.as_chunks::<3>().0) {
				moves[slot * 3..][..3].copy_from_slice(delta);
			}

			if slot == 0 {
				positions
					.iter()
					.zip(deltas.as_chunks::<3>().0)
					.for_each(|(position, delta)| bounds.grow(*position + Vec3::from_slice(delta)));
			}
		}

		asset.morphs.push(&moves);
	}

	Ok(Some(MorphRange {
		first,
		targets: targets as u32,
		texel: texel as u32,
	}))
}

fn load_meshes(document: &Document<'_>, asset: &mut Asset) -> Result<(), LoadError> {
	for mesh in &document.root.meshes {
		let target_count = mesh
			.primitives
			.iter()
			.map(|primitive| primitive.targets.len())
			.max()
			.unwrap_or(0);
		let mut primitives = Vec::with_capacity(mesh.primitives.len());
		let first_vertex = asset.vertices.len();

		for primitive in &mesh.primitives {
			if let Some(primitive) = load_primitive(document, asset, primitive, target_count)? {
				primitives.push(primitive);
			}
		}

		weld_mesh(asset, first_vertex);

		let mut target_names = mesh
			.extras
			.as_ref()
			.map(|extras| extras.target_names.clone())
			.unwrap_or_default();
		target_names.resize_with(target_count, String::new);

		let mut weights = mesh.weights.clone().unwrap_or_default();
		weights.resize(target_count, 0.0);
		asset.meshes.push(Mesh {
			primitives,
			target_names,
			weights,
		});
	}

	Ok(())
}

/// Reads the skins, then measures how far each joint reaches.
fn load_skins(document: &Document<'_>, asset: &mut Asset) -> Result<(), LoadError> {
	for skin in &document.root.skins {
		if skin.joints.len() > MAX_JOINTS {
			return Err(LoadError::TooLarge("a skin has too many joints"));
		}

		if skin.joints.iter().any(|joint| *joint >= asset.nodes.len()) {
			return Err(malformed("a skin names a missing joint"));
		}

		asset.skins.push(Skin {
			joint_radius: vec![0.0; skin.joints.len()],
			joints: skin.joints.clone(),
			inverse_bind: inverse_binds(document, skin)?,
		});
	}

	measure_joint_reach(asset);
	Ok(())
}

/// A skin's inverse bind matrices, one per joint; identity where the skin
/// has none.
fn inverse_binds(document: &Document<'_>, skin: &json::Skin) -> Result<Vec<Mat4>, LoadError> {
	let Some(index) = skin.inverse_bind_matrices else {
		return Ok(vec![Mat4::IDENTITY; skin.joints.len()]);
	};
	let (values, width) = document.floats(index)?;

	if width != MAT4_FLOATS || values.len() != skin.joints.len() * MAT4_FLOATS {
		return Err(malformed(
			"a skin's inverse bind matrices do not match its joints",
		));
	}

	Ok(values
		.as_chunks::<MAT4_FLOATS>()
		.0
		.iter()
		.map(|chunk| Mat4::from_cols_slice(chunk))
		.collect())
}

/// Each joint's reach: how far the vertices it moves lie from it in its
/// bind pose. Culling bounds a skinned part by its joints grown by this.
fn measure_joint_reach(asset: &mut Asset) {
	for node in &asset.nodes {
		let (Some(mesh), Some(skin)) = (node.mesh, node.skin) else {
			continue;
		};
		let skin = &mut asset.skins[skin];

		for primitive in &asset.meshes[mesh].primitives {
			let Some(skin_base) = primitive.skin_base else {
				continue;
			};
			let range = |base: u32| base as usize..base as usize + primitive.vertex_count as usize;
			let vertices = &asset.vertices[range(primitive.base_vertex)];
			let influences = &asset.skin_vertices[range(skin_base)];

			for (vertex, influence) in vertices.iter().zip(influences) {
				grow_reach(skin, Vec3::from(vertex.position), influence);
			}
		}
	}
}

fn grow_reach(skin: &mut Skin, position: Vec3, influence: &SkinVertex) {
	for (joint, weight) in influence.joints.iter().zip(influence.weights) {
		let joint = usize::from(*joint);

		if weight == 0 || joint >= skin.joints.len() {
			continue;
		}

		let local = skin.inverse_bind[joint].transform_point3(position);
		skin.joint_radius[joint] = skin.joint_radius[joint].max(local.length());
	}
}

fn load_clips(document: &Document<'_>, asset: &mut Asset) -> Result<(), LoadError> {
	let mut keyframes = 0_usize;
	let mut cache: HashMap<usize, Vec<f32>> = HashMap::new();

	for (index, animation) in document.root.animations.iter().enumerate() {
		let mut channels = Vec::with_capacity(animation.channels.len());
		let mut duration = 0.0_f32;

		for channel in &animation.channels {
			let Some(node) = channel.target.node else {
				continue;
			};

			if node >= asset.nodes.len() {
				return Err(malformed("an animation targets a missing node"));
			}

			let path = match channel.target.path.as_str() {
				"translation" => ChannelPath::Translation,
				"rotation" => ChannelPath::Rotation,
				"scale" => ChannelPath::Scale,
				"weights" => ChannelPath::Weights,
				_ => continue,
			};

			let sampler = animation
				.samplers
				.get(channel.sampler)
				.ok_or_else(|| malformed("an animation channel names a missing sampler"))?;

			let interpolation = match sampler.interpolation.as_deref() {
				Some("STEP") => Interpolation::Step,
				Some("CUBICSPLINE") => Interpolation::CubicSpline,
				_ => Interpolation::Linear,
			};

			// Clips often share one sampler input between channels.
			if let Entry::Vacant(entry) = cache.entry(sampler.input) {
				entry.insert(document.floats(sampler.input)?.0);
			}

			let times = cache[&sampler.input].clone();

			if times.iter().any(|time| !time.is_finite())
				|| times.windows(2).any(|pair| pair[1] < pair[0])
			{
				return Err(malformed(
					"an animation's times are not finite and increasing",
				));
			}
			let (values, _) = document.floats(sampler.output)?;

			let width = match path {
				ChannelPath::Rotation => 4,
				ChannelPath::Weights => {
					let mesh = asset.nodes[node].mesh.ok_or_else(|| {
						malformed("a weights animation targets a node with no mesh")
					})?;
					asset.meshes[mesh].weights.len().max(1)
				}
				ChannelPath::Translation | ChannelPath::Scale => 3,
			};

			// A cubic spline key holds an in tangent, a value, and an out
			// tangent.
			let per_key = match interpolation {
				Interpolation::CubicSpline => width * 3,
				Interpolation::Step | Interpolation::Linear => width,
			};

			if values.len() != times.len() * per_key {
				return Err(malformed("an animation's outputs do not match its inputs"));
			}

			keyframes += times.len();

			if keyframes > MAX_KEYFRAMES {
				return Err(LoadError::TooLarge(
					"the animations have too many keyframes",
				));
			}

			duration = duration.max(times.last().copied().unwrap_or(0.0));
			channels.push(Channel {
				node,
				path,
				interpolation,
				times,
				values,
				width,
			});
		}

		asset.clips.push(Clip {
			name: animation
				.name
				.clone()
				.unwrap_or_else(|| format!("animation{index}")),
			duration,
			channels,
			labels: labels::read(animation.extras.as_ref()),
		});
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Checks every primitive's decoded positions against the bounds its
	/// file declares, returning how many it checked.
	fn check_positions(name: &str, document: &Document<'_>) -> usize {
		let mut checked = 0;

		for primitive in document
			.root
			.meshes
			.iter()
			.flat_map(|mesh| &mesh.primitives)
		{
			let position = primitive.attributes["POSITION"];
			let accessor = document.accessor(position).unwrap();
			let (Some(min), Some(max)) = (&accessor.min, &accessor.max) else {
				continue;
			};
			let (values, width) = document.floats(position).unwrap();

			for (axis, value) in values
				.chunks_exact(width)
				.flat_map(|point| point[..3].iter().enumerate())
			{
				// The exponential filter keeps a shared exponent and a
				// mantissa, so it rounds relative to the largest value.
				let slack = min[axis].abs().max(max[axis].abs()).max(1.0) / 4096.0;
				assert!(
					*value >= min[axis] - slack && *value <= max[axis] + slack,
					"{name}: {value} is outside {min:?}..{max:?} on axis {axis}"
				);
			}
			let spread = (0..3).map(|axis| max[axis] - min[axis]).sum::<f32>();
			assert!(spread > 0.0, "{name}: a mesh is flat in every axis");
			checked += 1;
		}
		checked
	}

	/// Checks that every rotation key decoded to a unit quaternion.
	fn check_rotations(name: &str, asset: &Asset) {
		let rotations = asset
			.clips
			.iter()
			.flat_map(|clip| &clip.channels)
			.filter(|channel| channel.path == ChannelPath::Rotation);

		for quaternion in rotations.flat_map(|channel| channel.values.as_chunks::<4>().0) {
			let length = quaternion
				.iter()
				.map(|value| value * value)
				.sum::<f32>()
				.sqrt();
			assert!(
				(length - 1.0).abs() < 2.0e-3,
				"{name}: a rotation has length {length}"
			);
		}
	}

	/// Loads every `.glb` in `LEPTOSKIT_3D_MODELS` and checks the decoded
	/// positions against the bounds each file declares, and that rotations
	/// decode to unit quaternions. Without the variable it does nothing: the
	/// models it was written against are not part of this repository.
	#[test]
	fn models_in_a_folder_decode_within_their_declared_bounds() {
		let Ok(folder) = std::env::var("LEPTOSKIT_3D_MODELS") else {
			eprintln!("skipping: LEPTOSKIT_3D_MODELS is not set");

			return;
		};
		let mut paths: Vec<_> = std::fs::read_dir(&folder)
			.unwrap()
			.map(|entry| entry.unwrap().path())
			.filter(|path| path.extension().is_some_and(|extension| extension == "glb"))
			.collect();
		paths.sort();
		assert!(!paths.is_empty(), "no .glb files in {folder}");

		for path in paths {
			let name = path.file_name().unwrap().to_string_lossy().into_owned();
			let bytes = std::fs::read(&path).unwrap();

			let start = std::time::Instant::now();
			let asset = load(&bytes, &mut |_| Err("none".into()))
				.unwrap_or_else(|error| panic!("{name}: {error}"));
			let elapsed = start.elapsed();
			let document = Document::parse(&bytes, &mut |_| Err("none".into())).unwrap();
			let checked = check_positions(&name, &document);
			check_rotations(&name, &asset);
			let (meshes, primitives) = asset.mesh_count();
			eprintln!(
				"{name}: {} vertices, {} triangles, {meshes} meshes, {primitives} primitives, {} \
				 clips, {} morph targets, {checked} bounds checked, {:.1} ms",
				asset.vertex_count(),
				asset.triangle_count(),
				asset.clips.len(),
				asset.morph_target_names().len(),
				elapsed.as_secs_f64() * 1000.0,
			);
		}
	}

	#[test]
	fn base64_decodes_with_and_without_padding() {
		assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
		assert_eq!(decode_base64("aGVsbG8").unwrap(), b"hello");
		assert!(decode_base64("a*").is_err());
	}

	#[test]
	fn percent_escapes_decode() {
		assert_eq!(percent_decode("a%20b.bin"), "a b.bin");
		assert_eq!(percent_decode("bad%zz"), "bad%zz");
	}

	#[test]
	fn strips_and_fans_become_lists() {
		assert_eq!(triangle_list(5, vec![0, 1, 2, 3]), [0, 1, 2, 2, 1, 3]);
		assert_eq!(triangle_list(6, vec![0, 1, 2, 3]), [0, 1, 2, 0, 2, 3]);
		assert_eq!(triangle_list(4, vec![0, 1, 2, 3]), [0, 1, 2]);
	}

	#[test]
	fn normalized_components_follow_the_specification() {
		assert_eq!(component(&[0x81], 5120, true), -1.0);
		assert_eq!(component(&[0x80], 5120, true), -1.0);
		assert_eq!(component(&[255], 5121, true), 1.0);
		assert_eq!(component(&[0xff, 0x7f], 5122, true), 1.0);
		assert_eq!(component(&[0xff, 0xff], 5123, true), 1.0);
		assert_eq!(component(&[7], 5121, false), 7.0);
	}

	/// One triangle with texture coordinates (0, 0), (1, 0) and (0, 1), and
	/// a material whose base color texture carries `transform`.
	fn transformed_triangle(transform: &str) -> Asset {
		let json = r#"{"asset":{"version":"2.0"},
			"buffers":[{"byteLength":60,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAAAAAAAAAAAAAAAIA/AAAAAAAAAAAAAIA/"}],
			"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":24}],
			"accessors":[
				{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
				{"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}],
			"textures":[{}],
			"materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0,
				"extensions":{"KHR_texture_transform":TRANSFORM}}}}],
			"meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"material":0}]}],
			"nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0}"#
			.replace("TRANSFORM", transform);

		load(json.as_bytes(), &mut |_| Err("none".into())).unwrap()
	}

	fn uvs(asset: &Asset) -> Vec<[f32; 2]> {
		asset
			.vertices
			.iter()
			.map(|vertex| [vertex.uv[0], vertex.uv[1]])
			.collect()
	}

	#[test]
	fn texture_transforms_are_baked_into_texture_coordinates() {
		let asset = transformed_triangle(r#"{"offset":[0.25,0.5],"scale":[0.5,0.25]}"#);
		assert_eq!(uvs(&asset), [[0.25, 0.5], [0.75, 0.5], [0.25, 0.75]]);

		// A quarter turn carries u onto -v and v onto u.
		let asset = transformed_triangle(r#"{"rotation":1.5707964}"#);

		for (uv, expected) in uvs(&asset)
			.iter()
			.zip([[0.0, 0.0], [0.0, -1.0], [1.0, 0.0]])
		{
			assert!(
				(uv[0] - expected[0]).abs() < 1.0e-6 && (uv[1] - expected[1]).abs() < 1.0e-6,
				"{uv:?}"
			);
		}

		// A transform that reads another set leaves this one alone.
		let asset = transformed_triangle(r#"{"offset":[0.5,0.5],"texCoord":1}"#);
		assert_eq!(uvs(&asset), [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
	}

	#[test]
	fn no_more_light_comes_through_than_falls_on_a_leaf() {
		let thin = |extension: &str| {
			let json = format!(
				r#"{{"asset":{{"version":"2.0"}},"materials":[{{"extensions":{{{extension}}}}}]}}"#
			);
			let asset = load(json.as_bytes(), &mut |_| Err("none".into())).unwrap();
			asset.materials[0].thin.clone()
		};
		let sheet = |factor: f32| {
			thin(&format!(
				r#""KHR_materials_diffuse_transmission":{{"diffuseTransmissionFactor":{factor},"diffuseTransmissionColorFactor":[2,-1,0.5]}}"#
			))
		};

		let most = sheet(5.0).unwrap();
		assert_eq!((most.share, most.color), (1.0, [1.0, 0.0, 0.5]));
		assert_eq!(sheet(0.25).unwrap().share, 0.25);
		assert_eq!([sheet(0.0), sheet(-1.0), thin("")], [None, None, None]);
	}

	#[test]
	fn pieces_are_where_the_rest_pose_puts_them() {
		let json = br#"{"asset":{"version":"2.0"},
			"buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}],
			"bufferViews":[{"buffer":0,"byteLength":36}],
			"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
			"materials":[{"name":"mud"},{"name":"wood"}],
			"meshes":[
				{"primitives":[{"attributes":{"POSITION":0},"material":1},{"attributes":{"POSITION":0},"material":0}]},
				{"primitives":[{"attributes":{"POSITION":0}}]}],
			"nodes":[
				{"name":"place","translation":[10,0,0],"scale":[2,2,2],"children":[1,2]},
				{"name":"step","translation":[0,3,0],"mesh":0},
				{"name":"stone","rotation":[0,0,0.70710678,0.70710678],"mesh":1}],
			"scenes":[{"nodes":[0]}],"scene":0}"#;
		let asset = load(json, &mut |_| Err("none".into())).unwrap();
		let pieces: Vec<_> = asset.pieces().collect();
		let names = pieces.iter().map(|piece| (piece.node(), piece.material()));
		assert!(names.eq([("step", "wood"), ("step", "mud"), ("stone", "")]));

		let step = [[10.0, 6.0, 0.0], [12.0, 6.0, 0.0], [10.0, 8.0, 0.0]];
		let stone = [[10.0, 0.0, 0.0], [10.0, 2.0, 0.0], [8.0, 0.0, 0.0]];

		for (piece, expected) in pieces.iter().zip([step, step, stone]) {
			let [triangle] = piece.triangles().collect::<Vec<_>>()[..] else {
				panic!("it has one triangle");
			};

			for (corner, expected) in triangle.into_iter().zip(expected) {
				assert!(corner.abs_diff_eq(expected.into(), 1.0e-5), "{corner}");
			}
		}
	}

	#[test]
	fn a_file_requiring_texture_transforms_loads() {
		let json = br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_texture_transform"]}"#;
		assert!(load(json, &mut |_| Err("none".into())).is_ok());
	}

	#[test]
	fn unsupported_required_extensions_are_refused() {
		let json =
			br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
		let error = load(json, &mut |_| Err("none".into())).unwrap_err();
		assert!(
			matches!(error, LoadError::Extension(name) if name == "KHR_draco_mesh_compression")
		);
	}

	#[test]
	fn paths_outside_the_folder_are_never_resolved() {
		let json =
			br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4,"uri":"../secret.bin"}]}"#;
		let mut asked = false;
		let error = load(json, &mut |_| {
			asked = true;
			Ok(vec![0; 4])
		})
		.unwrap_err();
		assert!(!asked);
		assert!(matches!(error, LoadError::Resource(_)));
	}

	/// A cube from -0.5 to 0.5 split at its hard edges, as exporters write
	/// one: four vertices a face, each with its face's normal, 24 in all,
	/// and 12 triangles wound counter-clockwise seen from outside.
	fn split_cube() -> (Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>) {
		let mut positions = Vec::new();
		let mut normals = Vec::new();
		let mut triangles = Vec::new();

		for normal in [
			Vec3::X,
			Vec3::NEG_X,
			Vec3::Y,
			Vec3::NEG_Y,
			Vec3::Z,
			Vec3::NEG_Z,
		] {
			// Two axes across the face with u x v = normal, so the corners go
			// round it counter-clockwise.
			let u = normal.any_orthonormal_vector();
			let v = normal.cross(u);
			let base = positions.len() as u32;

			for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
				positions.push((normal + u * a + v * b) * 0.5);
				normals.push(normal);
			}

			triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
		}

		(positions, normals, triangles)
	}

	/// The split cube as a file whose one mesh has two primitives of three
	/// faces each, both reading the same vertices, with a `COLOR_1` of
	/// `(type, component type, bytes)` when one is given.
	fn split_cube_file(color_1: Option<(&str, u32, Vec<u8>)>) -> Result<Asset, LoadError> {
		let (positions, normals, triangles) = split_cube();
		let mut bin: Vec<u8> = positions
			.iter()
			.chain(&normals)
			.flat_map(Vec3::to_array)
			.flat_map(f32::to_le_bytes)
			.collect();
		bin.extend(
			triangles
				.iter()
				.flatten()
				.flat_map(|index| index.to_le_bytes()),
		);

		let (attribute, view, accessor) = match color_1 {
			Some((kind, component, bytes)) => {
				let offset = bin.len();
				let length = bytes.len();
				bin.extend(bytes);
				(
					r#","COLOR_1":4"#.to_owned(),
					format!(r#",{{"buffer":0,"byteOffset":{offset},"byteLength":{length}}}"#),
					format!(
						r#",{{"bufferView":3,"componentType":{component},"normalized":{},"count":24,"type":"{kind}"}}"#,
						component != 5126
					),
				)
			}
			None => (String::new(), String::new(), String::new()),
		};

		let json = format!(
			r#"{{"asset":{{"version":"2.0"}},
			"buffers":[{{"byteLength":{},"uri":"cube.bin"}}],
			"bufferViews":[{{"buffer":0,"byteLength":288}},{{"buffer":0,"byteOffset":288,"byteLength":288}},
				{{"buffer":0,"byteOffset":576,"byteLength":144}}{view}],
			"accessors":[
				{{"bufferView":0,"componentType":5126,"count":24,"type":"VEC3","min":[-0.5,-0.5,-0.5],"max":[0.5,0.5,0.5]}},
				{{"bufferView":1,"componentType":5126,"count":24,"type":"VEC3"}},
				{{"bufferView":2,"componentType":5125,"count":18,"type":"SCALAR"}},
				{{"bufferView":2,"byteOffset":72,"componentType":5125,"count":18,"type":"SCALAR"}}{accessor}],
			"meshes":[{{"primitives":[
				{{"attributes":{{"POSITION":0,"NORMAL":1{attribute}}},"indices":2}},
				{{"attributes":{{"POSITION":0,"NORMAL":1{attribute}}},"indices":3}}]}}],
			"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
			bin.len()
		);

		load(json.as_bytes(), &mut |_| Ok(bin.clone()))
	}

	#[test]
	fn outline_normals_weld_across_hard_edges() {
		let (positions, normals, _) = split_cube();
		let welded = welded_normals(&positions, &normals);

		// Three faces meet at right angles at every corner, so each of the
		// corner's three copies points out along the same diagonal.
		for (point, normal) in positions.iter().zip(&welded) {
			let diagonal = point.signum() / 3.0_f32.sqrt();
			assert!(normal.abs_diff_eq(diagonal, 1.0e-6), "{point} {normal}");
		}

		// Copies with the same normal, as a seam splits, count once; a lone
		// vertex keeps its own; and the two sides of a sheet, which cancel,
		// keep theirs.
		let points = [
			Vec3::ZERO,
			Vec3::ZERO,
			Vec3::ZERO,
			Vec3::X,
			Vec3::Y,
			Vec3::Y,
		];
		let normals = [Vec3::X, Vec3::X, Vec3::Y, Vec3::Z, Vec3::Z, Vec3::NEG_Z];
		let between = Vec3::new(1.0, 1.0, 0.0).normalize();
		let welded = welded_normals(&points, &normals);
		assert!(
			welded[..3]
				.iter()
				.all(|normal| normal.abs_diff_eq(between, 1.0e-6)),
			"{welded:?}"
		);
		assert_eq!(welded[3..], [Vec3::Z, Vec3::Z, Vec3::NEG_Z]);
		assert_eq!(welded_normals(&[], &[]), Vec::<Vec3>::new());
	}

	#[test]
	fn outline_normals_weld_across_a_meshs_primitives() {
		let asset = split_cube_file(None).unwrap();
		assert_eq!(asset.mesh_count(), (1, 2));
		assert_eq!(asset.vertices.len(), 48, "each primitive reads all 24");
		assert_eq!(asset.ink_vertices.len(), asset.vertices.len());
		// 1/sqrt(3) in signed normalized bytes.
		let corner = (127.0 / 3.0_f32.sqrt()).round() as i8;

		// The corner at (+, +, +) has faces +x and +y in the first primitive
		// and +z in the second: welded per primitive, the copies would part.
		for (vertex, ink) in asset.vertices.iter().zip(&asset.ink_vertices) {
			let expected = Vec3::from(vertex.position)
				.signum()
				.to_array()
				.map(|sign| sign as i8 * corner);
			assert_eq!(ink.normal, expected, "{:?}", vertex.position);
			assert_eq!(ink.weight, 0, "with no COLOR_1, the part's own line");
		}
	}

	#[test]
	fn color_1s_red_channel_weighs_the_line() {
		assert_eq!(ink_weight_byte(0.0), -127, "no line");
		assert_eq!(ink_weight_byte(0.5), 0, "the part's line");
		assert_eq!(ink_weight_byte(1.0), 127, "twice as heavy");
		assert_eq!(ink_weight_byte(0.75), 64);
		assert_eq!(ink_weight_byte(3.0), 127);
		assert_eq!(ink_weight_byte(-1.0), -127);
		assert_eq!(ink_weight_byte(f32::NAN), 0);

		// Floats, red rising across the vertices; green, blue and alpha are
		// free for other uses.
		let colors: Vec<u8> = (0..24)
			.flat_map(|vertex| [vertex as f32 / 23.0, 0.3, 0.9, 1.0])
			.flat_map(f32::to_le_bytes)
			.collect();
		let asset = split_cube_file(Some(("VEC4", 5126, colors))).unwrap();

		for (index, ink) in asset.ink_vertices.iter().enumerate() {
			assert_eq!(ink.weight, ink_weight_byte((index % 24) as f32 / 23.0));
		}

		// Normalized bytes, as gltfpack writes them: 0, 128 and 255.
		let colors: Vec<u8> = (0..24_u8)
			.flat_map(|vertex| [[0, 128, 255][usize::from(vertex % 3)], 7, 7])
			.collect();
		let asset = split_cube_file(Some(("VEC3", 5121, colors))).unwrap();

		for (index, ink) in asset.ink_vertices.iter().enumerate() {
			assert_eq!(ink.weight, [-127, 0, 127][index % 24 % 3], "vertex {index}");
		}

		// Anything else is not a colour.
		let colors = [0.5_f32; 48]
			.iter()
			.flat_map(|value| value.to_le_bytes())
			.collect();
		assert!(matches!(
			split_cube_file(Some(("VEC2", 5126, colors))),
			Err(LoadError::Malformed(_))
		));
	}

	#[test]
	fn units_undo_the_rest_poses_scale() {
		let node = |scale: f32, children: Vec<usize>, skin: Option<usize>| AssetNode {
			name: String::new(),
			parent: None,
			children,
			translation: Vec3::new(1.0, 2.0, 3.0),
			rotation: Quat::from_rotation_y(0.7),
			scale: Vec3::splat(scale),
			mesh: None,
			skin,
			weights: None,
		};
		let asset = Asset {
			nodes: vec![
				node(0.5, vec![1, 2], None),
				node(0.25, Vec::new(), None),
				node(1.0, Vec::new(), Some(0)),
				node(4.0, Vec::new(), None),
				node(0.0, Vec::new(), None),
			],
			roots: vec![0, 3, 4],
			skins: vec![Skin {
				joints: vec![3],
				inverse_bind: vec![Mat4::from_scale(Vec3::splat(0.5))],
				joint_radius: vec![0.0],
			}],
			..Asset::default()
		};
		let units = rest_units(&asset);
		let expected = [
			0.5, // A quantized mesh's node scales it down, under its parents.
			0.125,
			// A skin is placed by its joints, not its node: the first
			// joint's rest pose after its inverse bind.
			2.0, 4.0, // A flat node measures nothing, so its units are one.
			1.0,
		];

		for (unit, expected) in units.iter().zip(expected) {
			assert!((unit - expected).abs() < 1.0e-5, "{units:?}");
		}

		assert_eq!(units.len(), 5);
	}

	#[test]
	fn welded_normals_weld_across_cell_boundaries() {
		// Mesh spans [0, 1] -> length = 1.0, tolerance = 1e-5.
		// Test seam copies 2e-8 apart straddling both 0.5e-5 and 4.0e-5 cell
		// boundaries.
		for boundary in [0.5e-5_f32, 4.0e-5_f32] {
			let a = Vec3::new(boundary - 1.0e-8, 0.0, 0.0);
			let b = Vec3::new(boundary + 1.0e-8, 0.0, 0.0);
			let far = Vec3::new(1.0, 0.0, 0.0);
			let welded = welded_normals(&[a, b, far], &[Vec3::X, Vec3::Y, Vec3::Z]);
			assert!(
				welded[0].abs_diff_eq(welded[1], 1.0e-5),
				"vertices 2e-8 apart failed to weld across boundary {boundary:e}: {:?} vs {:?}",
				welded[0],
				welded[1]
			);
			assert!(welded[2].abs_diff_eq(Vec3::Z, 1.0e-5));
		}
	}

	#[test]
	fn welded_normals_do_not_overflow_on_extreme_bounds() {
		// Valid finite f32 positions whose difference overflows f32 to +inf.
		let points = [
			Vec3::new(-1.0e38, 0.0, 0.0),
			Vec3::new(1.0e38, 0.0, 0.0),
			Vec3::new(0.0, 1.0, 0.0),
		];
		let normals = [Vec3::X, Vec3::Y, Vec3::Z];
		let welded = welded_normals(&points, &normals);
		assert_eq!(welded[2], Vec3::Z, "distant vertex got welded: {welded:?}");
	}

	#[test]
	fn welding_a_dense_cell_stays_near_linear() {
		// Two far corners make the weld tolerance 1 cm, in cells 4 cm wide.
		// A lattice of 46 656 distinct points 1 mm apart then fills one cell,
		// each point twice, with a different normal on each copy. Comparing
		// every pair in that cell took minutes.
		let side = 36_usize;
		let mut positions = vec![Vec3::ZERO, Vec3::splat(1000.0 / 3.0_f32.sqrt())];
		let mut normals = vec![Vec3::Z, Vec3::Z];

		for x in 0..side {
			for y in 0..side {
				for z in 0..side {
					let point = Vec3::new(x as f32, y as f32, z as f32) * 1.0e-3 + 0.481;
					positions.extend([point, point]);
					normals.extend([Vec3::X, Vec3::Y]);
				}
			}
		}

		let started = std::time::Instant::now();
		let welded = welded_normals(&positions, &normals);
		let elapsed = started.elapsed();
		let mean = (Vec3::X + Vec3::Y).normalize();
		assert!(
			welded[2..]
				.iter()
				.all(|normal| normal.abs_diff_eq(mean, 1.0e-5)),
			"the copies of each point weld"
		);
		assert!(
			elapsed < std::time::Duration::from_secs(10),
			"welding {} vertices with {} distinct points in one cell took {elapsed:?}",
			positions.len(),
			side * side * side
		);
	}

	#[test]
	fn node_seeds_match_ieee_crc32() {
		assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
		assert_ne!(crc32(b"head_0"), crc32(b"robe_0"));
	}

	/// Builds a minimal faceted bent strip (two flat quads meeting at a 90°
	/// corner, with a second strip along `+x` so vertices sit 1 and 2 rings
	/// away from the corner) with optional root and mesh `outlineSmoothRings`
	/// glTF extras.
	fn bent_faceted_gltf(root_extra: Option<u8>, mesh_extra: Option<u8>) -> Vec<u8> {
		// 3 flat quads along x=0..1..2 (normal +z) and 1 bent down at x=0 into
		// z=0..-1 (normal -x). Vertex 2 at (1, 0, 0) is 1 ring from the 90 deg
		// crease at x=0; vertex 4 at (2, 0, 0) is 2 rings away.
		let positions: [[f32; 3]; 12] = [
			// Quad A: x in [0, 1], z=0, normal +z
			[0.0, 0.0, 0.0],
			[1.0, 0.0, 0.0],
			[1.0, 1.0, 0.0],
			[0.0, 1.0, 0.0],
			// Quad B: x in [1, 2], z=0, normal +z
			[1.0, 0.0, 0.0],
			[2.0, 0.0, 0.0],
			[2.0, 1.0, 0.0],
			[1.0, 1.0, 0.0],
			// Quad C: x=0, z in [-1, 0], normal -x
			[0.0, 0.0, -1.0],
			[0.0, 0.0, 0.0],
			[0.0, 1.0, 0.0],
			[0.0, 1.0, -1.0],
		];
		let normals: [[f32; 3]; 12] = [
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[0.0, 0.0, 1.0],
			[-1.0, 0.0, 0.0],
			[-1.0, 0.0, 0.0],
			[-1.0, 0.0, 0.0],
			[-1.0, 0.0, 0.0],
		];
		let indices: [u16; 18] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 8, 9, 10, 8, 10, 11];

		let mut bin = Vec::new();
		let pos_off = bin.len();

		for p in &positions {
			for v in p {
				bin.extend_from_slice(&v.to_le_bytes());
			}
		}

		let pos_len = bin.len() - pos_off;
		let norm_off = bin.len();

		for n in &normals {
			for v in n {
				bin.extend_from_slice(&v.to_le_bytes());
			}
		}

		let norm_len = bin.len() - norm_off;
		let idx_off = bin.len();

		for i in &indices {
			bin.extend_from_slice(&i.to_le_bytes());
		}

		let idx_len = bin.len() - idx_off;

		while !bin.len().is_multiple_of(4) {
			bin.push(0);
		}

		let root_ext = root_extra
			.map(|rings| format!(r#","extras":{{"outlineSmoothRings":{rings}}}"#))
			.unwrap_or_default();
		let mesh_ext = mesh_extra
			.map(|rings| format!(r#","extras":{{"outlineSmoothRings":{rings}}}"#))
			.unwrap_or_default();
		let json = format!(
			r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"name":"strip","mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1}},"indices":2}}]{mesh_ext}}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},{{"buffer":0,"byteOffset":{norm_off},"byteLength":{norm_len}}},{{"buffer":0,"byteOffset":{idx_off},"byteLength":{idx_len}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":12,"type":"VEC3","min":[0,0,-1],"max":[2,1,0]}},{{"bufferView":1,"componentType":5126,"count":12,"type":"VEC3"}},{{"bufferView":2,"componentType":5123,"count":18,"type":"SCALAR"}}]{root_ext}}}"#,
			bin.len()
		);
		let mut json_bytes = json.into_bytes();

		while !json_bytes.len().is_multiple_of(4) {
			json_bytes.push(b' ');
		}

		let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
		let mut glb = Vec::with_capacity(total);

		glb.extend_from_slice(b"glTF");
		glb.extend_from_slice(&2_u32.to_le_bytes());
		glb.extend_from_slice(&(total as u32).to_le_bytes());
		glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
		glb.extend_from_slice(&json_bytes);
		glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
		glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());

		glb.extend_from_slice(&bin);
		glb
	}

	#[test]
	fn outline_smooth_rings_defaults_to_unchanged_and_propagates_across_rings() {
		let bytes = bent_faceted_gltf(None, None);
		let default_asset = Asset::from_slice(&bytes).unwrap();
		let zero_asset = Asset::from_slice_with_options(
			&bytes,
			LoadOptions {
				outline_smooth_rings: Some(0),
			},
		)
		.unwrap();
		assert_eq!(
			default_asset.ink_vertices, zero_asset.ink_vertices,
			"default and 0 rings keep today's hull byte-for-byte unchanged"
		);
		// Vertex 1 (at x=1, 1 ring from crease) is pure +z without smoothing.
		assert_eq!(default_asset.ink_vertices[1].normal, [0, 0, 127]);
		// Vertex 5 (at x=2, 2 rings from crease) is pure +z without smoothing.
		assert_eq!(default_asset.ink_vertices[5].normal, [0, 0, 127]);

		// 1 ring tilts vertex 1 (1 hop from crease) toward -x, while vertex 5
		// (2 hops) stays pure +z.
		let ring1 = Asset::from_slice_with_options(
			&bytes,
			LoadOptions {
				outline_smooth_rings: Some(1),
			},
		)
		.unwrap();
		assert!(
			ring1.ink_vertices[1].normal[0] < -10,
			"1 ring spreads crease to 1-hop neighbor: {:?}",
			ring1.ink_vertices[1].normal
		);
		assert_eq!(
			ring1.ink_vertices[5].normal,
			[0, 0, 127],
			"1 ring does not reach 2-hop vertex"
		);

		// 2 rings reaches vertex 5 (2 hops away) as well.
		let ring2 = Asset::from_slice_with_options(
			&bytes,
			LoadOptions {
				outline_smooth_rings: Some(2),
			},
		)
		.unwrap();
		assert!(
			ring2.ink_vertices[5].normal[0] < -5,
			"2 rings reaches 2-hop vertex: {:?}",
			ring2.ink_vertices[5].normal
		);

		// Clamping at MAX_OUTLINE_SMOOTH_RINGS.
		let capped = Asset::from_slice_with_options(
			&bytes,
			LoadOptions {
				outline_smooth_rings: Some(99),
			},
		)
		.unwrap();
		let max_rings = Asset::from_slice_with_options(
			&bytes,
			LoadOptions {
				outline_smooth_rings: Some(MAX_OUTLINE_SMOOTH_RINGS),
			},
		)
		.unwrap();
		assert_eq!(capped.ink_vertices, max_rings.ink_vertices);

		// glTF extras: mesh beats root, explicit LoadOptions beats both.
		let with_root = Asset::from_slice(&bent_faceted_gltf(Some(2), None)).unwrap();
		assert_eq!(with_root.ink_vertices, ring2.ink_vertices);

		let with_mesh = Asset::from_slice(&bent_faceted_gltf(Some(2), Some(1))).unwrap();
		assert_eq!(with_mesh.ink_vertices, ring1.ink_vertices);

		let override_zero = Asset::from_slice_with_options(
			&bent_faceted_gltf(Some(2), Some(2)),
			LoadOptions {
				outline_smooth_rings: Some(0),
			},
		)
		.unwrap();
		assert_eq!(override_zero.ink_vertices, default_asset.ink_vertices);
	}

	/// A closed tetrahedron, one primitive with every face's corners copied,
	/// whose apex copies sit at `apex_x` (one face) and `apex_x_again` (two).
	fn closed_tetrahedron(apex_x: f32, apex_x_again: f32) -> Asset {
		let a = [0.0_f32, 0.0, 0.0];
		let b = [1.0, 0.0, 0.0];
		let c = [0.0, 1.0, 0.0];
		let apex = [apex_x, 0.3, 1.0];
		let apex_again = [apex_x_again, 0.3, 1.0];
		let faces = [
			[a, c, b],
			[a, b, apex],
			[b, c, apex_again],
			[c, a, apex_again],
		];
		let mut asset = Asset::default();

		for position in faces.into_iter().flatten() {
			asset.vertices.push(Vertex {
				position,
				normal: [0.0, 0.0, 1.0],
				uv: [0.0, 0.0, 0.0, 0.0],
				color: [255; 4],
				tangent: [127, 0, 0, 127],
			});
			asset.ink_vertices.push(InkVertex::default());
		}

		asset.indices = (0..12).collect();
		asset.meshes.push(Mesh {
			primitives: vec![Primitive {
				base_vertex: 0,
				vertex_count: 12,
				first_index: 0,
				index_count: 12,
				material: 0,
				bounds: Aabb::EMPTY,
				skin_base: None,
				morph: None,
				slopes: None,
				has_open_edges: false,
				bvh: crate::bvh::MeshBvh::default(),
			}],
			..Mesh::default()
		});
		asset
	}

	#[test]
	fn knockout_keeps_a_closed_mesh_closed_at_a_cell_boundary() {
		// The knockout welds within a hundred-thousandth of the bounds'
		// diagonal, here the square root of 3, and once rounded to a grid
		// that wide. Put the apex's copies one ulp apart, on either side of a
		// half cell of that grid.
		let cell = 3.0_f64.sqrt() * 1.0e-5;
		let boundary = (20_000.0 + 0.5) * cell;
		let nearest = boundary as f32;
		let (low, high) = if f64::from(nearest) < boundary {
			(nearest, f32::from_bits(nearest.to_bits() + 1))
		} else {
			(f32::from_bits(nearest.to_bits() - 1), nearest)
		};

		let mut same = closed_tetrahedron(high, high);
		build_knockout_vertices(&mut same);
		assert!(!same.meshes[0].primitives[0].has_open_edges);

		let mut split = closed_tetrahedron(low, high);
		build_knockout_vertices(&mut split);
		assert!(
			!split.meshes[0].primitives[0].has_open_edges,
			"a closed tetrahedron whose apex copies are one ulp apart ({low:e} and {high:e}) has \
			 open edges"
		);
		assert!(
			split.knockout_vertices.is_empty(),
			"a closed mesh needs no knockout normals"
		);
	}

	#[test]
	fn smoothing_keeps_a_corners_copies_together_at_a_cell_boundary() {
		// Smoothing snaps to a grid 1.2 mm across here. Put the apex's copies
		// one ulp apart, on either side of a half cell, with each face's own
		// normal, so copies that fall apart smooth to different normals.
		let boundary = (288.0 + 0.5) * 1.2e-3_f64;
		let nearest = boundary as f32;
		let (low, high) = if f64::from(nearest) < boundary {
			(nearest, f32::from_bits(nearest.to_bits() + 1))
		} else {
			(f32::from_bits(nearest.to_bits() - 1), nearest)
		};

		let mut asset = closed_tetrahedron(low, high);

		for face in asset.vertices.chunks_mut(3) {
			let [a, b, c] = [0, 1, 2].map(|index| Vec3::from(face[index].position));
			let normal = (b - a).cross(c - a).normalize().to_array();

			for vertex in face {
				vertex.normal = normal;
			}
		}

		smooth_mesh_outline_normals(&mut asset, 0, 1);
		let apex = [5, 8, 11].map(|index| asset.ink_vertices[index].normal);
		assert!(
			apex.iter().all(|normal| *normal == apex[0]),
			"the apex's copies at {low:e} and {high:e} smooth apart: {apex:?}"
		);
	}

	#[test]
	fn smoothing_welds_1_2_mm_on_finely_quantized_meshes() {
		// Quantized meshes measure in units of a few hundredths of a
		// millimetre; a mesh 1.2 m across still smooths across 1.2 mm.
		for unit in [1.0_f32, 1.0e-3, 5.0e-5, 3.8e-5] {
			let cell = smoothing_cell(1.2 / f64::from(unit), unit) * f64::from(unit);
			assert!(
				(cell - 1.2e-3).abs() < 1.0e-9,
				"a unit of {unit} m smooths across {cell} m"
			);
		}
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn only_ink_that_the_vertices_do_not_say_is_kept() {
		use crate::renderer::fixture;

		// Each normal of a smooth sphere is already what the line needs, but for the
		// copies at its seam, so look at one without any.
		let asset = Asset::from_slice(&fixture::flat_quad([-1.0; 2], [1.0; 2], 0.0, "quad"));
		let asset = asset.unwrap();
		assert!(asset.ink_vertices.is_empty());
		let expected = InkVertex {
			normal: [0, 0, 127],
			weight: 0,
		};
		assert_eq!(*asset.ink(), [expected; 4]);

		let asset = split_cube_file(None).unwrap();
		assert_eq!(*asset.ink(), asset.ink_vertices);
		assert_ne!(asset.ink_vertices[0], InkVertex::of(&asset.vertices[0]));
	}

	/// Two parts of three vertices with a skin of six joints. With `extra`, the second
	/// part's last vertex follows a fifth one that much.
	#[cfg(not(target_arch = "wasm32"))]
	fn two_skins(extra: Option<f32>) -> Asset {
		let mut builder = crate::renderer::fixture::Builder::default();
		let positions = [0., 0., 0., 1., 0., 0., 0., 1., 0.];
		let position = builder.floats(&positions, 3, true);
		let joints = builder.u16s(&[0, 1, 2, 3].repeat(3), 4);
		let weights = builder.floats(&[0.4, 0.3, 0.2, 0.1].repeat(3), 4, false);
		let first = format!(r#""POSITION":{position},"JOINTS_0":{joints},"WEIGHTS_0":{weights}"#);
		let second = extra.map_or_else(
			|| first.clone(),
			|extra| {
				let joints = builder.u16s(&[4, 5, 0, 0].repeat(3), 4);
				let mut weights = [0.0; 12];
				weights[8] = extra;
				let weights = builder.floats(&weights, 4, false);
				format!(r#"{first},"JOINTS_1":{joints},"WEIGHTS_1":{weights}"#)
			},
		);
		let file = builder.glb(&format!(
			r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0,1,2,3,4,5,6]}}],
"nodes":[{{"mesh":0,"skin":0}},{{}},{{}},{{}},{{}},{{}},{{}}],
"meshes":[{{"primitives":[{{"attributes":{{{first}}}}},{{"attributes":{{{second}}}}}]}}],
"skins":[{{"joints":[1,2,3,4,5,6]}}]"#
		));
		Asset::from_slice(&file).unwrap()
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn eight_bones_are_kept_only_where_a_vertex_follows_more_than_four() {
		// A file may have room for eight and use none of the other four.
		for extra in [None, Some(0.0)] {
			let asset = two_skins(extra);
			assert!(asset.skin_vertices_8.is_empty(), "{extra:?}");
			assert!(!asset.has_eight_bone_skin());
			let eight = asset.eight_bones();
			assert_eq!(eight.len(), 6);

			for (eight, four) in eight.iter().zip(&asset.skin_vertices) {
				assert_eq!((eight.joints0, eight.weights0), (four.joints, four.weights));
				assert_eq!(eight.weights1, [0; 4]);
			}
		}

		let asset = two_skins(Some(0.25));
		assert!(asset.has_eight_bone_skin());
		let all = &asset.skin_vertices_8;
		assert_eq!(*asset.eight_bones(), *all);
		assert_eq!(all.len(), 6, "one for each vertex of each part");

		for (index, eight) in all.iter().enumerate() {
			let weights = [eight.weights0, eight.weights1];
			let sum: u32 = weights.as_flattened().iter().map(|w| u32::from(*w)).sum();
			assert!(sum.abs_diff(65_535) <= 4, "vertex {index}: {sum}");
			assert_eq!(eight.joints0, [0, 1, 2, 3]);
			assert_eq!(eight.weights1[0] > 0, index == 5, "vertex {index}");
		}

		assert_eq!(all[5].joints1[0], 4);
		assert_eq!(
			all[5].weights1[0], 13_107,
			"a fifth, now that all add up to one"
		);
	}
}
