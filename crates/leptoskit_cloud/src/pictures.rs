//! Logos and profile pictures: a project's logo, an organisation's, and a
//! person's picture, which is their personal organisation's logo.
//!
//! The control plane keeps each as a small square PNG in its own database
//! and serves it at [`address`]: a random ID that changes whenever the
//! picture does, so the address can be kept for a year. The console turns
//! whatever someone picks (a JPEG, an SVG, a large photo) into such a PNG
//! in the browser before it sends it, which also drops a photo's metadata;
//! the server takes nothing else.

use uuid::Uuid;

/// The largest picture the server keeps, in bytes.
pub const MAX_BYTES: usize = 256 * 1024;

/// The smallest side a picture may have, in pixels.
pub const MIN_SIDE: u32 = 32;

/// The largest side a picture may have, in pixels.
pub const MAX_SIDE: u32 = 512;

/// Where the control plane serves pictures, followed by the picture's ID.
pub const PATH_PREFIX: &str = "/_leptoskit/picture/";

/// Every PNG starts with these eight bytes.
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// The address of picture `id` on the control plane's origin.
#[must_use]
pub fn address(id: Uuid) -> String {
	format!("{PATH_PREFIX}{id}")
}

/// Why a picture was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
	/// More than [`MAX_BYTES`].
	#[error("a picture is at most {} KiB, and this is {} KiB", MAX_BYTES / 1024, .0.div_ceil(1024))]
	TooLarge(usize),
	/// Not a PNG, or one whose header is broken.
	#[error("a picture is a PNG, and this isn't one")]
	NotPng,
	/// Not square.
	#[error("a picture is square, and this is {0}×{1} pixels")]
	NotSquare(u32, u32),
	/// Smaller than [`MIN_SIDE`] or larger than [`MAX_SIDE`].
	#[error("a picture is {MIN_SIDE} to {MAX_SIDE} pixels a side, and this is {0}")]
	Side(u32),
}

/// Checks that `png` is a picture the cloud keeps: a PNG by its signature
/// and header, square, [`MIN_SIDE`] to [`MAX_SIDE`] pixels a side, and at
/// most [`MAX_BYTES`]. Answers its side.
///
/// # Errors
///
/// The first rule it breaks.
pub fn check(png: &[u8]) -> Result<u32, PictureError> {
	if png.len() > MAX_BYTES {
		return Err(PictureError::TooLarge(png.len()));
	}

	// The signature, then the header chunk: its length (13), its type,
	// the width and height, five bytes about how it's stored, and its
	// checksum.
	let header = png.get(..33).ok_or(PictureError::NotPng)?;

	if header[..8] != SIGNATURE || header[8..12] != [0, 0, 0, 13] || &header[12..16] != b"IHDR" {
		return Err(PictureError::NotPng);
	}

	let number = |at: usize| {
		u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
	};
	let (width, height) = (number(16), number(20));

	if width != height {
		return Err(PictureError::NotSquare(width, height));
	}

	if !(MIN_SIDE..=MAX_SIDE).contains(&width) {
		return Err(PictureError::Side(width));
	}

	Ok(width)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The start of a PNG `width` by `height`, padded to `len` bytes.
	fn png(width: u32, height: u32, len: usize) -> Vec<u8> {
		let mut bytes = SIGNATURE.to_vec();
		bytes.extend([0, 0, 0, 13]);
		bytes.extend(b"IHDR");
		bytes.extend(width.to_be_bytes());
		bytes.extend(height.to_be_bytes());
		bytes.extend([8, 6, 0, 0, 0]);
		bytes.resize(len.max(bytes.len()), 0);
		bytes
	}

	#[test]
	fn a_square_png_within_the_limits_is_kept() {
		assert_eq!(check(&png(256, 256, 100)), Ok(256));
		assert_eq!(check(&png(MIN_SIDE, MIN_SIDE, 33)), Ok(MIN_SIDE));
		assert_eq!(check(&png(MAX_SIDE, MAX_SIDE, MAX_BYTES)), Ok(MAX_SIDE));
	}

	#[test]
	fn anything_else_is_refused_with_its_reason() {
		assert_eq!(
			check(&png(256, 256, MAX_BYTES + 1)),
			Err(PictureError::TooLarge(MAX_BYTES + 1))
		);
		assert_eq!(
			check(&png(256, 128, 100)),
			Err(PictureError::NotSquare(256, 128))
		);
		assert_eq!(check(&png(16, 16, 100)), Err(PictureError::Side(16)));
		assert_eq!(check(&png(1024, 1024, 100)), Err(PictureError::Side(1024)));
		assert_eq!(
			check(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
			Err(PictureError::NotPng)
		);
		assert_eq!(check(&[0xff, 0xd8, 0xff, 0xe0]), Err(PictureError::NotPng));
		assert_eq!(check(&png(256, 256, 20)[..20]), Err(PictureError::NotPng));

		let mut wrong_chunk = png(256, 256, 100);
		wrong_chunk[12..16].copy_from_slice(b"IDAT");
		assert_eq!(check(&wrong_chunk), Err(PictureError::NotPng));
	}

	#[test]
	fn the_reasons_read_as_sentences() {
		assert_eq!(
			PictureError::NotSquare(300, 200).to_string(),
			"a picture is square, and this is 300×200 pixels"
		);
		assert_eq!(
			PictureError::TooLarge(300 * 1024).to_string(),
			"a picture is at most 256 KiB, and this is 300 KiB"
		);
	}
}
