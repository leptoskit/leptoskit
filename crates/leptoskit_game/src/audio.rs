//! Pure-Rust 3D spatial audio mixer with inverse-distance clamped rolloff,
//! azimuthal equal-power & ITD/ILD pseudo-HRTF stereo panning, Doppler pitch
//! shifting, and soft-clip headroom limiting.
//!
//! Renders interleaved stereo `f32` PCM buffers cleanly consumable by any native
//! or web audio output stream (or headless deterministic tests).

use std::f32::consts::TAU;

use glam::Vec3;

use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::Stage;
use crate::ecs::SystemConfig;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Transform3d;
use crate::world::World;

/// Speed of sound in air at sea level (m/s), used for Doppler pitch shift.
pub const SPEED_OF_SOUND: f32 = 343.0;

/// Handle to a decoded [`AudioClip`] stored in [`AudioMixer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioClipId(pub u32);

/// Mono `f32` PCM audio clip (normalized `[-1.0, 1.0]`).
#[derive(Debug, Clone)]
pub struct AudioClip {
	/// Output sample rate in Hz (e.g. `44_100` or `48_000`).
	pub sample_rate: u32,
	/// Mono floating-point samples.
	pub samples: Vec<f32>,
}

impl AudioClip {
	/// Creates a clip from mono `f32` samples.
	#[must_use]
	pub fn new(sample_rate: u32, samples: Vec<f32>) -> Self {
		Self {
			sample_rate: sample_rate.max(8_000),
			samples,
		}
	}

	/// Generates a pure sine-wave tone (useful for UI chimes, lasers, and tests).
	#[must_use]
	pub fn sine(freq_hz: f32, duration_secs: f32, sample_rate: u32) -> Self {
		let sr = sample_rate.max(8_000);
		let count = ((duration_secs.max(0.0) * sr as f32).round() as usize).max(1);
		let mut samples = Vec::with_capacity(count);

		for i in 0..count {
			let phase = TAU * freq_hz * (i as f32 / sr as f32);
			samples.push(phase.sin());
		}

		Self {
			sample_rate: sr,
			samples,
		}
	}

	/// Generates a deterministic pseudo-random white noise clip (impacts, wind, footsteps).
	#[must_use]
	pub fn white_noise(duration_secs: f32, sample_rate: u32, seed: u32) -> Self {
		let sr = sample_rate.max(8_000);
		let count = ((duration_secs.max(0.0) * sr as f32).round() as usize).max(1);
		let mut state = seed.max(1);
		let mut samples = Vec::with_capacity(count);

		for _ in 0..count {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;

			let norm = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
			samples.push(norm);
		}

		Self {
			sample_rate: sr,
			samples,
		}
	}

	/// Linearly interpolated mono sample at fractional sample index `cursor`.
	#[inline]
	fn sample_linear(&self, cursor: f64, looping: bool) -> f32 {
		let len = self.samples.len();

		if len == 0 {
			return 0.0;
		}

		let idx0 = cursor.floor() as usize;

		if !looping && idx0 >= len {
			return 0.0;
		}

		let i0 = idx0 % len;
		let i1 = if looping {
			(i0 + 1) % len
		} else {
			(i0 + 1).min(len - 1)
		};

		let frac = (cursor - cursor.floor()) as f32;
		self.samples[i0] + (self.samples[i1] - self.samples[i0]) * frac
	}
}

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

/// Spatialized or 2D audio emitter component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialAudioSource {
	/// Clip stored in [`AudioMixer`].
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
	/// Current fractional sample cursor in the clip.
	pub cursor: f64,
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
		}
	}

	/// Creates a non-spatial 2D sound (UI sound effect or background music).
	#[must_use]
	pub const fn ambient_2d(clip: AudioClipId) -> Self {
		let mut src = Self::new(clip);
		src.spatial = false;
		src
	}

	/// Enables seamless looping.
	#[must_use]
	pub const fn looping(mut self, enabled: bool) -> Self {
		self.looping = enabled;
		self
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
	let base_pitch = source.pitch.clamp(0.1, 4.0);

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
	let ref_d = source.ref_distance.max(0.05);
	let max_d = source.max_distance.max(ref_d);
	let clamped_d = raw_dist.clamp(ref_d, max_d);
	let rolloff = source.rolloff.max(0.0);
	let attenuation = ref_d / (ref_d + rolloff * (clamped_d - ref_d));

	// Listener right axis from forward × up.
	let fwd = listener.forward.normalize_or(Vec3::NEG_Z);
	let up = listener.up.normalize_or(Vec3::Y);
	let right = fwd.cross(up).normalize_or(Vec3::X);

	let dir = if raw_dist > 1.0e-5 {
		to_source / raw_dist
	} else {
		fwd
	};

	// pan ∈ [-1.0 (full left), +1.0 (full right)].
	let pan = dir.dot(right).clamp(-1.0, 1.0);
	// Equal-power law + mild ILD head-shadow attenuation on contralateral ear.
	let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
	let left_ild = angle.cos() * (1.0 - 0.25 * pan.max(0.0));
	let right_ild = angle.sin() * (1.0 - 0.25 * (-pan).max(0.0));

	// Woodworth-style ITD across an average 0.215m head (~0.63ms max delay).
	let max_itd_secs = 0.215 / SPEED_OF_SOUND;
	let itd_samples = f64::from(pan.abs() * max_itd_secs * output_sample_rate as f32);
	let (left_delay_samples, right_delay_samples) = if pan >= 0.0 {
		(itd_samples, 0.0)
	} else {
		(0.0, itd_samples)
	};

	// Doppler shift: f' = f * (c + v_listener_toward_src) / (c + v_src_away_from_listener).
	let mut doppler = 1.0_f32;

	if source.doppler_factor > 0.0 && raw_dist > 1.0e-5 {
		let vl = listener.velocity.dot(dir) * source.doppler_factor;
		let vs = source.velocity.dot(dir) * source.doppler_factor;
		let num = (SPEED_OF_SOUND + vl).clamp(50.0, SPEED_OF_SOUND * 2.0);
		let den = (SPEED_OF_SOUND + vs).clamp(50.0, SPEED_OF_SOUND * 2.0);
		doppler = (num / den).clamp(0.5, 2.0);
	}

	SpatialGain {
		left_gain: base_gain * attenuation * left_ild,
		right_gain: base_gain * attenuation * right_ild,
		left_delay_samples,
		right_delay_samples,
		effective_pitch: (base_pitch * doppler).clamp(0.1, 4.0),
	}
}

/// Real-time pure-Rust 3D stereo audio mixer resource stored in [`World`].
#[derive(Debug, Clone)]
pub struct AudioMixer {
	/// Output sample rate in Hz (default `48_000`).
	pub sample_rate: u32,
	/// Master linear output gain (`1.0` nominal).
	pub master_gain: f32,
	/// Active listener state.
	pub listener: AudioListener,
	clips: Vec<AudioClip>,
}

impl Default for AudioMixer {
	fn default() -> Self {
		Self::new(48_000)
	}
}

impl AudioMixer {
	/// Creates a mixer configured for `sample_rate` Hz stereo output.
	#[must_use]
	pub fn new(sample_rate: u32) -> Self {
		Self {
			sample_rate: sample_rate.max(8_000),
			master_gain: 1.0,
			listener: AudioListener::default(),
			clips: Vec::new(),
		}
	}

	/// Registers a decoded [`AudioClip`] and returns its [`AudioClipId`].
	pub fn add_clip(&mut self, clip: AudioClip) -> AudioClipId {
		let id = AudioClipId(self.clips.len() as u32);
		self.clips.push(clip);
		id
	}

	/// Borrows a clip by ID.
	#[must_use]
	pub fn clip(&self, id: AudioClipId) -> Option<&AudioClip> {
		self.clips.get(id.0 as usize)
	}

	/// Mixes `sources` into `out_interleaved_stereo` (`[L0, R0, L1, R1, ...]`),
	/// advancing each playing source's sample cursor and applying a soft-clip
	/// `tanh` limiter on the master bus.
	pub fn mix_stereo(
		&self,
		sources: &mut [SpatialAudioSource],
		out_interleaved_stereo: &mut [f32],
	) {
		out_interleaved_stereo.fill(0.0);
		let frames = out_interleaved_stereo.len() / 2;

		if frames == 0 {
			return;
		}

		let out_sr = f64::from(self.sample_rate);

		for src in sources.iter_mut() {
			if !src.playing {
				continue;
			}

			let Some(clip) = self.clip(src.clip) else {
				continue;
			};

			if clip.samples.is_empty() {
				continue;
			}

			let spatial = compute_spatial_gain(&self.listener, src, self.sample_rate);

			let step = (f64::from(clip.sample_rate) / out_sr) * f64::from(spatial.effective_pitch);
			let clip_len = clip.samples.len() as f64;

			for frame in 0..frames {
				let pos_l = src.cursor - spatial.left_delay_samples * step;
				let pos_r = src.cursor - spatial.right_delay_samples * step;

				let sample_l = if pos_l >= 0.0 {
					clip.sample_linear(pos_l, src.looping)
				} else if src.looping {
					clip.sample_linear(pos_l.rem_euclid(clip_len), true)
				} else {
					0.0
				};
				let sample_r = if pos_r >= 0.0 {
					clip.sample_linear(pos_r, src.looping)
				} else if src.looping {
					clip.sample_linear(pos_r.rem_euclid(clip_len), true)
				} else {
					0.0
				};

				out_interleaved_stereo[frame * 2] += sample_l * spatial.left_gain;
				out_interleaved_stereo[frame * 2 + 1] += sample_r * spatial.right_gain;

				src.cursor += step;

				if src.cursor >= clip_len {
					if src.looping {
						src.cursor = src.cursor.rem_euclid(clip_len);
					} else {
						src.playing = false;
						break;
					}
				}
			}
		}

		// Master gain + smooth soft-clip limiter.
		let master = self.master_gain.max(0.0);

		for sample in out_interleaved_stereo.iter_mut() {
			*sample = (*sample * master).tanh();
		}
	}

	/// Convenience helper that mixes all [`SpatialAudioSource`] components in
	/// `world` into `out_interleaved_stereo` and updates their playback cursors.
	pub fn mix_world(&self, world: &mut World, out_interleaved_stereo: &mut [f32]) {
		let mut entities: Vec<Entity> = Vec::new();
		let mut sources: Vec<SpatialAudioSource> = Vec::new();
		world.for_each_read::<(Entity, &SpatialAudioSource)>(|(entity, src)| {
			if src.playing {
				entities.push(entity);
				sources.push(*src);
			}
		});
		self.mix_stereo(&mut sources, out_interleaved_stereo);

		for (entity, updated) in entities.into_iter().zip(sources) {
			if let Some(src) = world.get_component_mut::<SpatialAudioSource>(entity) {
				*src = updated;
			}
		}
	}
}

/// Syncs [`AudioListener`] and [`SpatialAudioSource`] world positions from
/// [`GlobalTransform`] (or [`Transform3d`]) every frame.
pub fn sync_spatial_audio(world: &mut World) {
	// Sync listener from any entity holding AudioListener.
	let mut listener_update: Option<AudioListener> = None;
	world.for_each_read::<(Entity, &AudioListener)>(|(entity, listener)| {
		let mut next = *listener;
		if let Some(gtf) = world.get_component::<GlobalTransform>(entity) {
			next.position = gtf.translation();
			next.forward = gtf.forward();
		} else if let Some(tf) = world.get_component::<Transform3d>(entity) {
			next.position = tf.translation;
			next.forward = tf.forward();
			next.up = tf.up();
		}

		listener_update = Some(next);
	});

	if let Some(listener) = listener_update
		&& let Some(mixer) = world.get_mut::<AudioMixer>()
	{
		mixer.listener = listener;
	}

	// Sync spatial sources from their entity transform.
	let mut updates: Vec<(Entity, Vec3)> = Vec::new();
	world.for_each_read::<(Entity, &SpatialAudioSource)>(|(entity, _)| {
		if let Some(gtf) = world.get_component::<GlobalTransform>(entity) {
			updates.push((entity, gtf.translation()));
		} else if let Some(tf) = world.get_component::<Transform3d>(entity) {
			updates.push((entity, tf.translation));
		}
	});

	for (entity, pos) in updates {
		if let Some(src) = world.get_component_mut::<SpatialAudioSource>(entity) {
			src.position = pos;
		}
	}
}

/// Plugin installing [`AudioMixer`] and syncing spatial audio transforms in
/// [`Stage::PostUpdate`].
#[derive(Debug, Default, Clone, Copy)]
pub struct AudioPlugin;

impl GamePlugin for AudioPlugin {
	fn build(&self, app: &mut GameApp) {
		app.insert_resource(AudioMixer::default()).add_system(
			Stage::PostUpdate,
			SystemConfig::new("spatial_audio_sync", sync_spatial_audio)
				.after("transform_hierarchy_propagate"),
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn spatial_panning_attenuation_itd_and_doppler_match_physics() {
		let mut mixer = AudioMixer::new(48_000);
		let tone = mixer.add_clip(AudioClip::sine(440.0, 0.5, 48_000));

		// Source placed to the listener's right (+X) and moving toward the listener (-X).
		let mut src_right = SpatialAudioSource::new(tone).looping(true);
		src_right.position = Vec3::new(4.0, 0.0, 0.0);
		src_right.velocity = Vec3::new(-34.3, 0.0, 0.0);

		let gain = compute_spatial_gain(&mixer.listener, &src_right, mixer.sample_rate);
		assert!(
			gain.right_gain > gain.left_gain * 2.0,
			"right ear must be significantly louder for +X source: {gain:?}"
		);
		assert!(
			gain.left_delay_samples > 10.0 && gain.right_delay_samples == 0.0,
			"contralateral left ear must receive ITD delay: {gain:?}"
		);
		assert!(
			gain.effective_pitch > 1.08,
			"approaching source must Doppler-shift higher: {gain:?}"
		);

		let mut stereo = vec![0.0_f32; 512 * 2];
		mixer.mix_stereo(std::slice::from_mut(&mut src_right), &mut stereo);
		let rms_l: f32 = stereo
			.as_chunks::<2>()
			.0
			.iter()
			.map(|f| f[0] * f[0])
			.sum::<f32>()
			.sqrt();
		let rms_r: f32 = stereo
			.as_chunks::<2>()
			.0
			.iter()
			.map(|f| f[1] * f[1])
			.sum::<f32>()
			.sqrt();
		assert!(
			rms_r > rms_l * 2.0,
			"mixed right channel RMS ({rms_r}) must exceed left ({rms_l})"
		);
	}
}
