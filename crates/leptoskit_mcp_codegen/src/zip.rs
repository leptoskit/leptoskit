//! Deterministic pure-Rust ZIP writer for `.mcpb` Desktop Extension bundles.
//!
//! Uses a fixed DOS timestamp (`1980-01-01 00:00:00`) and sorted paths so
//! generated `.mcpb` archives are bit-for-bit reproducible across machines and
//! CI drift checks (`leptoskit mcp plugin generate --check`).

use std::collections::BTreeMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use crate::types::CodegenError;

const LOCAL_FILE_HEADER_SIG: u32 = 0x0403_4b50;
const CENTRAL_DIR_HEADER_SIG: u32 = 0x0201_4b50;
const END_OF_CENTRAL_DIR_SIG: u32 = 0x0605_4b50;

const VERSION_NEEDED_DEFLATE: u16 = 20;
const VERSION_MADE_BY_UNIX: u16 = (3 << 8) | 0x0014;
const METHOD_DEFLATE: u16 = 8;
/// UTF-8 filename encoding flag (bit 11).
const FLAG_UTF8: u16 = 1 << 11;
/// Fixed DOS time `00:00:00`.
const FIXED_DOS_TIME: u16 = 0x0000;
/// Fixed DOS date `1980-01-01`.
const FIXED_DOS_DATE: u16 = 0x0021;
/// Regular file permissions `0644` in upper 16 bits of external attributes.
const UNIX_FILE_ATTRS: u32 = 0o100_644 << 16;

struct CentralRecord {
	name: Vec<u8>,
	crc32: u32,
	compressed_size: u32,
	uncompressed_size: u32,
	local_header_offset: u32,
}

/// Builds a deterministic ZIP archive from sorted `(path, bytes)` entries.
///
/// # Errors
///
/// Returns [`CodegenError::Zip`] if deflate compression fails or archive sizes
/// exceed the 32-bit ZIP limit.
pub fn build_deterministic_zip(
	entries: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, CodegenError> {
	let mut archive = Vec::new();
	let mut central_records = Vec::with_capacity(entries.len());

	for (name, data) in entries {
		let record = write_local_entry(&mut archive, name, data)?;
		central_records.push(record);
	}

	let central_dir_offset = u32::try_from(archive.len())
		.map_err(|_| CodegenError::Zip("archive exceeds 4 GiB ZIP limit".to_owned()))?;

	for record in &central_records {
		write_central_header(&mut archive, record);
	}

	let central_dir_size = u32::try_from(archive.len() - central_dir_offset as usize)
		.map_err(|_| CodegenError::Zip("central directory exceeds 4 GiB ZIP limit".to_owned()))?;
	let entry_count = u16::try_from(central_records.len())
		.map_err(|_| CodegenError::Zip("too many entries for ZIP format".to_owned()))?;

	write_eocd(
		&mut archive,
		entry_count,
		central_dir_size,
		central_dir_offset,
	);
	Ok(archive)
}

fn write_local_entry(
	archive: &mut Vec<u8>,
	name: &str,
	data: &[u8],
) -> Result<CentralRecord, CodegenError> {
	let name_bytes = name.as_bytes();
	let name_len = u16::try_from(name_bytes.len())
		.map_err(|_| CodegenError::Zip(format!("entry path too long: `{name}`")))?;
	let crc = crc32fast::hash(data);
	let uncompressed_size = u32::try_from(data.len())
		.map_err(|_| CodegenError::Zip(format!("entry `{name}` exceeds 4 GiB")))?;

	let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
	encoder
		.write_all(data)
		.map_err(|err| CodegenError::Zip(err.to_string()))?;
	let compressed = encoder
		.finish()
		.map_err(|err| CodegenError::Zip(err.to_string()))?;
	let compressed_size = u32::try_from(compressed.len())
		.map_err(|_| CodegenError::Zip(format!("compressed entry `{name}` exceeds 4 GiB")))?;

	let local_header_offset = u32::try_from(archive.len())
		.map_err(|_| CodegenError::Zip("archive exceeds 4 GiB ZIP limit".to_owned()))?;

	push_u32(archive, LOCAL_FILE_HEADER_SIG);
	push_u16(archive, VERSION_NEEDED_DEFLATE);
	push_u16(archive, FLAG_UTF8);
	push_u16(archive, METHOD_DEFLATE);
	push_u16(archive, FIXED_DOS_TIME);
	push_u16(archive, FIXED_DOS_DATE);
	push_u32(archive, crc);
	push_u32(archive, compressed_size);
	push_u32(archive, uncompressed_size);
	push_u16(archive, name_len);
	push_u16(archive, 0); // extra field length
	archive.extend_from_slice(name_bytes);
	archive.extend_from_slice(&compressed);

	Ok(CentralRecord {
		name: name_bytes.to_vec(),
		crc32: crc,
		compressed_size,
		uncompressed_size,
		local_header_offset,
	})
}

fn write_central_header(archive: &mut Vec<u8>, record: &CentralRecord) {
	let name_len = u16::try_from(record.name.len()).unwrap_or(u16::MAX);
	push_u32(archive, CENTRAL_DIR_HEADER_SIG);
	push_u16(archive, VERSION_MADE_BY_UNIX);
	push_u16(archive, VERSION_NEEDED_DEFLATE);
	push_u16(archive, FLAG_UTF8);
	push_u16(archive, METHOD_DEFLATE);
	push_u16(archive, FIXED_DOS_TIME);
	push_u16(archive, FIXED_DOS_DATE);
	push_u32(archive, record.crc32);
	push_u32(archive, record.compressed_size);
	push_u32(archive, record.uncompressed_size);
	push_u16(archive, name_len);
	push_u16(archive, 0); // extra length
	push_u16(archive, 0); // comment length
	push_u16(archive, 0); // disk number start
	push_u16(archive, 0); // internal file attrs
	push_u32(archive, UNIX_FILE_ATTRS);
	push_u32(archive, record.local_header_offset);
	archive.extend_from_slice(&record.name);
}

fn write_eocd(
	archive: &mut Vec<u8>,
	entry_count: u16,
	central_dir_size: u32,
	central_dir_offset: u32,
) {
	push_u32(archive, END_OF_CENTRAL_DIR_SIG);
	push_u16(archive, 0); // disk number
	push_u16(archive, 0); // central dir disk
	push_u16(archive, entry_count);
	push_u16(archive, entry_count);
	push_u32(archive, central_dir_size);
	push_u32(archive, central_dir_offset);
	push_u16(archive, 0); // comment length
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
	out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
	out.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
	use std::io::Read;

	use flate2::read::DeflateDecoder;

	use super::*;

	#[test]
	fn deterministic_zip_is_reproducible_and_valid() {
		let mut entries = BTreeMap::new();
		entries.insert("manifest.json".to_owned(), br#"{"name":"demo"}"#.to_vec());
		entries.insert("README.md".to_owned(), b"# Demo\n".to_vec());

		let bytes_a = build_deterministic_zip(&entries).unwrap();
		let bytes_b = build_deterministic_zip(&entries).unwrap();
		assert_eq!(
			bytes_a, bytes_b,
			"ZIP output must be bit-for-bit deterministic"
		);

		// Verify first local header signature, name, CRC, and deflated payload.
		assert_eq!(&bytes_a[0..4], &LOCAL_FILE_HEADER_SIG.to_le_bytes());
		let crc = u32::from_le_bytes(bytes_a[14..18].try_into().unwrap());
		let comp_len = u32::from_le_bytes(bytes_a[18..22].try_into().unwrap()) as usize;
		let name_len = u16::from_le_bytes(bytes_a[26..28].try_into().unwrap()) as usize;
		let name = std::str::from_utf8(&bytes_a[30..30 + name_len]).unwrap();
		assert_eq!(name, "README.md");
		let compressed = &bytes_a[30 + name_len..30 + name_len + comp_len];
		let mut inflated = Vec::new();

		DeflateDecoder::new(compressed)
			.read_to_end(&mut inflated)
			.unwrap();
		assert_eq!(inflated, b"# Demo\n");
		assert_eq!(crc32fast::hash(&inflated), crc);
	}
}
