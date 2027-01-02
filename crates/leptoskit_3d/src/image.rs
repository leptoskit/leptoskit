//! Shares decoded pixels and KTX2 levels while models need them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::Weak;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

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
fn shared(bytes: &[u8], hash: u128) -> Result<Arc<Image>, String> {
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

pub(crate) type Reader = Arc<dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync>;
pub(crate) type RangeReader =
	Arc<dyn Fn(std::ops::Range<usize>) -> Result<Vec<u8>, String> + Send + Sync>;
pub(crate) type BytesLoader = Arc<dyn Fn() -> Result<Vec<u8>, String> + Send + Sync>;
pub(crate) type ImageLoader = Arc<dyn Fn() -> Result<Arc<Image>, String> + Send + Sync>;

/// File identity survives the last copy of its pixels. Procedural images
/// share a key only with their clones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ImageKey {
	File(u128),
	Generated(u64),
}

#[derive(Clone, Debug)]
pub(crate) struct NamedImage {
	pub name: String,
	pub key: ImageKey,
	source: Source,
}

#[derive(Clone, Debug)]
enum Source {
	Kept(Arc<Image>),
	File(Arc<File>),
}

enum Fetch {
	Bytes(BytesLoader),
	Decoded(ImageLoader),
}

struct File {
	path: String,
	fetch: Fetch,
	ktx2: bool,
	pending: Mutex<Option<Arc<Image>>>,
}

impl File {
	fn pending(&self) -> std::sync::MutexGuard<'_, Option<Arc<Image>>> {
		self.pending.lock().unwrap_or_else(PoisonError::into_inner)
	}
}

impl std::fmt::Debug for File {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("File")
			.field("path", &self.path)
			.finish_non_exhaustive()
	}
}

impl PartialEq for NamedImage {
	fn eq(&self, other: &Self) -> bool {
		self.name == other.name
			&& match (&self.source, &other.source) {
				(Source::Kept(a), Source::Kept(b)) => a == b,
				(Source::File(_), Source::File(_)) => self.key == other.key,
				_ => false,
			}
	}
}

impl From<Image> for NamedImage {
	fn from(image: Image) -> Self {
		static NEXT: AtomicU64 = AtomicU64::new(0);
		Self {
			name: String::new(),
			key: ImageKey::Generated(NEXT.fetch_add(1, Ordering::Relaxed)),
			source: Source::Kept(Arc::new(image)),
		}
	}
}

impl NamedImage {
	pub fn new(
		name: String,
		bytes: &[u8],
		reload: Option<(String, Reader)>,
	) -> Result<Self, String> {
		let loader = reload.map(|(path, read)| {
			let file = path.clone();
			let load: BytesLoader = Arc::new(move || read(&file));
			(path, load)
		});

		Self::new_with_loader(name, bytes, loader)
	}

	pub fn new_with_loader(
		name: String,
		bytes: &[u8],
		reload: Option<(String, BytesLoader)>,
	) -> Result<Self, String> {
		let hash = xxh3_128(bytes);
		let image = shared(bytes, hash)?;

		let source = match reload {
			None => Source::Kept(image),
			Some((path, load)) => Source::File(Arc::new(File {
				path,
				fetch: Fetch::Bytes(load),
				ktx2: image.ktx2.is_some(),
				pending: Mutex::new(Some(image)),
			})),
		};

		Ok(Self {
			name,
			key: ImageKey::File(hash),
			source,
		})
	}

	/// Lets a kept file-backed image leave memory after GPU upload and reload via `load`.
	pub(crate) fn make_reloadable(&mut self, label: String, load: ImageLoader) {
		if !matches!(self.key, ImageKey::File(_)) {
			return;
		}

		let Source::Kept(image) = &self.source else {
			return;
		};
		let ktx2 = image.ktx2.is_some();
		let pending = Mutex::new(Some(Arc::clone(image)));
		self.source = Source::File(Arc::new(File {
			path: label,
			fetch: Fetch::Decoded(load),
			ktx2,
			pending,
		}));
	}

	/// Pins a reloadable image back into memory if it is currently resident.
	pub(crate) fn keep(&mut self) {
		let resident = match &self.source {
			Source::File(file) => file.pending().clone(),
			Source::Kept(_) => None,
		};

		if let Some(image) = resident {
			self.source = Source::Kept(image);
		}
	}

	pub fn is_ktx2(&self) -> bool {
		match &self.source {
			Source::Kept(image) => image.ktx2.is_some(),
			Source::File(file) => file.ktx2,
		}
	}

	pub fn resident(&self) -> Option<Arc<Image>> {
		match &self.source {
			Source::Kept(image) => Some(image.clone()),
			Source::File(file) => file.pending().clone(),
		}
	}

	pub fn release(&self) {
		if let Source::File(file) = &self.source {
			file.pending().take();
		}
	}

	/// Called only on a texture cache miss. A changed file must never
	/// populate the original picture's key or change a ground layer's layout.
	pub fn load(&self) -> Result<Arc<Image>, String> {
		let file = match &self.source {
			Source::Kept(image) => return Ok(image.clone()),
			Source::File(file) => file,
		};

		if let Some(image) = file.pending().clone() {
			return Ok(image);
		}

		let path = &file.path;
		let image = match &file.fetch {
			Fetch::Bytes(load) => {
				let bytes = load().map_err(|why| format!("cannot reload {path:?}: {why}"))?;
				let hash = xxh3_128(&bytes);

				if self.key != ImageKey::File(hash) {
					return Err(format!("cannot reload {path:?}: the picture has changed"));
				}

				shared(&bytes, hash).map_err(|why| format!("cannot reload {path:?}: {why}"))?
			}
			Fetch::Decoded(load) => {
				load().map_err(|why| format!("cannot reload {path:?}: {why}"))?
			}
		};
		// Other slots in this upload may need the same picture again.
		*file.pending() = Some(image.clone());
		Ok(image)
	}
}

pub(crate) fn resident_bytes(assets: impl IntoIterator<Item = Arc<crate::Asset>>) -> u64 {
	let mut seen = std::collections::HashSet::new();
	let mut bytes = 0;

	for asset in assets {
		for image in asset.all_images() {
			if let Some(data) = image.resident()
				&& seen.insert(image.key)
			{
				bytes += data.bytes();
			}
		}
	}

	bytes
}

impl Image {
	fn bytes(&self) -> u64 {
		let levels = self.ktx2.iter().flat_map(|image| &image.levels);
		self.pixels.len() as u64 + levels.map(|level| level.data.len() as u64).sum::<u64>()
	}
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

	fn shared(bytes: &[u8]) -> Result<Arc<Image>, String> {
		super::shared(bytes, xxh3_128(bytes))
	}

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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod residency;
