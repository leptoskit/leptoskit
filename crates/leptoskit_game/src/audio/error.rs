//! Structured errors returned by audio decoding and live output backends.

/// Failure while decoding an audio clip or opening a live audio output device.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AudioError {
	/// Input slice was empty.
	#[error("audio input is empty")]
	EmptyInput,
	/// Bytes did not match a supported container or codec (MP3 or Ogg Vorbis).
	#[error("unsupported or unrecognized audio format")]
	UnsupportedFormat,
	/// Container or codec reported malformed, corrupt, or truncated data.
	#[error("audio decode failed: {0}")]
	Decode(String),
	/// Container held no decodable audio track.
	#[error("audio stream has no audio track")]
	NoAudioTrack,
	/// Track header reported an invalid or missing sample rate.
	#[error("audio stream has an invalid sample rate")]
	InvalidSampleRate,
	/// Decoded clip exceeded the safety ceiling on in-memory mono samples.
	#[error("decoded audio exceeds maximum of {max_samples} mono samples")]
	TooLarge {
		/// Maximum allowed mono sample count.
		max_samples: usize,
	},
	/// System reported no audio output device (for example in headless CI).
	#[error("no audio output device available")]
	NoOutputDevice,
	/// Native audio device stream failed to build or start.
	#[error("audio output stream failed: {0}")]
	OutputStream(String),
	/// Browser Web Audio API call failed.
	#[error("web audio failed: {0}")]
	WebAudio(String),
}
