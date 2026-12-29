//! Named stretches of an animation, kept in the file beside it.
//!
//! glTF has no place for them, so they are in the animation's `extras`:
//!
//! ```json
//! { "name": "walk", "extras": { "labels": [{ "name": "heel_l", "start": 0.1, "end": 0.7 }] } }
//! ```

use serde::Deserialize as _;
use serde_json::Value;
use serde_json::json;

use super::GLB_CHUNK_HEADER;
use super::GLB_HEADER;
use super::LoadError;
use super::container;
use super::malformed;
use crate::asset::ClipLabel;

/// The most labels read from one animation.
const MAX_LABELS: usize = 4096;
const JSON_CHUNK: u32 = 0x4E4F_534A;

/// The labels in an animation's `extras`, which may hold anything. What is not
/// a label is passed over.
pub(super) fn read(extras: Option<&Value>) -> Vec<ClipLabel> {
	let labels = extras
		.and_then(|extras| extras.get("labels"))
		.and_then(Value::as_array);
	let mut labels: Vec<ClipLabel> = labels
		.into_iter()
		.flatten()
		.take(MAX_LABELS)
		.filter_map(|label| ClipLabel::deserialize(label).ok())
		.filter(|label| label.start.is_finite() && label.end >= label.start)
		.collect();
	labels.sort_by(|a, b| a.start.total_cmp(&b.start));
	labels
}

/// The file `bytes` with `labels` in place of the ones `clip` had.
pub(crate) fn write(bytes: &[u8], clip: &str, labels: &[ClipLabel]) -> Result<Vec<u8>, LoadError> {
	let (json, _) = container(bytes)?;
	let mut document: Value =
		serde_json::from_slice(json).map_err(|error| LoadError::Format(error.to_string()))?;
	let animation = document
		.get_mut("animations")
		.and_then(Value::as_array_mut)
		.into_iter()
		.flatten()
		.enumerate()
		.find(|(index, animation)| match animation.get("name") {
			Some(name) => name == clip,
			None => format!("animation{index}") == clip,
		})
		.map(|(_, animation)| animation)
		.ok_or_else(|| malformed(format!("there is no animation named {clip:?}")))?;

	if !animation.get("extras").is_some_and(Value::is_object) {
		animation["extras"] = json!({});
	}

	animation["extras"]["labels"] = labels
		.iter()
		.map(|label| json!({ "name": label.name, "start": label.start, "end": label.end }))
		.collect();
	let mut json = document.to_string().into_bytes();

	if !bytes.starts_with(b"glTF") {
		return Ok(json);
	}

	json.resize(json.len().next_multiple_of(4), b' ');
	replace_json_chunk(bytes, &json)
}

/// The `.glb` in `bytes` with another JSON chunk, and every other chunk as it
/// was. `container` has checked that the chunks are whole.
fn replace_json_chunk(bytes: &[u8], json: &[u8]) -> Result<Vec<u8>, LoadError> {
	let word = |offset: usize| u32::from_le_bytes([0, 1, 2, 3].map(|byte| bytes[offset + byte]));
	let length = (word(GLB_HEADER - 4) as usize).min(bytes.len());
	let mut glb = bytes[..GLB_HEADER].to_vec();
	let mut offset = GLB_HEADER;
	let mut replaced = false;

	while offset + GLB_CHUNK_HEADER <= length {
		let end = offset + GLB_CHUNK_HEADER + word(offset) as usize;
		let next = end.next_multiple_of(4);

		if word(offset + 4) == JSON_CHUNK && !replaced {
			replaced = true;
			let size = u32::try_from(json.len()).map_err(|_| LoadError::TooLarge("its JSON"))?;
			glb.extend_from_slice(&size.to_le_bytes());
			glb.extend_from_slice(&JSON_CHUNK.to_le_bytes());
			glb.extend_from_slice(json);
		} else {
			glb.extend_from_slice(&bytes[offset..end]);

			glb.resize(glb.len().next_multiple_of(4), 0);
		}

		offset = next;
	}

	let length = u32::try_from(glb.len()).map_err(|_| LoadError::TooLarge("the file"))?;
	glb[GLB_HEADER - 4..GLB_HEADER].copy_from_slice(&length.to_le_bytes());

	Ok(glb)
}
