//! Decodes a model's PNG and JPEG textures to RGBA with 8 bits a channel, each
//! once however many models show it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::Weak;

use xxhash_rust::xxh3::xxh3_128;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::asset::Image;
use crate::sanitize::MAX_TEXTURE_SIZE;

/// The images that some asset holds, by the hash of the file each was
/// decoded from.
static HELD: Mutex<BTreeMap<u128, Weak<Image>>> = Mutex::new(BTreeMap::new());

/// The image in a file, as [`decode`] reads it. While an asset holds it, the
/// same file gives the same image, wherever the file came from.
pub(crate) fn shared(bytes: &[u8]) -> Result<Arc<Image>, String> {
	let hash = xxh3_128(bytes);
	let held = || HELD.lock().unwrap_or_else(PoisonError::into_inner);

	if let Some(image) = held().get(&hash).and_then(Weak::upgrade) {
		return Ok(image);
	}

	// Not locked while it decodes, so other threads can load other models.
	let image = Arc::new(decode(bytes)?);
	let mut held = held();

	if let Some(sooner) = held.get(&hash).and_then(Weak::upgrade) {
		return Ok(sooner);
	}

	held.retain(|_, image| image.strong_count() > 0);
	held.insert(hash, Arc::downgrade(&image));
	Ok(image)
}

/// Decodes a PNG, JPEG, or KTX2 texture, refusing anything wider or taller
/// than [`MAX_TEXTURE_SIZE`].
fn decode(bytes: &[u8]) -> Result<Image, String> {
	if crate::ktx2::Ktx2Image::is_ktx2(bytes) {
		let ktx2 = crate::ktx2::Ktx2Image::parse(bytes).map_err(|err| err.to_string())?;

		if ktx2.width > MAX_TEXTURE_SIZE || ktx2.height > MAX_TEXTURE_SIZE {
			return Err(format!(
				"a {}×{} KTX2 texture is outside the limits",
				ktx2.width, ktx2.height
			));
		}
		return Ok(Image {
			width: ktx2.width,
			height: ktx2.height,
			pixels: vec![255; 4],
			ktx2: Some(ktx2),
		});
	}

	if bytes.starts_with(b"\x89PNG") {
		png_rgba(bytes)
	} else if bytes.starts_with(&[0xff, 0xd8]) {
		jpeg_rgba(bytes)
	} else {
		Err("only PNG, JPEG, and KTX2 textures are supported".into())
	}
}

fn png_rgba(bytes: &[u8]) -> Result<Image, String> {
	let limit = MAX_TEXTURE_SIZE as usize;
	let mut decoder = png::Decoder::new_with_limits(
		bytes,
		png::Limits {
			bytes: limit * limit * 8,
		},
	);
	decoder.set_transformations(png::Transformations::normalize_to_color8());
	let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
	let (width, height) = (reader.info().width, reader.info().height);

	if width == 0 || height == 0 || width > MAX_TEXTURE_SIZE || height > MAX_TEXTURE_SIZE {
		return Err(format!("a {width}×{height} texture is outside the limits"));
	}

	let mut buffer = vec![0; reader.output_buffer_size()];

	let info = reader
		.next_frame(&mut buffer)
		.map_err(|error| error.to_string())?;
	buffer.truncate(info.buffer_size());

	let pixels = match info.color_type {
		png::ColorType::Rgba => buffer,
		png::ColorType::Rgb => buffer
			.as_chunks::<3>()
			.0
			.iter()
			.flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
			.collect(),
		png::ColorType::GrayscaleAlpha => buffer
			.as_chunks::<2>()
			.0
			.iter()
			.flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
			.collect(),
		png::ColorType::Grayscale => buffer
			.iter()
			.flat_map(|value| [*value, *value, *value, 255])
			.collect(),
		png::ColorType::Indexed => return Err("an indexed PNG did not expand".into()),
	};

	Ok(Image::from_pixels(width, height, pixels))
}

fn jpeg_rgba(bytes: &[u8]) -> Result<Image, String> {
	let limit = MAX_TEXTURE_SIZE as usize;
	let options = DecoderOptions::default()
		.set_max_width(limit)
		.set_max_height(limit)
		.jpeg_set_out_colorspace(ColorSpace::RGBA);
	let mut decoder = JpegDecoder::new_with_options(bytes, options);
	let pixels = decoder.decode().map_err(|error| error.to_string())?;
	let info = decoder.info().ok_or("the JPEG has no header")?;
	let (width, height) = (u32::from(info.width), u32::from(info.height));

	if pixels.len() != (width * height * 4) as usize {
		return Err("the JPEG decoded to the wrong size".into());
	}

	Ok(Image::from_pixels(width, height, pixels))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A PNG file of one grey texel.
	fn dot(shade: u8) -> Vec<u8> {
		let mut file = Vec::new();
		let mut encoder = png::Encoder::new(&mut file, 1, 1);
		encoder.set_color(png::ColorType::Grayscale);
		let mut writer = encoder.write_header().unwrap();
		writer.write_image_data(&[shade]).unwrap();
		writer.finish().unwrap();
		file
	}

	#[test]
	fn a_file_is_one_image_for_as_long_as_anyone_holds_it() {
		let file = dot(7);
		let load = || shared(&file).unwrap();

		let images: Vec<Arc<Image>> = std::thread::scope(|scope| {
			let threads: Vec<_> = (0..8).map(|_| scope.spawn(load)).collect();
			threads
				.into_iter()
				.map(|thread| thread.join().unwrap())
				.collect()
		});

		assert!(images.iter().all(|image| Arc::ptr_eq(image, &images[0])));
		assert_eq!(images[0].pixels, [7, 7, 7, 255]);
		assert_eq!(shared(&dot(8)).unwrap().pixels, [8, 8, 8, 255]);

		let weak = Arc::downgrade(&images[0]);
		drop(images);
		assert_eq!(weak.strong_count(), 0, "nothing else keeps it");
		assert_eq!(load().pixels, [7, 7, 7, 255]);
	}

	#[test]
	fn a_file_that_cannot_be_read_says_so_every_time() {
		let mut torn = dot(9);
		torn.truncate(40);

		for _ in 0..2 {
			assert!(shared(&torn).is_err());
		}
	}
}
