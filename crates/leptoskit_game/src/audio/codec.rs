//! Pure-Rust MP3 and Ogg Vorbis decoding into mono `f32` [`AudioClip`]s via
//! `symphonia` (compiled only behind the opt-in `audio` feature).

use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::FormatReader;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::io::MediaSourceStreamOptions;
use symphonia::core::meta::MetadataOptions;

use super::AudioClip;
use super::AudioError;

/// Safety cap on decoded mono samples (~5.8 minutes at 48 kHz, ~64 MiB).
pub const MAX_DECODED_SAMPLES: usize = 16 * 1024 * 1024;
const OGG_MAGIC: &[u8; 4] = b"OggS";
const OGG_FLAG_EOS: u8 = 0x04;
const OGG_HEADER_BYTES: usize = 27;
const OGG_HEADER_TYPE_OFFSET: usize = 5;
const OGG_SEGMENT_COUNT_OFFSET: usize = 26;

const ID3V2_HEADER_BYTES: usize = 10;
const ID3V2_FOOTER_BYTES: usize = 10;
const ID3V2_FOOTER_FLAG: u8 = 0x10;
const ID3V2_SYNC_MASK: u8 = 0x7F;
const ID3V1_TAG_BYTES: usize = 128;
const ID3V1_MAGIC_LEN: usize = 3;

const MPEG_HEADER_BYTES: usize = 4;
const MPEG_SYNC_FIRST: u8 = 0xFF;
const MPEG_SYNC_SECOND_MASK: u8 = 0xE0;
const MPEG_VERSION_RESERVED: u8 = 1;
const MPEG_VERSION_1: u8 = 3;
const MPEG_LAYER_III: u8 = 1;
const MPEG_BITRATE_INVALID: usize = 15;
const MPEG_RATE_RESERVED: usize = 3;
const MPEG1_FRAME_COEFF: usize = 144_000;
const MPEG2_FRAME_COEFF: usize = 72_000;

/// Decodes MP3 bytes into a normalized mono `f32` [`AudioClip`].
pub fn decode_mp3(bytes: &[u8]) -> Result<AudioClip, AudioError> {
	if bytes.is_empty() {
		return Err(AudioError::EmptyInput);
	}

	validate_mp3_integrity(bytes)?;
	decode_with_hint(bytes, Some("mp3"))
}

/// Decodes Ogg Vorbis bytes into a normalized mono `f32` [`AudioClip`].
pub fn decode_ogg(bytes: &[u8]) -> Result<AudioClip, AudioError> {
	if bytes.is_empty() {
		return Err(AudioError::EmptyInput);
	}

	validate_ogg_pages(bytes)?;
	decode_with_hint(bytes, Some("ogg"))
}

/// Auto-probes and decodes MP3 or Ogg Vorbis bytes into a mono [`AudioClip`].
pub fn decode_auto(bytes: &[u8]) -> Result<AudioClip, AudioError> {
	if bytes.is_empty() {
		return Err(AudioError::EmptyInput);
	}

	if bytes.starts_with(OGG_MAGIC) {
		return decode_ogg(bytes);
	}

	decode_mp3(bytes)
}

/// Walks every Ogg page header to reject truncated or corrupted streams early,
/// including streams missing their end-of-stream page or trailing payload bytes.
fn validate_ogg_pages(bytes: &[u8]) -> Result<(), AudioError> {
	let mut pos = 0;
	let mut saw_eos = false;

	while pos < bytes.len() {
		if bytes.len() - pos < OGG_HEADER_BYTES {
			return Err(AudioError::Decode("truncated Ogg page header".to_owned()));
		}

		if &bytes[pos..pos + OGG_MAGIC.len()] != OGG_MAGIC {
			return Err(AudioError::UnsupportedFormat);
		}

		let header_type = bytes[pos + OGG_HEADER_TYPE_OFFSET];
		let page_segments = usize::from(bytes[pos + OGG_SEGMENT_COUNT_OFFSET]);
		let table_end = pos + OGG_HEADER_BYTES + page_segments;

		if table_end > bytes.len() {
			return Err(AudioError::Decode("truncated Ogg segment table".to_owned()));
		}

		let body_len: usize = bytes[pos + OGG_HEADER_BYTES..table_end]
			.iter()
			.map(|&seg| usize::from(seg))
			.sum();
		let page_end = table_end + body_len;

		if page_end > bytes.len() {
			return Err(AudioError::Decode("truncated Ogg page payload".to_owned()));
		}

		if header_type & OGG_FLAG_EOS != 0 {
			saw_eos = true;
		}

		pos = page_end;
	}

	if !saw_eos {
		return Err(AudioError::Decode(
			"Ogg stream missing end-of-stream page".to_owned(),
		));
	}

	Ok(())
}

/// Skips an optional `ID3v2` header and verifies that MPEG audio frames do not
/// end mid-frame (catching truncated MP3 buffers before symphonia ignores the
/// trailing partial frame).
fn validate_mp3_integrity(bytes: &[u8]) -> Result<(), AudioError> {
	let mut pos = skip_id3v2(bytes)?;
	let end = trim_id3v1_tail(bytes, pos);
	let mut valid_frames = 0_usize;

	while pos < end {
		let Some(frame_len) = parse_mpeg_frame_len(&bytes[pos..end]) else {
			if valid_frames == 0 {
				return Err(AudioError::UnsupportedFormat);
			}

			return Err(AudioError::Decode(
				"corrupt or misaligned MP3 frame header".to_owned(),
			));
		};

		if pos + frame_len > end {
			return Err(AudioError::Decode("truncated MP3 audio frame".to_owned()));
		}

		pos += frame_len;
		valid_frames += 1;
	}

	if valid_frames == 0 {
		return Err(AudioError::UnsupportedFormat);
	}

	Ok(())
}

fn skip_id3v2(bytes: &[u8]) -> Result<usize, AudioError> {
	if bytes.len() < ID3V2_HEADER_BYTES || &bytes[0..3] != b"ID3" {
		return Ok(0);
	}

	let size = (usize::from(bytes[6] & ID3V2_SYNC_MASK) << 21)
		| (usize::from(bytes[7] & ID3V2_SYNC_MASK) << 14)
		| (usize::from(bytes[8] & ID3V2_SYNC_MASK) << 7)
		| usize::from(bytes[9] & ID3V2_SYNC_MASK);
	let footer = if bytes[5] & ID3V2_FOOTER_FLAG != 0 {
		ID3V2_FOOTER_BYTES
	} else {
		0
	};
	let total = ID3V2_HEADER_BYTES + size + footer;

	if total > bytes.len() {
		return Err(AudioError::Decode("truncated ID3v2 tag".to_owned()));
	}

	Ok(total)
}

fn trim_id3v1_tail(bytes: &[u8], start: usize) -> usize {
	let Some(tail_start) = bytes.len().checked_sub(ID3V1_TAG_BYTES) else {
		return bytes.len();
	};

	if tail_start >= start && &bytes[tail_start..tail_start + ID3V1_MAGIC_LEN] == b"TAG" {
		tail_start
	} else {
		bytes.len()
	}
}

/// Parses an MPEG-1/2/2.5 Layer III frame header and returns its exact byte
/// length, or `None` if the bytes do not form a valid Layer III frame header.
fn parse_mpeg_frame_len(slice: &[u8]) -> Option<usize> {
	if slice.len() < MPEG_HEADER_BYTES
		|| slice[0] != MPEG_SYNC_FIRST
		|| (slice[1] & MPEG_SYNC_SECOND_MASK) != MPEG_SYNC_SECOND_MASK
	{
		return None;
	}

	let version_bits = (slice[1] >> 3) & 0x03;
	let layer_bits = (slice[1] >> 1) & 0x03;
	let bitrate_idx = usize::from((slice[2] >> 4) & 0x0F);
	let rate_idx = usize::from((slice[2] >> 2) & 0x03);
	let padding = usize::from((slice[2] >> 1) & 0x01);

	let is_invalid = version_bits == MPEG_VERSION_RESERVED
		|| layer_bits != MPEG_LAYER_III
		|| bitrate_idx == 0
		|| bitrate_idx == MPEG_BITRATE_INVALID
		|| rate_idx == MPEG_RATE_RESERVED;

	if is_invalid {
		return None;
	}

	let bitrate_kbps = mpeg_layer3_bitrate_kbps(version_bits, bitrate_idx)?;
	let sample_rate = mpeg_sample_rate(version_bits, rate_idx)?;
	let coefficient = if version_bits == MPEG_VERSION_1 {
		MPEG1_FRAME_COEFF
	} else {
		MPEG2_FRAME_COEFF
	};

	Some(coefficient * bitrate_kbps / sample_rate + padding)
}

const fn mpeg_layer3_bitrate_kbps(version_bits: u8, idx: usize) -> Option<usize> {
	const MPEG1_L3: [usize; 16] = [
		0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
	];
	const MPEG2_L3: [usize; 16] = [
		0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
	];
	let rate = if version_bits == MPEG_VERSION_1 {
		MPEG1_L3[idx]
	} else {
		MPEG2_L3[idx]
	};

	if rate == 0 { None } else { Some(rate) }
}

const fn mpeg_sample_rate(version_bits: u8, idx: usize) -> Option<usize> {
	const RATES: [[usize; 3]; 4] = [
		[11_025, 12_000, 8_000],
		[0, 0, 0],
		[22_050, 24_000, 16_000],
		[44_100, 48_000, 32_000],
	];
	let rate = RATES[version_bits as usize][idx];

	if rate == 0 { None } else { Some(rate) }
}

fn decode_with_hint(bytes: &[u8], extension: Option<&str>) -> Result<AudioClip, AudioError> {
	let source = Cursor::new(bytes.to_vec());
	let stream = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
	let mut hint = Hint::new();

	if let Some(ext) = extension {
		hint.with_extension(ext);
	}

	let reader = symphonia::default::get_probe()
		.probe(
			&hint,
			stream,
			FormatOptions::default(),
			MetadataOptions::default(),
		)
		.map_err(map_symphonia_error)?;

	let track = reader
		.default_track(TrackType::Audio)
		.ok_or(AudioError::NoAudioTrack)?;
	let track_id = track.id;
	let Some(CodecParameters::Audio(params)) = &track.codec_params else {
		return Err(AudioError::NoAudioTrack);
	};
	let sample_rate = params.sample_rate.ok_or(AudioError::InvalidSampleRate)?;

	if sample_rate == 0 {
		return Err(AudioError::InvalidSampleRate);
	}

	let codec = symphonia::default::get_codecs()
		.make_audio_decoder(params, &AudioDecoderOptions::default())
		.map_err(map_symphonia_error)?;
	let expected_frames = track
		.num_frames
		.map_or(0, |frames| (frames as usize).min(MAX_DECODED_SAMPLES));
	let samples = decode_packets(reader, codec, track_id, expected_frames)?;

	if samples.is_empty() {
		return Err(AudioError::Decode(
			"audio stream decoded zero samples".to_owned(),
		));
	}

	Ok(AudioClip::new(sample_rate, samples))
}

fn decode_packets(
	mut reader: Box<dyn FormatReader>,
	mut codec: Box<dyn AudioDecoder>,
	track_id: u32,
	expected_frames: usize,
) -> Result<Vec<f32>, AudioError> {
	let mut mono = Vec::with_capacity(expected_frames);
	let mut scratch = Vec::<f32>::new();

	while let Some(packet) = reader.next_packet().map_err(map_symphonia_error)? {
		if packet.track_id != track_id {
			continue;
		}

		let decoded = codec.decode(&packet).map_err(map_symphonia_error)?;
		let channels = decoded.spec().channels().count();

		if channels == 0 {
			return Err(AudioError::Decode(
				"decoded packet has zero channels".to_owned(),
			));
		}

		decoded.copy_to_vec_interleaved(&mut scratch);
		downmix_to_mono(&scratch, channels, &mut mono)?;
	}

	Ok(mono)
}

/// Downmixes interleaved multi-channel PCM into normalized finite mono `f32`
/// samples (`(L + R) / 2` for stereo, arithmetic mean for N channels).
fn downmix_to_mono(
	interleaved: &[f32],
	channels: usize,
	out: &mut Vec<f32>,
) -> Result<(), AudioError> {
	let frames = interleaved.len() / channels;

	if out.len().saturating_add(frames) > MAX_DECODED_SAMPLES {
		return Err(AudioError::TooLarge {
			max_samples: MAX_DECODED_SAMPLES,
		});
	}

	let inv_channels = 1.0 / channels as f32;
	out.reserve(frames);

	for frame in interleaved.chunks_exact(channels) {
		let mut sum = 0.0_f32;

		for &sample in frame {
			if !sample.is_finite() {
				return Err(AudioError::Decode(
					"decoded PCM contained non-finite sample".to_owned(),
				));
			}

			sum += sample;
		}

		out.push((sum * inv_channels).clamp(-1.0, 1.0));
	}

	Ok(())
}

fn map_symphonia_error(error: SymphoniaError) -> AudioError {
	match error {
		SymphoniaError::Unsupported(_) => AudioError::UnsupportedFormat,
		other => AudioError::Decode(other.to_string()),
	}
}
