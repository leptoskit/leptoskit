//! Adversarial security, fuzzing, truncation, bit-flip, and resource-limit tests.

use leptoskit_wire::Error;
use leptoskit_wire::Limits;
use leptoskit_wire::MAGIC;
use leptoskit_wire::Options;
use leptoskit_wire::VERSION;
use leptoskit_wire::decode_frame;
use leptoskit_wire::from_bytes_with;
use leptoskit_wire::to_bytes_with;
#[cfg(feature = "json")]
use leptoskit_wire::to_json_value_with;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Sample {
	id: u64,
	name: String,
	score: f64,
	active: bool,
	note: Option<String>,
}

fn sample_payload() -> Vec<Sample> {
	(0..20u64)
		.map(|i| Sample {
			id: 1000 + i,
			name: format!("https://example.com/items/{i:04}"),
			score: 99.5 + (i as f64) * 0.25,
			active: i % 3 == 0,
			note: if i % 4 == 0 { Some("ok".into()) } else { None },
		})
		.collect()
}

fn all_modes() -> Vec<Options> {
	#[cfg(feature = "deflate")]
	{
		vec![Options::fast(), Options::lz4(), Options::compact()]
	}
	#[cfg(not(feature = "deflate"))]
	{
		vec![Options::fast(), Options::lz4()]
	}
}

#[test]
fn every_truncated_prefix_is_rejected_without_panic() {
	let data = sample_payload();

	for opts in all_modes() {
		let frame = to_bytes_with(&data, opts).unwrap();

		for cut in 0..frame.len() {
			let res = from_bytes_with::<Vec<Sample>>(&frame[..cut], None, &Limits::rpc(), false);
			assert!(
				res.is_err(),
				"truncated frame at {cut}/{} unexpectedly succeeded",
				frame.len()
			);
		}
	}
}

#[test]
fn trailing_garbage_is_rejected() {
	let mut frame = to_bytes_with(&sample_payload(), Options::fast()).unwrap();
	frame.push(0x00);
	let err = from_bytes_with::<Vec<Sample>>(&frame, None, &Limits::rpc(), false).unwrap_err();
	assert!(matches!(err, Error::TrailingBytes(1)));
}

#[test]
fn single_bit_flips_never_panic_or_oom() {
	let limits = Limits::rpc();

	for opts in all_modes() {
		let frame = to_bytes_with(&sample_payload(), opts).unwrap();
		// Flip every bit in header + every 3rd byte in body.
		for byte_idx in 0..frame.len() {
			if byte_idx > 40 && byte_idx % 3 != 0 {
				continue;
			}

			for bit in 0..8 {
				let mut mutated = frame.clone();

				mutated[byte_idx] ^= 1u8 << bit;
				let _ = from_bytes_with::<Vec<Sample>>(&mutated, None, &limits, false);
				let _ = decode_frame(&mutated, None, &limits);
				#[cfg(feature = "json")]
				let _ = to_json_value_with(&mutated, None, &limits);
			}
		}
	}
}

#[test]
fn rejects_allocation_and_decompression_bombs() {
	let limits = Limits {
		max_uncompressed_bytes: 1024,
		max_elements: 100,
		max_string_bytes: 256,
		max_depth: 8,
		..Limits::rpc()
	};

	// 1. LZ4 bomb claiming 1 GiB uncompressed in a 10-byte packet.
	let lz4_bomb = [
		MAGIC,
		VERSION | 0x04 | 0x08, // self-describing + LZ4
		0x80,
		0x80,
		0x80,
		0x80,
		0x04, // uvarint(1 << 30)
		0x00,
	];
	assert!(matches!(
		decode_frame(&lz4_bomb, None, &limits),
		Err(Error::LimitExceeded {
			limit: "max_uncompressed_bytes",
			..
		})
	));

	// 2. Deflate bomb claiming 1 GiB uncompressed.
	let deflate_bomb = [
		MAGIC,
		VERSION | 0x04 | 0x10,
		0x80,
		0x80,
		0x80,
		0x80,
		0x04,
		0x00,
	];
	assert!(matches!(
		decode_frame(&deflate_bomb, None, &limits),
		Err(Error::LimitExceeded {
			limit: "max_uncompressed_bytes",
			..
		})
	));

	// 3. Schema table claiming 5000 types.
	let schema_bomb = [MAGIC, VERSION | 0x04, 0x88, 0x27]; // 5000
	assert!(matches!(
		decode_frame(&schema_bomb, None, &limits),
		Err(Error::LimitExceeded {
			limit: "max_schema_types",
			..
		})
	));

	// 4. Deep recursion bomb in DynValue (Seq inside Seq x 20 > max_depth 8).
	let mut deep = vec![MAGIC, VERSION | 0x04, 0x00, 17]; // empty table, root = Dyn(17)

	for _ in 0..20 {
		deep.push(0x09); // Dyn::Seq
		deep.push(0x01); // len = 1
	}

	deep.push(0x00); // Dyn::Null
	assert!(matches!(
		decode_frame(&deep, None, &limits),
		Err(Error::LimitExceeded {
			limit: "max_depth",
			..
		})
	));
}

#[test]
fn rejects_invalid_header_bool_utf8_and_rle_overflow() {
	let limits = Limits::rpc();
	assert!(matches!(
		decode_frame(&[0x00, VERSION], None, &limits),
		Err(Error::InvalidMagic(0x00))
	));
	assert!(matches!(
		decode_frame(&[MAGIC, 0x02], None, &limits),
		Err(Error::UnsupportedVersion(2))
	));
	assert!(matches!(
		decode_frame(&[MAGIC, VERSION | 0x80], None, &limits),
		Err(Error::UnsupportedVersion(_))
	));
	// Root = Bool(1), value = 2 (invalid bool).
	assert!(matches!(
		decode_frame(&[MAGIC, VERSION | 0x04, 0x00, 1, 2], None, &limits),
		Err(Error::InvalidBool(2))
	));
	// Root = Str(15), invalid UTF-8 bytes [0xFF, 0xFE].
	assert!(matches!(
		decode_frame(
			&[MAGIC, VERSION | 0x04, 0x00, 15, 2, 0xFF, 0xFE],
			None,
			&limits
		),
		Err(Error::InvalidUtf8)
	));
	// RLE bool column claiming run length = 999999 on a 4-element Vec<bool>.
	let rle_bomb = [
		MAGIC,
		VERSION | 0x04,
		0x01,         // 1 compound type (id 18)
		0x13,         // Seq
		0x01,         // elem = Bool
		18,           // root = 18
		(4 << 1) | 1, // len=4, columnar=1
		3,            // bool_codec::RLE
		4,            // byte_len = 4
		1,            // first_bit = true
		0xBF,
		0x84,
		0x3D, // uvarint(999999) > 4
	];
	assert!(matches!(
		decode_frame(&rle_bomb, None, &limits),
		Err(Error::InvalidRleLength)
	));
}
