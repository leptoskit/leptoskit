//! What tells a picture that a query drew from every other file. It is a text chunk in the
//! PNG, which viewers skip, and it holds the SHA-256 of where the picture belongs and of
//! everything else in the file. It is written with the picture, so no crash can part them.
//!
//! A picture that somebody edits, renames or copies to another folder no longer matches
//! its stamp, and is theirs from then on.
use crate::digest;

const KEYWORD: &[u8] = b"leptoskit-model";
/// The signature and the header chunk, which every PNG starts with.
const HEAD: usize = 33;
/// A length, a kind, the keyword with the zero that ends it, a digest and a checksum.
const CHUNK: usize = 4 + 4 + KEYWORD.len() + 1 + digest::CHARS + 4;

/// The CRC-32 that ends every chunk, of its kind and its data.
fn checksum(bytes: &[u8]) -> u32 {
	!bytes.iter().fold(u32::MAX, |sum, &byte| {
		(0..8).fold(sum ^ u32::from(byte), |sum, _| {
			(sum >> 1) ^ (0xedb8_8320 * (sum & 1))
		})
	})
}

/// The same picture, stamped for the place that it belongs in.
pub fn stamped(png: &[u8], place: &str) -> Vec<u8> {
	let (head, rest) = png.split_at(HEAD.min(png.len()));
	let digest = digest::sha256(&[place.as_bytes(), b"\n", png].concat());
	let data = [KEYWORD, b"\0", digest.as_bytes()].concat();
	let chunk = [b"tEXt", data.as_slice()].concat();
	[
		head,
		&(data.len() as u32).to_be_bytes(),
		&chunk,
		&checksum(&chunk).to_be_bytes(),
		rest,
	]
	.concat()
}

/// Whether a file is, to the byte, what `stamped` made for that place.
pub fn is_stamped(file: &[u8], place: &str) -> bool {
	let Some((head, rest)) = file.split_at_checked(HEAD) else {
		return false;
	};
	rest.split_at_checked(CHUNK)
		.is_some_and(|(_, rest)| stamped(&[head, rest].concat(), place) == file)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{failure::Result, studio::Frame};

	fn picture() -> Result<Vec<u8>> {
		let frame = Frame {
			width: 3,
			height: 2,
			rgba: (0..24).collect(),
		};
		frame.png()
	}

	#[test]
	fn a_stamped_picture_is_the_same_picture() -> anyhow::Result<()> {
		// The checksum of the chunk that ends every PNG, as its specification prints it.
		assert_eq!(checksum(b"IEND"), 0xae42_6082);
		let file = stamped(&picture()?, "a/b.png");
		let mut reader = png::Decoder::new(std::io::Cursor::new(&file)).read_info()?;
		let mut rgba = vec![0; reader.output_buffer_size()];
		reader.next_frame(&mut rgba)?;
		assert_eq!(rgba, (0..24).collect::<Vec<u8>>());
		let text = &reader.info().uncompressed_latin1_text;
		assert_eq!(text.len(), 1);
		assert_eq!(text[0].keyword.as_bytes(), KEYWORD);
		assert!(digest::is_hex(&text[0].text, digest::CHARS));
		Ok(())
	}

	// Whatever somebody does to a file makes it theirs.
	#[test]
	fn a_stamp_holds_for_every_byte_and_one_place() -> anyhow::Result<()> {
		let bare = picture()?;
		let file = stamped(&bare, "a/b.png");
		assert!(is_stamped(&file, "a/b.png"));
		assert!(!is_stamped(&file, "a/c.png"), "renamed");
		assert!(!is_stamped(&file, "c/b.png"), "in another folder");
		assert!(!is_stamped(&bare, "a/b.png"), "never stamped");

		for at in 0..file.len() {
			let mut changed = file.clone();
			changed[at] ^= 1;
			assert!(!is_stamped(&changed, "a/b.png"), "byte {at} changed");
			assert!(!is_stamped(&file[..at], "a/b.png"), "cut at byte {at}");
		}

		assert!(!is_stamped(&[&file[..], b"\n"].concat(), "a/b.png"));
		Ok(())
	}
}
