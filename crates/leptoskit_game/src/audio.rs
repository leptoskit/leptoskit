//! Pure-Rust 3D spatial audio mixer with inverse-distance clamped rolloff,
//! azimuthal equal-power & ITD/ILD pseudo-HRTF stereo panning, Doppler pitch
//! shifting, physical material impact synthesis, heard-position tracking,
//! click-free pause/resume, and optional live device / Web Audio output.
//!
//! Renders interleaved stereo `f32` PCM buffers deterministically in offscreen
//! mode with zero extra dependencies. Enabling the opt-in `audio` feature adds
//! pure-Rust MP3 / Ogg Vorbis decoding (`symphonia`) and live output (`cpal` on
//! desktop, Web Audio `AudioContext` when paired with `web`).

#[cfg(feature = "audio")]
mod codec;
mod error;
mod impact;
#[cfg(feature = "audio")]
mod output;
#[cfg(all(
	feature = "audio",
	not(target_arch = "wasm32"),
	not(target_env = "ohos")
))]
mod output_desktop;
#[cfg(all(feature = "audio", target_arch = "wasm32", feature = "web"))]
mod output_web;
#[cfg(feature = "audio")]
mod realtime;
mod spatial;

use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "audio")]
pub use codec::MAX_DECODED_SAMPLES;
pub use error::AudioError;
use glam::Vec3;
use impact::ImpactBank;
pub use impact::ImpactMaterial;
pub use impact::ImpactStrength;
pub use impact::ImpactVoiceId;
pub use impact::MaterialAcousticProfile;
pub use impact::synthesize_impact;
pub use impact::synthesize_impact_profiles;
#[cfg(feature = "audio")]
pub use output::AudioOutput;
#[cfg(feature = "audio")]
pub use output::AudioOutputPlugin;
#[cfg(feature = "audio")]
pub use realtime::MAX_OUTPUT_VOICES;
#[cfg(feature = "audio")]
pub use realtime::OutputVoiceId;
pub use spatial::AudioListener;
pub(crate) use spatial::MixContext;
pub use spatial::SpatialAudioSource;
pub use spatial::SpatialGain;
pub use spatial::compute_spatial_gain;
use spatial::mix_single_source;
use spatial::step_pause_envelope;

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
/// Click-free pause/resume ramp duration (8 ms — well below the 100 ms budget).
pub const PAUSE_FADE_SECS: f32 = 0.008;
/// Fixed-capacity one-shot impact voice pool inside [`AudioMixer`].
const MAX_ONE_SHOT_VOICES: usize = 64;
const DEFAULT_SAMPLE_RATE: u32 = 48_000;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MIN_AUDIBLE_IMPACT_STRENGTH: f32 = 1.0e-3;
const XORSHIFT_A: u32 = 13;
const XORSHIFT_B: u32 = 17;
const XORSHIFT_C: u32 = 5;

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
			sample_rate: sample_rate.max(MIN_SAMPLE_RATE),
			samples,
		}
	}

	/// Number of mono samples in this clip.
	#[inline]
	#[must_use]
	pub fn len(&self) -> usize {
		self.samples.len()
	}

	/// Returns `true` when this clip holds zero samples.
	#[inline]
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.samples.is_empty()
	}

	/// Clip duration in seconds.
	#[inline]
	#[must_use]
	pub fn duration_secs(&self) -> f64 {
		self.samples.len() as f64 / f64::from(self.sample_rate.max(1))
	}

	/// Generates a pure sine-wave tone (useful for UI chimes, lasers, and tests).
	#[must_use]
	pub fn sine(freq_hz: f32, duration_secs: f32, sample_rate: u32) -> Self {
		let clamped_rate = sample_rate.max(MIN_SAMPLE_RATE);
		let count = ((duration_secs.max(0.0) * clamped_rate as f32).round() as usize).max(1);
		let mut samples = Vec::with_capacity(count);

		for index in 0..count {
			let phase = TAU * freq_hz * (index as f32 / clamped_rate as f32);
			samples.push(phase.sin());
		}

		Self {
			sample_rate: clamped_rate,
			samples,
		}
	}

	/// Generates a deterministic pseudo-random white noise clip (impacts, wind, footsteps).
	#[must_use]
	pub fn white_noise(duration_secs: f32, sample_rate: u32, seed: u32) -> Self {
		let clamped_rate = sample_rate.max(MIN_SAMPLE_RATE);
		let count = ((duration_secs.max(0.0) * clamped_rate as f32).round() as usize).max(1);
		let mut state = seed.max(1);
		let mut samples = Vec::with_capacity(count);

		for _ in 0..count {
			state ^= state << XORSHIFT_A;
			state ^= state >> XORSHIFT_B;
			state ^= state << XORSHIFT_C;

			let norm = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
			samples.push(norm);
		}

		Self {
			sample_rate: clamped_rate,
			samples,
		}
	}

	/// Decodes MP3 bytes into a normalized mono `f32` clip (downmixing stereo
	/// cleanly and preserving sample rate).
	#[cfg(feature = "audio")]
	pub fn from_mp3(bytes: &[u8]) -> Result<Self, AudioError> {
		codec::decode_mp3(bytes)
	}

	/// Decodes Ogg Vorbis bytes into a normalized mono `f32` clip (downmixing
	/// stereo cleanly and preserving sample rate).
	#[cfg(feature = "audio")]
	pub fn from_ogg(bytes: &[u8]) -> Result<Self, AudioError> {
		codec::decode_ogg(bytes)
	}

	/// Auto-detects and decodes MP3 or Ogg Vorbis bytes into a mono `f32` clip.
	#[cfg(feature = "audio")]
	pub fn decode(bytes: &[u8]) -> Result<Self, AudioError> {
		codec::decode_auto(bytes)
	}

	/// Linearly interpolated mono sample at fractional sample index `cursor`.
	#[inline]
	pub(crate) fn sample_linear(&self, cursor: f64, looping: bool) -> f32 {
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

/// Real-time pure-Rust 3D stereo audio mixer resource stored in [`World`].
#[derive(Debug, Clone)]
pub struct AudioMixer {
	/// Output sample rate in Hz (default `48_000`).
	pub sample_rate: u32,
	/// Master linear output gain (`1.0` nominal).
	pub master_gain: f32,
	/// Active listener state.
	pub listener: AudioListener,
	clips: Vec<Arc<AudioClip>>,
	impacts: ImpactBank,
	one_shots: [Option<SpatialAudioSource>; MAX_ONE_SHOT_VOICES],
	next_one_shot_slot: usize,
	next_impact_id: u32,
	#[cfg(feature = "audio")]
	pending_live_impacts: [Option<SpatialAudioSource>; MAX_ONE_SHOT_VOICES],
	#[cfg(feature = "audio")]
	pending_live_len: usize,
	output_latency_frames: u32,
	paused: bool,
	master_pause_env: f32,
	last_master: [f32; 2],
	scratch_entities: Vec<Entity>,
	scratch_sources: Vec<SpatialAudioSource>,
}

impl Default for AudioMixer {
	fn default() -> Self {
		Self::new(DEFAULT_SAMPLE_RATE)
	}
}

impl AudioMixer {
	/// Creates a mixer configured for `sample_rate` Hz stereo output.
	#[must_use]
	pub fn new(sample_rate: u32) -> Self {
		Self {
			sample_rate: sample_rate.max(MIN_SAMPLE_RATE),
			master_gain: 1.0,
			listener: AudioListener::default(),
			clips: Vec::new(),
			impacts: ImpactBank::default(),
			one_shots: [None; MAX_ONE_SHOT_VOICES],
			next_one_shot_slot: 0,
			next_impact_id: 1,
			#[cfg(feature = "audio")]
			pending_live_impacts: [None; MAX_ONE_SHOT_VOICES],
			#[cfg(feature = "audio")]
			pending_live_len: 0,
			output_latency_frames: 0,
			paused: false,
			master_pause_env: 1.0,
			last_master: [0.0; 2],
			scratch_entities: Vec::new(),
			scratch_sources: Vec::new(),
		}
	}

	/// Registers a decoded [`AudioClip`] and returns its [`AudioClipId`].
	pub fn add_clip(&mut self, clip: AudioClip) -> AudioClipId {
		let id = AudioClipId(self.clips.len() as u32);
		self.clips.push(Arc::new(clip));
		id
	}

	/// Borrows a clip by ID.
	#[must_use]
	pub fn clip(&self, id: AudioClipId) -> Option<&AudioClip> {
		self.clips.get(id.0 as usize).map(Arc::as_ref)
	}

	#[cfg(feature = "audio")]
	pub(crate) fn clip_count(&self) -> usize {
		self.clips.len()
	}

	#[cfg(feature = "audio")]
	pub(crate) fn clip_arc(&self, id: AudioClipId) -> Option<Arc<AudioClip>> {
		self.clips.get(id.0 as usize).map(Arc::clone)
	}

	/// Configures the simulated or measured output latency in frames used for
	/// heard-position tracking (defaults to `0` for offscreen mixing).
	pub fn set_output_latency_frames(&mut self, frames: u32) {
		self.output_latency_frames = frames;
	}

	/// Current output latency in frames used for heard-position tracking.
	#[inline]
	#[must_use]
	pub const fn output_latency_frames(&self) -> u32 {
		self.output_latency_frames
	}

	/// Current output latency as a [`Duration`].
	#[must_use]
	pub fn output_latency(&self) -> Duration {
		Duration::from_secs_f64(f64::from(self.output_latency_frames) / f64::from(self.sample_rate))
	}

	/// Pauses the master bus (freezes cursors and fades output to silence
	/// within [`PAUSE_FADE_SECS`]).
	pub fn pause(&mut self) {
		self.paused = true;
	}

	/// Resumes the master bus cleanly from the exact paused position.
	pub fn resume(&mut self) {
		self.paused = false;
	}

	/// Pauses or resumes the master bus.
	pub fn set_paused(&mut self, paused: bool) {
		self.paused = paused;
	}

	/// Whether the master bus is currently paused.
	#[inline]
	#[must_use]
	pub const fn is_paused(&self) -> bool {
		self.paused
	}

	/// `true` once master pause fade-out has reached exact silence.
	#[inline]
	#[must_use]
	pub fn is_silenced(&self) -> bool {
		self.paused && self.master_pause_env <= 0.0
	}

	/// Returns the active acoustic profile for `material`.
	#[must_use]
	pub const fn material_profile(&self, material: ImpactMaterial) -> MaterialAcousticProfile {
		self.impacts.profile(material)
	}

	/// Customizes the acoustic profile for `material` (invalidating only cached
	/// impact clips involving `material`).
	pub fn set_material_profile(
		&mut self,
		material: ImpactMaterial,
		profile: MaterialAcousticProfile,
	) {
		self.impacts.set_profile(material, profile);
	}

	/// Pre-synthesizes every built-in material pair and strength tier so
	/// gameplay impacts never allocate on the heap.
	pub fn prewarm_impacts(&mut self) {
		for (index, &mat_a) in ImpactMaterial::ALL.iter().enumerate() {
			for &mat_b in &ImpactMaterial::ALL[index..] {
				self.prewarm_impact_pair(mat_a, mat_b);
			}
		}
	}

	/// Pre-synthesizes all strength tiers for one colliding material pair.
	pub fn prewarm_impact_pair(&mut self, material_a: ImpactMaterial, material_b: ImpactMaterial) {
		for bucket in 0..ImpactBank::strength_buckets() {
			let _ = self.resolve_impact_clip(material_a, material_b, bucket);
		}
	}

	/// Returns a spatialized [`SpatialAudioSource`] at `world_pos` backed by a
	/// cached synthesized impact clip for `(material_a, material_b, strength)`.
	///
	/// Allocates zero heap bytes once `(material_a, material_b)` is cached.
	pub fn impact_source(
		&mut self,
		material_a: ImpactMaterial,
		material_b: ImpactMaterial,
		strength: impl Into<ImpactStrength>,
		world_pos: Vec3,
	) -> SpatialAudioSource {
		let level = strength.into().level();
		let (bucket, gain_adjust) = ImpactBank::bucket_and_gain(level);
		let clip_id = self.resolve_impact_clip(material_a, material_b, bucket);
		let mut source = SpatialAudioSource::new(clip_id)
			.at(world_pos)
			.with_gain(gain_adjust);

		if level < MIN_AUDIBLE_IMPACT_STRENGTH {
			source.playing = false;
			source.gain = 0.0;
		}

		source
	}

	/// One-call physical material impact API: plays a spatialized impact sound
	/// for `material_a` meeting `material_b` at `strength` and `world_pos`.
	///
	/// Queues the voice into a fixed-capacity internal one-shot pool (zero heap
	/// churn in steady state) and forwards it to live [`AudioOutput`] when
	/// active.
	pub fn play_impact(
		&mut self,
		material_a: ImpactMaterial,
		material_b: ImpactMaterial,
		strength: impl Into<ImpactStrength>,
		world_pos: Vec3,
	) -> ImpactVoiceId {
		let source = self.impact_source(material_a, material_b, strength, world_pos);
		let id = ImpactVoiceId(self.next_impact_id);
		self.next_impact_id = self.next_impact_id.wrapping_add(1).max(1);

		if !source.playing {
			return id;
		}

		let slot = self.allocate_one_shot_slot();
		self.one_shots[slot] = Some(source);

		#[cfg(feature = "audio")]
		if self.pending_live_len < MAX_ONE_SHOT_VOICES {
			self.pending_live_impacts[self.pending_live_len] = Some(source);
			self.pending_live_len += 1;
		}

		id
	}

	/// Number of one-shot impact voices currently playing in this mixer.
	#[must_use]
	pub fn active_impact_count(&self) -> usize {
		self.one_shots
			.iter()
			.filter(|slot| slot.is_some_and(|src| src.playing))
			.count()
	}

	fn resolve_impact_clip(
		&mut self,
		first: ImpactMaterial,
		second: ImpactMaterial,
		bucket: usize,
	) -> AudioClipId {
		let sample_rate = self.sample_rate;
		let clips = &mut self.clips;
		self.impacts
			.get_or_synthesize(first, second, bucket, sample_rate, |clip| {
				let id = AudioClipId(clips.len() as u32);
				clips.push(Arc::new(clip));
				id
			})
	}

	fn allocate_one_shot_slot(&mut self) -> usize {
		for offset in 0..MAX_ONE_SHOT_VOICES {
			let idx = (self.next_one_shot_slot + offset) % MAX_ONE_SHOT_VOICES;

			if self.one_shots[idx].is_none_or(|src| !src.playing) {
				self.next_one_shot_slot = (idx + 1) % MAX_ONE_SHOT_VOICES;

				return idx;
			}
		}

		let stolen = self.next_one_shot_slot;
		self.next_one_shot_slot = (stolen + 1) % MAX_ONE_SHOT_VOICES;
		stolen
	}

	#[cfg(feature = "audio")]
	pub(crate) fn drain_pending_live_impacts(&mut self, out: &mut Vec<SpatialAudioSource>) {
		for slot in &mut self.pending_live_impacts[..self.pending_live_len] {
			if let Some(source) = slot.take() {
				out.push(source);
			}
		}

		self.pending_live_len = 0;
	}

	/// Mixes `sources` into `out_interleaved_stereo` (`[L0, R0, L1, R1, ...]`),
	/// advancing each playing source's sample cursor and applying a soft-clip
	/// `tanh` limiter on the master bus.
	///
	/// Strictly deterministic: identical inputs produce identical samples every
	/// run.
	pub fn mix_stereo(
		&self,
		sources: &mut [SpatialAudioSource],
		out_interleaved_stereo: &mut [f32],
	) {
		out_interleaved_stereo.fill(0.0);
		let frames = out_interleaved_stereo.len() / 2;

		if frames == 0 || self.paused {
			return;
		}

		self.mix_source_slice(sources, out_interleaved_stereo, frames);
		let master = self.master_gain.max(0.0);

		for sample in out_interleaved_stereo.iter_mut() {
			*sample = (*sample * master).tanh();
		}
	}

	/// Mixes `sources` AND any active one-shot impact voices queued via
	/// [`Self::play_impact`] into `out_interleaved_stereo` with stateful
	/// click-free master pause/resume ramping and zero heap allocations.
	pub fn mix_active_stereo(
		&mut self,
		sources: &mut [SpatialAudioSource],
		out_interleaved_stereo: &mut [f32],
	) {
		out_interleaved_stereo.fill(0.0);
		let frames = out_interleaved_stereo.len() / 2;

		if frames == 0 {
			return;
		}

		let fade_step = 1.0 / (PAUSE_FADE_SECS * self.sample_rate as f32).max(1.0);

		if self.paused {
			self.render_master_pause(out_interleaved_stereo, frames, fade_step);
			return;
		}

		self.mix_source_slice(sources, out_interleaved_stereo, frames);
		self.mix_one_shot_pool(out_interleaved_stereo, frames);
		self.apply_master_limiter(out_interleaved_stereo, frames, fade_step);
	}

	/// Mixes only this mixer's active one-shot impact voices into
	/// `out_interleaved_stereo` with zero heap allocations.
	pub fn mix_impacts_stereo(&mut self, out_interleaved_stereo: &mut [f32]) {
		self.mix_active_stereo(&mut [], out_interleaved_stereo);
	}

	fn render_master_pause(
		&mut self,
		out_interleaved_stereo: &mut [f32],
		frames: usize,
		fade_step: f32,
	) {
		for pair in out_interleaved_stereo[..frames * 2].as_chunks_mut::<2>().0 {
			let env = step_pause_envelope(&mut self.master_pause_env, true, fade_step);
			pair[0] = self.last_master[0] * env;
			pair[1] = self.last_master[1] * env;
		}

		if self.master_pause_env <= 0.0 {
			self.last_master = [0.0; 2];
		}
	}

	fn apply_master_limiter(
		&mut self,
		out_interleaved_stereo: &mut [f32],
		frames: usize,
		fade_step: f32,
	) {
		let master = self.master_gain.max(0.0);

		for pair in out_interleaved_stereo[..frames * 2].as_chunks_mut::<2>().0 {
			let env = step_pause_envelope(&mut self.master_pause_env, false, fade_step);
			let gain = master * env;
			pair[0] = (pair[0] * gain).tanh();
			pair[1] = (pair[1] * gain).tanh();
			self.last_master = *pair;
		}
	}

	fn mix_source_slice(
		&self,
		sources: &mut [SpatialAudioSource],
		out_interleaved_stereo: &mut [f32],
		frames: usize,
	) {
		let ctx = MixContext {
			listener: &self.listener,
			output_sample_rate: self.sample_rate,
			latency_frames: self.output_latency_frames,
		};

		for src in sources.iter_mut() {
			if let Some(clip) = self.clip(src.clip) {
				mix_single_source(ctx, clip, src, out_interleaved_stereo, frames);
			}
		}
	}

	fn mix_one_shot_pool(&mut self, out_interleaved_stereo: &mut [f32], frames: usize) {
		let ctx = MixContext {
			listener: &self.listener,
			output_sample_rate: self.sample_rate,
			latency_frames: self.output_latency_frames,
		};

		for slot in &mut self.one_shots {
			let Some(src) = slot.as_mut() else {
				continue;
			};

			if let Some(clip) = self.clips.get(src.clip.0 as usize).map(Arc::as_ref) {
				mix_single_source(ctx, clip, src, out_interleaved_stereo, frames);
			}

			if !src.playing {
				*slot = None;
			}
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

	/// Allocation-free steady-state world mix: reuses internal scratch buffers
	/// and mixes both ECS [`SpatialAudioSource`]s and queued one-shot impacts.
	pub fn mix_world_into(&mut self, world: &mut World, out_interleaved_stereo: &mut [f32]) {
		self.scratch_entities.clear();
		self.scratch_sources.clear();

		let entities = &mut self.scratch_entities;
		let sources = &mut self.scratch_sources;
		world.for_each_read::<(Entity, &SpatialAudioSource)>(|(entity, src)| {
			if src.playing {
				entities.push(entity);
				sources.push(*src);
			}
		});

		let mut local_sources = std::mem::take(&mut self.scratch_sources);
		self.mix_active_stereo(&mut local_sources, out_interleaved_stereo);
		self.scratch_sources = local_sources;

		for (&entity, &updated) in self.scratch_entities.iter().zip(&self.scratch_sources) {
			if let Some(src) = world.get_component_mut::<SpatialAudioSource>(entity) {
				*src = updated;
			}
		}
	}
}

/// One-call helper that plays a spatialized physical material impact in `world`
/// (creating the [`AudioMixer`] resource automatically if absent).
pub fn play_impact(
	world: &mut World,
	material_a: ImpactMaterial,
	material_b: ImpactMaterial,
	strength: impl Into<ImpactStrength>,
	world_pos: Vec3,
) -> ImpactVoiceId {
	world
		.get_or_insert_default::<AudioMixer>()
		.play_impact(material_a, material_b, strength, world_pos)
}

/// Syncs [`AudioListener`] and [`SpatialAudioSource`] world positions from
/// [`GlobalTransform`] (or [`Transform3d`]) every frame, and forwards updates
/// to [`AudioOutput`] when active.
pub fn sync_spatial_audio(world: &mut World) {
	sync_listener_transform(world);
	sync_source_transforms(world);

	#[cfg(feature = "audio")]
	if let Some(mut output) = world.remove_resource::<AudioOutput>() {
		output.sync_world(world);
		world.insert(output);
	}
}

fn sync_listener_transform(world: &mut World) {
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
}

fn sync_source_transforms(world: &mut World) {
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

	const TEST_RATE: u32 = 48_000;
	const TEST_TONE_HZ: f32 = 440.0;
	const TEST_DURATION_SECS: f32 = 0.5;
	const TEST_BLOCK_FRAMES: usize = 512;
	const APPROACH_SPEED_MPS: f32 = -34.3;
	const MIN_ITD_SAMPLES: f64 = 10.0;
	const MIN_APPROACH_PITCH: f32 = 1.08;

	#[test]
	fn spatial_panning_attenuation_itd_and_doppler_match_physics() {
		let mut mixer = AudioMixer::new(TEST_RATE);
		let tone = mixer.add_clip(AudioClip::sine(TEST_TONE_HZ, TEST_DURATION_SECS, TEST_RATE));

		let mut src_right = SpatialAudioSource::new(tone).looping(true);
		src_right.position = Vec3::new(4.0, 0.0, 0.0);
		src_right.velocity = Vec3::new(APPROACH_SPEED_MPS, 0.0, 0.0);

		let gain = compute_spatial_gain(&mixer.listener, &src_right, mixer.sample_rate);
		assert!(
			gain.right_gain > gain.left_gain * 2.0,
			"right ear must be significantly louder for +X source: {gain:?}"
		);
		assert!(
			gain.left_delay_samples > MIN_ITD_SAMPLES && gain.right_delay_samples == 0.0,
			"contralateral left ear must receive ITD delay: {gain:?}"
		);
		assert!(
			gain.effective_pitch > MIN_APPROACH_PITCH,
			"approaching source must Doppler-shift higher: {gain:?}"
		);

		let mut stereo = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
		mixer.mix_stereo(std::slice::from_mut(&mut src_right), &mut stereo);
		let rms_left: f32 = stereo
			.as_chunks::<2>()
			.0
			.iter()
			.map(|pair| pair[0] * pair[0])
			.sum::<f32>()
			.sqrt();
		let rms_right: f32 = stereo
			.as_chunks::<2>()
			.0
			.iter()
			.map(|pair| pair[1] * pair[1])
			.sum::<f32>()
			.sqrt();
		assert!(
			rms_right > rms_left * 2.0,
			"mixed right channel RMS ({rms_right}) must exceed left ({rms_left})"
		);
	}
}
