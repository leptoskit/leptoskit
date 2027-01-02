//! Pure-Rust spatial audio listener, emitter source, panning/ITD/ILD/Doppler
//! math, heard-position tracking, and click-free per-source pause fading.

use glam::Vec3;

use super::AudioClip;
use super::AudioClipId;
use super::PAUSE_FADE_SECS;
use super::SPEED_OF_SOUND;

const MIN_PITCH_RATIO: f32 = 0.1;
const MAX_PITCH_RATIO: f32 = 4.0;
const MIN_REF_DISTANCE: f32 = 0.05;
const MIN_DIRECTION_LEN: f32 = 1.0e-5;
const ILD_SHADOW_DEPTH: f32 = 0.25;
const ILD_QUARTER_TURN: f32 = 0.25;
const HEAD_DIAMETER_METERS: f32 = 0.215;
const MIN_DOPPLER_SPEED: f32 = 50.0;
const MAX_DOPPLER_SPEED_MULT: f32 = 2.0;
const MIN_DOPPLER_RATIO: f32 = 0.5;
const MAX_DOPPLER_RATIO: f32 = 2.0;

/// Active 3D audio listener (typically attached to the player camera entity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioListener {
	/// World-space position in meters.
	pub position: Vec3,
	/// Unit forward look direction (`-Z` default).
	pub forward: Vec3,
	/// Unit up direction (`+Y` default).
	pub up: Vec3,
	/// World-space velocity (m/s) for Doppler calculations.
	pub velocity: Vec3,
}

impl Default for AudioListener {
	fn default() -> Self {
		Self {
			position: Vec3::ZERO,
			forward: Vec3::NEG_Z,
			up: Vec3::Y,
			velocity: Vec3::ZERO,
		}
	}
}

/// Internal playback phase of a [`SpatialAudioSource`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourcePhase {
	Active,
	Paused,
	DrainingTail(u32),
	PausedTail(u32),
}

/// Spatialized or 2D audio emitter component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialAudioSource {
	/// Clip stored in [`super::AudioMixer`].
	pub clip: AudioClipId,
	/// World-space position (synced automatically from `GlobalTransform` / `Transform3d`).
	pub position: Vec3,
	/// World-space velocity (m/s) for Doppler pitch shift.
	pub velocity: Vec3,
	/// Linear volume multiplier (`1.0` nominal).
	pub gain: f32,
	/// Base playback speed / pitch ratio (`1.0` nominal).
	pub pitch: f32,
	/// Distance at which gain is full (`1.0`) before rolloff begins.
	pub ref_distance: f32,
	/// Maximum audible clamping distance.
	pub max_distance: f32,
	/// Inverse-distance rolloff steepness (`1.0` realistic air attenuation).
	pub rolloff: f32,
	/// Doppler effect strength (`1.0` physical, `0.0` disabled).
	pub doppler_factor: f32,
	/// Whether playback loops seamlessly.
	pub looping: bool,
	/// Whether the voice is actively playing.
	pub playing: bool,
	/// `true` for 3D spatial attenuation/panning/Doppler, `false` for 2D UI/music.
	pub spatial: bool,
	/// Current fractional sample cursor in the clip (mix-ahead position).
	pub cursor: f64,
	phase: SourcePhase,
	pause_envelope: f32,
	last_stereo: [f32; 2],
	pub(crate) heard_cursor: f64,
	heard_secs_cached: f64,
	origin_cursor: f64,
	rendered_frames: u64,
}

impl SpatialAudioSource {
	/// Creates a playing 3D spatial source at the origin.
	#[must_use]
	pub const fn new(clip: AudioClipId) -> Self {
		Self {
			clip,
			position: Vec3::ZERO,
			velocity: Vec3::ZERO,
			gain: 1.0,
			pitch: 1.0,
			ref_distance: 1.0,
			max_distance: 50.0,
			rolloff: 1.0,
			doppler_factor: 1.0,
			looping: false,
			playing: true,
			spatial: true,
			cursor: 0.0,
			phase: SourcePhase::Active,
			pause_envelope: 1.0,
			last_stereo: [0.0; 2],
			heard_cursor: 0.0,
			heard_secs_cached: 0.0,
			origin_cursor: 0.0,
			rendered_frames: 0,
		}
	}

	/// Creates a non-spatial 2D sound (UI sound effect or background music).
	#[must_use]
	pub const fn ambient_2d(clip: AudioClipId) -> Self {
		let mut src = Self::new(clip);
		src.spatial = false;
		src
	}

	/// Places this source at `position` in world space.
	#[must_use]
	pub const fn at(mut self, position: Vec3) -> Self {
		self.position = position;
		self
	}

	/// Sets the linear volume multiplier.
	#[must_use]
	pub const fn with_gain(mut self, gain: f32) -> Self {
		self.gain = gain;
		self
	}

	/// Sets the playback speed / pitch ratio.
	#[must_use]
	pub const fn with_pitch(mut self, pitch: f32) -> Self {
		self.pitch = pitch;
		self
	}

	/// Enables seamless looping.
	#[must_use]
	pub const fn looping(mut self, enabled: bool) -> Self {
		self.looping = enabled;
		self
	}

	/// Pauses this source: freezes `cursor` immediately and smoothly fades its
	/// output to silence over [`PAUSE_FADE_SECS`] (8 ms).
	pub fn pause(&mut self) {
		self.phase = match self.phase {
			SourcePhase::Active | SourcePhase::Paused => SourcePhase::Paused,
			SourcePhase::DrainingTail(rem) | SourcePhase::PausedTail(rem) => {
				SourcePhase::PausedTail(rem)
			}
		};
	}

	/// Resumes this source from its exact paused `cursor` with a click-free
	/// fade-in over [`PAUSE_FADE_SECS`] (8 ms).
	pub fn resume(&mut self) {
		self.phase = match self.phase {
			SourcePhase::Active | SourcePhase::Paused => SourcePhase::Active,
			SourcePhase::DrainingTail(rem) | SourcePhase::PausedTail(rem) => {
				SourcePhase::DrainingTail(rem)
			}
		};
	}

	/// Whether this source is currently paused.
	#[inline]
	#[must_use]
	pub const fn is_paused(&self) -> bool {
		matches!(self.phase, SourcePhase::Paused | SourcePhase::PausedTail(_))
	}

	/// `true` when this source has faded completely to silence (or stopped).
	#[inline]
	#[must_use]
	pub fn is_silenced(&self) -> bool {
		!self.playing || (self.is_paused() && self.pause_envelope <= 0.0)
	}

	/// Seeks playback and heard-position tracking cleanly to `sample`.
	pub fn seek(&mut self, sample: f64) {
		let clamped = if sample.is_finite() {
			sample.max(0.0)
		} else {
			0.0
		};
		self.cursor = clamped;
		self.origin_cursor = clamped;
		self.heard_cursor = clamped;
		self.rendered_frames = 0;
		self.phase = if self.is_paused() {
			SourcePhase::Paused
		} else {
			SourcePhase::Active
		};
	}

	/// Clip sample index that has actually been heard at the output device,
	/// accounting for buffer and hardware latency.
	#[inline]
	#[must_use]
	pub const fn heard_cursor_samples(&self) -> f64 {
		self.heard_cursor
	}

	/// Audible playback position in seconds (aligned to speaker output for
	/// lip-sync rather than the mix-ahead cursor).
	#[inline]
	#[must_use]
	pub const fn heard_secs(&self) -> f64 {
		self.heard_secs_cached
	}

	/// Audible playback position in seconds computed directly against `clip`.
	#[inline]
	#[must_use]
	pub fn heard_secs_for(&self, clip: &AudioClip) -> f64 {
		self.heard_cursor / f64::from(clip.sample_rate.max(1))
	}

	#[cfg(feature = "audio")]
	pub(crate) fn apply_live_heard_position(&mut self, heard_cursor: f64, heard_secs: f64) {
		self.heard_cursor = heard_cursor;
		self.heard_secs_cached = heard_secs;
	}
}

/// Computed per-voice spatialization parameters (exposed for inspection & tests).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialGain {
	/// Left ear linear gain.
	pub left_gain: f32,
	/// Right ear linear gain.
	pub right_gain: f32,
	/// Interaural time delay for the left ear in samples (`>= 0.0`).
	pub left_delay_samples: f64,
	/// Interaural time delay for the right ear in samples (`>= 0.0`).
	pub right_delay_samples: f64,
	/// Effective playback pitch multiplier including Doppler shift.
	pub effective_pitch: f32,
}

/// Evaluates inverse-distance rolloff, ITD/ILD pseudo-HRTF stereo gains, and
/// Doppler shift for `source` relative to `listener`.
#[must_use]
pub fn compute_spatial_gain(
	listener: &AudioListener,
	source: &SpatialAudioSource,
	output_sample_rate: u32,
) -> SpatialGain {
	let base_gain = source.gain.max(0.0);
	let base_pitch = source.pitch.clamp(MIN_PITCH_RATIO, MAX_PITCH_RATIO);

	if !source.spatial {
		return SpatialGain {
			left_gain: base_gain,
			right_gain: base_gain,
			left_delay_samples: 0.0,
			right_delay_samples: 0.0,
			effective_pitch: base_pitch,
		};
	}

	let to_source = source.position - listener.position;
	let raw_dist = to_source.length();
	let attenuation = distance_attenuation(raw_dist, source);

	let fwd = listener.forward.normalize_or(Vec3::NEG_Z);
	let up = listener.up.normalize_or(Vec3::Y);
	let right = fwd.cross(up).normalize_or(Vec3::X);
	let dir = if raw_dist > MIN_DIRECTION_LEN {
		to_source / raw_dist
	} else {
		fwd
	};

	let pan = dir.dot(right).clamp(-1.0, 1.0);
	let (left_ild, right_ild) = ild_gains(pan);
	let (left_delay_samples, right_delay_samples) = itd_delays(pan, output_sample_rate);
	let doppler = doppler_ratio(listener, source, dir, raw_dist);

	SpatialGain {
		left_gain: base_gain * attenuation * left_ild,
		right_gain: base_gain * attenuation * right_ild,
		left_delay_samples,
		right_delay_samples,
		effective_pitch: (base_pitch * doppler).clamp(MIN_PITCH_RATIO, MAX_PITCH_RATIO),
	}
}

fn distance_attenuation(raw_dist: f32, source: &SpatialAudioSource) -> f32 {
	let ref_dist = source.ref_distance.max(MIN_REF_DISTANCE);
	let max_dist = source.max_distance.max(ref_dist);
	let clamped = raw_dist.clamp(ref_dist, max_dist);
	let rolloff = source.rolloff.max(0.0);
	ref_dist / (ref_dist + rolloff * (clamped - ref_dist))
}

fn ild_gains(pan: f32) -> (f32, f32) {
	let angle = (pan + 1.0) * ILD_QUARTER_TURN * std::f32::consts::PI;
	let left = angle.cos() * (1.0 - ILD_SHADOW_DEPTH * pan.max(0.0));
	let right = angle.sin() * (1.0 - ILD_SHADOW_DEPTH * (-pan).max(0.0));
	(left, right)
}

fn itd_delays(pan: f32, output_sample_rate: u32) -> (f64, f64) {
	let max_itd_secs = HEAD_DIAMETER_METERS / SPEED_OF_SOUND;
	let itd_samples = f64::from(pan.abs() * max_itd_secs * output_sample_rate as f32);

	if pan >= 0.0 {
		(itd_samples, 0.0)
	} else {
		(0.0, itd_samples)
	}
}

fn doppler_ratio(
	listener: &AudioListener,
	source: &SpatialAudioSource,
	dir: Vec3,
	raw_dist: f32,
) -> f32 {
	if source.doppler_factor <= 0.0 || raw_dist <= MIN_DIRECTION_LEN {
		return 1.0;
	}

	let max_speed = SPEED_OF_SOUND * MAX_DOPPLER_SPEED_MULT;
	let vel_listener = listener.velocity.dot(dir) * source.doppler_factor;
	let vel_source = source.velocity.dot(dir) * source.doppler_factor;
	let numerator = (SPEED_OF_SOUND + vel_listener).clamp(MIN_DOPPLER_SPEED, max_speed);
	let denominator = (SPEED_OF_SOUND + vel_source).clamp(MIN_DOPPLER_SPEED, max_speed);
	(numerator / denominator).clamp(MIN_DOPPLER_RATIO, MAX_DOPPLER_RATIO)
}

#[inline]
fn sample_at_delay(clip: &AudioClip, pos: f64, clip_len: f64, looping: bool) -> f32 {
	if pos >= 0.0 {
		clip.sample_linear(pos, looping)
	} else if looping {
		clip.sample_linear(pos.rem_euclid(clip_len), true)
	} else {
		0.0
	}
}

#[inline]
pub(crate) fn step_pause_envelope(envelope: &mut f32, paused: bool, step: f32) -> f32 {
	if paused {
		*envelope = (*envelope - step).max(0.0);
	} else {
		*envelope = (*envelope + step).min(1.0);
	}

	*envelope
}

/// Mix context shared across voices during one stereo render block.
#[derive(Clone, Copy)]
pub(crate) struct MixContext<'a> {
	pub listener: &'a AudioListener,
	pub output_sample_rate: u32,
	pub latency_frames: u32,
}

/// Mixes a single [`SpatialAudioSource`] into `out_interleaved_stereo`,
/// handling pause fading, cursor freezing, and latency-compensated heard
/// position tracking without allocating.
pub(crate) fn mix_single_source(
	ctx: MixContext<'_>,
	clip: &AudioClip,
	src: &mut SpatialAudioSource,
	out_interleaved_stereo: &mut [f32],
	frames: usize,
) {
	if !src.playing || clip.samples.is_empty() {
		return;
	}

	let fade_step = 1.0 / (PAUSE_FADE_SECS * ctx.output_sample_rate as f32).max(1.0);

	if src.is_paused() {
		fade_paused_source(src, out_interleaved_stereo, frames, fade_step);
		return;
	}

	let spatial = compute_spatial_gain(ctx.listener, src, ctx.output_sample_rate);
	let step = (f64::from(clip.sample_rate) / f64::from(ctx.output_sample_rate))
		* f64::from(spatial.effective_pitch);
	let clip_len = clip.samples.len() as f64;

	for frame in 0..frames {
		if matches!(src.phase, SourcePhase::DrainingTail(_)) {
			if !advance_latency_tail(src, clip, step, clip_len) {
				break;
			}

			continue;
		}

		render_active_frame(
			src,
			clip,
			spatial,
			fade_step,
			step,
			clip_len,
			&mut out_interleaved_stereo[frame * 2..frame * 2 + 2],
		);
		src.cursor += step;
		src.rendered_frames += 1;
		update_heard_position(src, clip, step, clip_len, ctx.latency_frames);

		if src.cursor >= clip_len {
			handle_clip_end(src, clip, clip_len, ctx.latency_frames);

			if !src.playing {
				break;
			}
		}
	}
}

#[inline]
fn render_active_frame(
	src: &mut SpatialAudioSource,
	clip: &AudioClip,
	spatial: SpatialGain,
	fade_step: f32,
	step: f64,
	clip_len: f64,
	out_pair: &mut [f32],
) {
	let env = step_pause_envelope(&mut src.pause_envelope, false, fade_step);
	let sample_l = sample_at_delay(
		clip,
		src.cursor - spatial.left_delay_samples * step,
		clip_len,
		src.looping,
	);
	let sample_r = sample_at_delay(
		clip,
		src.cursor - spatial.right_delay_samples * step,
		clip_len,
		src.looping,
	);
	let out_l = sample_l * spatial.left_gain * env;
	let out_r = sample_r * spatial.right_gain * env;
	src.last_stereo = [out_l, out_r];
	out_pair[0] += out_l;
	out_pair[1] += out_r;
}

fn fade_paused_source(
	src: &mut SpatialAudioSource,
	out_interleaved_stereo: &mut [f32],
	frames: usize,
	fade_step: f32,
) {
	if src.pause_envelope <= 0.0 {
		return;
	}

	for frame in 0..frames {
		let env = step_pause_envelope(&mut src.pause_envelope, true, fade_step);
		out_interleaved_stereo[frame * 2] += src.last_stereo[0] * env;
		out_interleaved_stereo[frame * 2 + 1] += src.last_stereo[1] * env;

		if env <= 0.0 {
			src.last_stereo = [0.0; 2];
			break;
		}
	}
}

fn update_heard_position(
	src: &mut SpatialAudioSource,
	clip: &AudioClip,
	step: f64,
	clip_len: f64,
	latency_frames: u32,
) {
	let latency = u64::from(latency_frames);

	if src.rendered_frames <= latency {
		src.heard_cursor = src.origin_cursor;
	} else {
		let lag = f64::from(latency_frames) * step;
		src.heard_cursor = if src.looping {
			(src.cursor - lag).rem_euclid(clip_len)
		} else {
			(src.cursor - lag).clamp(src.origin_cursor, clip_len)
		};
	}

	src.heard_secs_cached = src.heard_cursor / f64::from(clip.sample_rate.max(1));
}

fn handle_clip_end(
	src: &mut SpatialAudioSource,
	clip: &AudioClip,
	clip_len: f64,
	latency_frames: u32,
) {
	if src.looping {
		src.cursor = src.cursor.rem_euclid(clip_len);
		return;
	}

	src.cursor = clip_len;

	if latency_frames == 0 {
		src.heard_cursor = clip_len;
		src.heard_secs_cached = clip_len / f64::from(clip.sample_rate.max(1));
		src.playing = false;
	} else {
		src.phase = SourcePhase::DrainingTail(latency_frames);
	}
}

fn advance_latency_tail(
	src: &mut SpatialAudioSource,
	clip: &AudioClip,
	step: f64,
	clip_len: f64,
) -> bool {
	let SourcePhase::DrainingTail(remaining) = src.phase else {
		return false;
	};

	if remaining <= 1 {
		src.phase = SourcePhase::Active;
		src.heard_cursor = clip_len;
		src.heard_secs_cached = clip_len / f64::from(clip.sample_rate.max(1));
		src.playing = false;
		return false;
	}

	src.phase = SourcePhase::DrainingTail(remaining - 1);
	src.heard_cursor = (src.heard_cursor + step).min(clip_len);
	src.heard_secs_cached = src.heard_cursor / f64::from(clip.sample_rate.max(1));
	true
}
