//! Text sizes shared by every label on a surface.

use std::collections::HashMap;
use std::hash::Hash;
use std::hash::Hasher;

use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::Size;

use crate::hash::FastHash;
use crate::hash::FastHasher;
use crate::props::TextStyle;

/// Sizes the platform measured, by the text, its style, and the width it
/// was set in, so a label showing text another label already measured is
/// not measured again: a ticker that shifts its numbers along a row of
/// tiles, a list scrolled back to rows it showed before, or the same
/// button title on every row.
///
/// A measurement is a call into the platform's text layout, which costs
/// far more than a lookup. Measurers are pure, so a size stays right until
/// the measurer is replaced ([`Self::clear`]). The newest
/// [`Self::GENERATION`] sizes are kept, and the generation before them
/// while it is still read. Each generation keeps its texts in one string
/// and its table's room when it is emptied, so once both have grown,
/// keeping a size allocates nothing.
#[derive(Default)]
pub(super) struct TextSizes {
	current: Generation,
	previous: Generation,
}

/// Where a size that was not kept goes, from [`TextSizes::get`].
#[derive(Clone, Copy)]
pub(super) struct Slot(u64);

#[derive(Default)]
struct Generation {
	sizes: HashMap<u64, Entry, FastHash>,
	/// Every text in `sizes`, one after another.
	texts: String,
}

/// What a size was measured for, and the size.
#[derive(Clone, Copy)]
struct Entry {
	/// Where the text lies in its generation's `texts`.
	text: (u32, u32),
	request: Request,
	size: Size<f32>,
}

/// Everything but the text that decides a measured size.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Request {
	pub(super) style: TextStyle,
	pub(super) width: AvailableSpace,
	/// Whether the text is a button title, measured with its chrome.
	pub(super) button: bool,
	/// Whether the widget draws native chrome around the text.
	pub(super) native_chrome: bool,
}

impl TextSizes {
	/// Sizes in one generation.
	const GENERATION: usize = 512;
	/// Bytes of text in one generation, which bounds it when one text is
	/// measured under many requests.
	const GENERATION_BYTES: usize = 64 * 1024;

	/// The size measured for `text` under `request`, or, when none is
	/// kept, where to [`insert`](Self::insert) the size once it is measured.
	#[inline]
	pub(super) fn get(&mut self, text: &str, request: Request) -> Result<Size<f32>, Slot> {
		let key = key(text, request);

		if let Some(size) = self.current.get(key, text, request) {
			return Ok(size);
		}

		// Read again, so it is kept with the newest.
		let Some(size) = self.previous.get(key, text, request) else {
			return Err(Slot(key));
		};
		self.insert(Slot(key), text, request, size);
		Ok(size)
	}

	/// Forgets every size, for a new measurer.
	pub(super) fn clear(&mut self) {
		self.current.clear();
		self.previous.clear();
	}

	/// Keeps the size measured for `text` under `request`, where a lookup
	/// of them found none.
	pub(super) fn insert(&mut self, slot: Slot, text: &str, request: Request, size: Size<f32>) {
		if self.current.sizes.capacity() == 0 {
			self.current.sizes.reserve(Self::GENERATION);
		} else if self.current.sizes.len() >= Self::GENERATION
			|| self.current.texts.len() >= Self::GENERATION_BYTES
		{
			std::mem::swap(&mut self.current, &mut self.previous);
			self.current.clear();
		}

		// A text too long to place is measured again next time.
		let (Ok(start), Ok(len)) = (
			u32::try_from(self.current.texts.len()),
			u32::try_from(text.len()),
		) else {
			return;
		};

		self.current.texts.push_str(text);
		self.current.sizes.insert(
			slot.0,
			Entry {
				text: (start, len),
				request,
				size,
			},
		);
	}
}

impl Generation {
	#[inline]
	fn get(&self, key: u64, text: &str, request: Request) -> Option<Size<f32>> {
		let entry = self.sizes.get(&key)?;
		let (start, len) = (entry.text.0 as usize, entry.text.1 as usize);

		(entry.request == request && self.texts.get(start..start + len) == Some(text))
			.then_some(entry.size)
	}

	fn clear(&mut self) {
		self.sizes.clear();
		self.texts.clear();
	}
}

/// Hashes what a lookup compares, cheaply: the text and the font size and
/// width, which tell most requests apart. A collision costs a measurement.
fn key(text: &str, request: Request) -> u64 {
	let mut hasher = FastHasher::default();
	hasher.write(text.as_bytes());
	hasher.write_u32(request.style.font_size.to_bits());

	match request.width {
		AvailableSpace::Definite(width) => hasher.write_u32(width.to_bits()),
		AvailableSpace::MinContent => hasher.write_u8(1),
		AvailableSpace::MaxContent => hasher.write_u8(2),
	}

	std::mem::discriminant(&request.style.font_weight).hash(&mut hasher);
	hasher.finish()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::props::FontWeight;

	fn request(width: f32) -> Request {
		Request {
			style: TextStyle::new(14.0, FontWeight::Regular),
			width: AvailableSpace::Definite(width),
			button: false,
			native_chrome: false,
		}
	}

	fn keep(sizes: &mut TextSizes, text: &str, request: Request, size: Size<f32>) {
		if let Err(slot) = sizes.get(text, request) {
			sizes.insert(slot, text, request, size);
		}
	}

	fn kept(sizes: &mut TextSizes, text: &str, request: Request) -> Option<Size<f32>> {
		sizes.get(text, request).ok()
	}

	#[test]
	fn a_size_is_kept_for_the_same_text_style_and_width() {
		let mut sizes = TextSizes::default();
		keep(&mut sizes, "12", request(100.0), Size::new(16.0, 20.0));

		assert_eq!(
			kept(&mut sizes, "12", request(100.0)),
			Some(Size::new(16.0, 20.0))
		);
		assert_eq!(kept(&mut sizes, "12", request(90.0)), None);
		assert_eq!(kept(&mut sizes, "13", request(100.0)), None);

		let bold = Request {
			style: TextStyle::new(14.0, FontWeight::Bold),
			..request(100.0)
		};
		assert_eq!(kept(&mut sizes, "12", bold), None);

		let button = Request {
			button: true,
			..request(100.0)
		};
		assert_eq!(kept(&mut sizes, "12", button), None);
	}

	#[test]
	fn the_last_two_generations_are_kept() {
		let mut sizes = TextSizes::default();
		let total = TextSizes::GENERATION * 2;

		for index in 0..total {
			keep(
				&mut sizes,
				&index.to_string(),
				request(100.0),
				Size::new(index as f32, 0.0),
			);
		}

		assert_eq!(
			kept(&mut sizes, "0", request(100.0)),
			Some(Size::new(0.0, 0.0))
		);
		keep(&mut sizes, "new", request(100.0), Size::new(1.0, 1.0));
		assert_eq!(
			kept(&mut sizes, &(total - 1).to_string(), request(100.0)),
			Some(Size::new((total - 1) as f32, 0.0))
		);

		sizes.clear();
		assert_eq!(kept(&mut sizes, "new", request(100.0)), None);
	}
}
