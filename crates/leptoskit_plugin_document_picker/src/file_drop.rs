//! Window-level file drags for generated macOS apps. Enable the native
//! `document-picker` plugin. Other hosts return `Error::Unavailable`.

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
use leptoskit_bridge::Error;
#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
use leptoskit_bridge::codec::Decoder;

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
use super::MAX_METADATA_BYTES;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
use super::{Document, Options};

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
const MAX_FILES: u32 = 32;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
const NEXT: u32 = 1;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
const READ: u32 = 2;
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
const SET_ACCEPTING: u32 = 3;

/// A file offered by a drag. Types can be missing or inferred from the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
	/// The file's display name. Treat it as untrusted text.
	pub name: String,
	/// The offered MIME type, when known. It does not validate content.
	pub mime_type: Option<String>,
}

/// A dropped regular file. Its handle expires at the next drop or guest close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedFile {
	/// The file name and media type.
	pub info: FileInfo,
	/// The file's size in bytes when dropped.
	pub size: u64,
	batch: u32,
	index: u32,
}

impl DroppedFile {
	/// Copies the content using the same result and size limit as the picker.
	/// Read multiple files in sequence. No host path or grant is returned.
	#[cfg(all(feature = "guest", target_arch = "wasm32"))]
	pub async fn read(&self, options: Options) -> Result<Document, Error> {
		if self.size > u64::from(options.max_bytes()) {
			return Err(Error::TooLarge);
		}

		let mut request = [0; 12];
		request[..4].copy_from_slice(&self.batch.to_le_bytes());
		request[4..8].copy_from_slice(&self.index.to_le_bytes());
		request[8..].copy_from_slice(&options.encode());
		Document::decode(call(READ, &request).await?, options)
	}
}

/// Changes in a window's file drag. Text and other non-file drags are ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
	/// Files entered the window, in the drag source's order.
	Entered(Vec<FileInfo>),
	/// The drag left or ended without a drop.
	Left,
	/// Regular files were released over the window.
	Dropped(Vec<DroppedFile>),
}

/// Waits for the next change. Keep one call outstanding per window.
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub async fn next() -> Result<Event, Error> {
	decode(&call(NEXT, &[]).await?)
}

/// Controls whether the window accepts a copy. Drag enter and leave still
/// arrive when disabled, so the app can explain when it cannot take a file.
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
pub async fn set_accepting(accepting: bool) -> Result<(), Error> {
	let response = call(SET_ACCEPTING, &u32::from(accepting).to_le_bytes()).await?;
	Decoder::new(&response).finish()
}

#[cfg(all(feature = "guest", target_arch = "wasm32"))]
async fn call(method: u32, request: &[u8]) -> Result<leptoskit_bridge::Bytes, Error> {
	let client = leptoskit_bridge::guest::Client::new(super::NAME)?;
	client
		.call(leptoskit_bridge::MethodId(method), request)?
		.await
}

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
fn decode(bytes: &[u8]) -> Result<Event, Error> {
	let mut input = Decoder::new(bytes);

	let event = match input.u32()? {
		0 => Event::Entered(read_files(&mut input, |input, _| read_info(input))?),
		1 => Event::Left,
		2 => {
			let batch = input.u32()?;
			Event::Dropped(read_files(&mut input, |input, index| {
				let info = read_info(input)?;
				let low = u64::from(input.u32()?);
				let high = u64::from(input.u32()?);

				Ok(DroppedFile {
					info,
					size: low | (high << 32),
					batch,
					index,
				})
			})?)
		}
		_ => return Err(Error::InvalidArgument),
	};

	input.finish()?;

	Ok(event)
}

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
fn read_files<T>(
	input: &mut Decoder<'_>,
	read: impl Fn(&mut Decoder<'_>, u32) -> Result<T, Error>,
) -> Result<Vec<T>, Error> {
	let count = input.u32()?;

	if count == 0 || count > MAX_FILES {
		return Err(Error::InvalidArgument);
	}

	(0..count).map(|index| read(input, index)).collect()
}

#[cfg(any(test, all(feature = "guest", target_arch = "wasm32")))]
fn read_info(input: &mut Decoder<'_>) -> Result<FileInfo, Error> {
	let name = input.string()?;
	let mime_type = input.string()?;

	if name.is_empty() || name.len() > MAX_METADATA_BYTES || mime_type.len() > MAX_METADATA_BYTES {
		return Err(Error::InvalidArgument);
	}

	Ok(FileInfo {
		name: name.to_owned(),
		mime_type: (!mime_type.is_empty()).then(|| mime_type.to_owned()),
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use leptoskit_bridge::codec::Encoder;

	#[test]
	fn drop_preserves_order_types_size_and_an_opaque_handle() {
		let mut event = Encoder::default();
		event.u32(2);
		event.u32(17);
		event.u32(2);

		for (name, mime, low, high) in [("trade.csv", "text/csv", 14, 0), ("unknown", "", 0, 1)] {
			event.bytes(name.as_bytes()).unwrap();
			event.bytes(mime.as_bytes()).unwrap();
			event.u32(low);

			event.u32(high);
		}

		let wire = event.finish();
		let Event::Dropped(files) = decode(&wire).unwrap() else {
			panic!("expected a drop");
		};
		assert_eq!(files[0].info.name, "trade.csv");
		assert_eq!(files[0].info.mime_type.as_deref(), Some("text/csv"));
		assert_eq!(files[0].size, 14);
		assert_eq!(files[1].info.mime_type, None);
		assert_eq!(files[1].size, 1 << 32);

		assert_eq!((files[1].batch, files[1].index), (17, 1));

		for end in 0..wire.len() {
			assert_eq!(decode(&wire[..end]), Err(Error::InvalidArgument));
		}
	}

	#[test]
	fn left_rejects_trailing_bytes_and_enter_bounds_the_list() {
		assert_eq!(decode(&1_u32.to_le_bytes()), Ok(Event::Left));
		assert_eq!(decode(&[1, 0, 0, 0, 0]), Err(Error::InvalidArgument));
		let mut enter = Encoder::default();
		enter.u32(0);
		enter.u32(MAX_FILES + 1);
		assert_eq!(decode(&enter.finish()), Err(Error::InvalidArgument));
	}
}
