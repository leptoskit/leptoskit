//! Live audio output stream ([`AudioOutput`]) and [`AudioOutputPlugin`].
//!
//! - On desktop (`not(wasm32)`), streams stereo `f32` PCM to the system audio
//!   device via `cpal`, falling back cleanly to silence (logging one warning
//!   once) when no audio device is present.
//! - On the web (`wasm32-unknown-unknown` with `web` + `audio`), streams via
//!   Web Audio `AudioContext` + `AudioBufferSourceNode` scheduling after the
//!   first user gesture unlocks playback.

use std::sync::Arc;
use std::sync::Once;
use std::sync::atomic::Ordering;
use std::time::Duration;

use glam::Vec3;

use super::AudioClip;
use super::AudioClipId;
use super::AudioError;
use super::AudioListener;
use super::AudioMixer;
use super::AudioPlugin;
use super::ImpactMaterial;
use super::ImpactStrength;
use super::SpatialAudioSource;
use super::realtime::MAX_OUTPUT_VOICES;
use super::realtime::OutputCommand;
use super::realtime::OutputTelemetry;
use super::realtime::OutputVoiceId;
use super::realtime::RealtimeCore;
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
use super::realtime::RealtimeQueues;
use super::realtime::build_direct_core;
use crate::ecs::Entity;
use crate::ecs::GameApp;
use crate::ecs::GamePlugin;
use crate::ecs::hash::FastMap;
use crate::world::World;

const AUDIO_LOG_TARGET: &str = "leptoskit/audio";
const DEFAULT_SAMPLE_RATE: u32 = 48_000;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SILENT_STEP_FRAMES: usize = 4_096;

static WARNED_NO_DEVICE: Once = Once::new();

fn warn_silent_fallback_once(reason: &str) {
	WARNED_NO_DEVICE.call_once(|| {
		log::warn!(
			target: AUDIO_LOG_TARGET,
			"no audio output device available ({reason}); running game audio in silence"
		);
	});
}

/// Platform-specific transport backing [`AudioOutput`].
enum OutputBackend {
	#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
	Desktop {
		stream: super::output_desktop::DesktopStream,
		queues: RealtimeQueues,
	},
	#[cfg(all(target_arch = "wasm32", feature = "web"))]
	Web {
		web: super::output_web::WebAudioOutput,
		core: RealtimeCore,
	},
	Silent {
		core: RealtimeCore,
		scratch: Vec<f32>,
	},
}

/// Snapshot of [`AudioMixer`] changes collected before pushing to the backend.
struct MixerSyncBatch {
	listener: AudioListener,
	master_gain: f32,
	paused: bool,
	new_clips: Vec<(AudioClipId, Arc<AudioClip>)>,
	pending_impacts: Vec<SpatialAudioSource>,
}

/// Live audio output device handle (desktop `cpal`, browser Web Audio, or clean
/// silent fallback when no audio hardware is present).
pub struct AudioOutput {
	backend: OutputBackend,
	telemetry: Arc<OutputTelemetry>,
	sample_rate: u32,
	device_name: Option<String>,
	paused: bool,
	next_slot: usize,
	next_generation: u32,
	synced_clips: usize,
	entity_voices: FastMap<Entity, OutputVoiceId>,
	entity_paused: FastMap<Entity, bool>,
}

impl std::fmt::Debug for AudioOutput {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AudioOutput")
			.field("sample_rate", &self.sample_rate)
			.field("device_name", &self.device_name)
			.field("silent_fallback", &self.is_silent_fallback())
			.field("paused", &self.paused)
			.finish_non_exhaustive()
	}
}

impl AudioOutput {
	/// Opens the default live audio output device, falling back cleanly to
	/// silence (logging a single warning once) when no device is available.
	#[must_use]
	pub fn open() -> Self {
		match Self::try_open() {
			Ok(output) => output,
			Err(error) => {
				warn_silent_fallback_once(&error.to_string());
				Self::open_silent(DEFAULT_SAMPLE_RATE)
			}
		}
	}

	/// Attempts to open the live audio output device, returning an error if
	/// unavailable.
	pub fn try_open() -> Result<Self, AudioError> {
		#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
		{
			let opened = super::output_desktop::open_desktop_stream()?;
			Ok(Self::from_parts(
				OutputBackend::Desktop {
					stream: opened.stream,
					queues: opened.queues,
				},
				opened.telemetry,
				opened.sample_rate,
				Some(opened.device_name),
			))
		}

		#[cfg(all(target_arch = "wasm32", feature = "web"))]
		{
			let web = super::output_web::WebAudioOutput::open()?;
			let sample_rate = web.sample_rate();
			let (core, telemetry) = build_direct_core(sample_rate);
			Ok(Self::from_parts(
				OutputBackend::Web { web, core },
				telemetry,
				sample_rate,
				Some("Web Audio".to_owned()),
			))
		}

		#[cfg(any(all(target_arch = "wasm32", not(feature = "web")), target_env = "ohos"))]
		{
			Err(AudioError::NoOutputDevice)
		}
	}

	/// Creates an offline/silent [`AudioOutput`] backed by the exact same
	/// real-time mixer kernel without opening system audio hardware.
	#[must_use]
	pub fn open_silent(sample_rate: u32) -> Self {
		let rate = sample_rate.max(MIN_SAMPLE_RATE);
		let (core, telemetry) = build_direct_core(rate);
		Self::from_parts(
			OutputBackend::Silent {
				core,
				scratch: Vec::new(),
			},
			telemetry,
			rate,
			None,
		)
	}

	fn from_parts(
		backend: OutputBackend,
		telemetry: Arc<OutputTelemetry>,
		sample_rate: u32,
		device_name: Option<String>,
	) -> Self {
		Self {
			backend,
			telemetry,
			sample_rate,
			device_name,
			paused: false,
			next_slot: 0,
			next_generation: 1,
			synced_clips: 0,
			entity_voices: FastMap::default(),
			entity_paused: FastMap::default(),
		}
	}

	/// Device output sample rate in Hz.
	#[inline]
	#[must_use]
	pub const fn sample_rate(&self) -> u32 {
		self.sample_rate
	}

	/// `true` when running in silent fallback mode without live hardware output.
	#[inline]
	#[must_use]
	pub const fn is_silent_fallback(&self) -> bool {
		matches!(self.backend, OutputBackend::Silent { .. })
	}

	/// `true` if the audio device is unlocked and able to play sound (on web,
	/// remains `false` until the first user gesture resumes `AudioContext`).
	#[must_use]
	pub fn is_unlocked(&self) -> bool {
		match &self.backend {
			#[cfg(all(target_arch = "wasm32", feature = "web"))]
			OutputBackend::Web { web, .. } => web.is_unlocked(),
			_ => true,
		}
	}

	/// Whether the native output device was lost/disconnected.
	#[must_use]
	pub fn is_device_lost(&self) -> bool {
		match &self.backend {
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			OutputBackend::Desktop { stream, .. } => stream.is_lost(),
			_ => false,
		}
	}

	/// System audio device name, if a hardware or Web Audio output opened.
	#[must_use]
	pub fn device_name(&self) -> Option<&str> {
		self.device_name.as_deref()
	}

	/// Last measured output latency in output frames.
	#[must_use]
	pub fn latency_frames(&self) -> u32 {
		#[cfg(all(target_arch = "wasm32", feature = "web"))]
		if let OutputBackend::Web { web, .. } = &self.backend {
			return web.latency_frames();
		}

		self.telemetry.latency_frames.load(Ordering::Relaxed)
	}

	/// Last measured hardware/buffer output latency.
	#[must_use]
	pub fn latency(&self) -> Duration {
		Duration::from_secs_f64(f64::from(self.latency_frames()) / f64::from(self.sample_rate))
	}

	/// Size in frames of the audio backend's last render callback buffer.
	#[must_use]
	pub fn callback_buffer_frames(&self) -> u32 {
		self.telemetry.callback_frames.load(Ordering::Relaxed)
	}

	/// Cumulative output frames delivered to the device since open.
	#[must_use]
	pub fn played_frames(&self) -> u64 {
		self.telemetry.played_frames.load(Ordering::Relaxed)
	}

	/// Updates the live listener pose and velocity.
	pub fn set_listener(&mut self, listener: AudioListener) {
		self.send(OutputCommand::SetListener(listener));
	}

	/// Updates the master bus linear gain.
	pub fn set_master_gain(&mut self, gain: f32) {
		self.send(OutputCommand::SetMasterGain(gain));
	}

	/// Pauses live output (fades to silence within `< 100 ms` and freezes
	/// playback cursors).
	pub fn pause(&mut self) {
		self.set_paused(true);
	}

	/// Resumes live output cleanly from the exact paused position.
	pub fn resume(&mut self) {
		self.set_paused(false);
	}

	/// Pauses or resumes live output.
	pub fn set_paused(&mut self, paused: bool) {
		if self.paused == paused {
			return;
		}

		self.paused = paused;
		#[cfg(all(target_arch = "wasm32", feature = "web"))]
		if let OutputBackend::Web { web, core } = &mut self.backend {
			if paused {
				core.snap_cursors_to_heard();
			}

			web.set_paused(paused);
		}

		self.send(OutputCommand::SetMasterPaused(paused));
	}

	/// Whether master live output is currently paused.
	#[inline]
	#[must_use]
	pub const fn is_paused(&self) -> bool {
		self.paused
	}

	/// `true` once pause fade-out has completed and output samples are `0.0`.
	#[must_use]
	pub fn is_silenced(&self) -> bool {
		self.telemetry.silenced.load(Ordering::Acquire)
	}

	/// Registers or replaces clip `id` on the live output engine.
	pub fn register_clip(&mut self, id: AudioClipId, clip: Arc<AudioClip>) {
		self.send(OutputCommand::RegisterClip { id: id.0, clip });
	}

	/// Starts playing `source` on the live output engine and returns its voice
	/// handle for heard-position tracking and pause/stop control.
	pub fn play_source(&mut self, source: SpatialAudioSource) -> OutputVoiceId {
		let slot = self.allocate_slot();
		let generation = self.next_generation;
		self.next_generation = self.next_generation.wrapping_add(1).max(1);
		let id = OutputVoiceId::new(slot, generation);
		self.send(OutputCommand::StartVoice {
			slot,
			generation,
			source,
		});

		id
	}

	/// Synthesizes/looks up a cached material impact on `mixer` and plays it
	/// immediately on this live output at `world_pos`.
	pub fn play_impact(
		&mut self,
		mixer: &mut AudioMixer,
		material_a: ImpactMaterial,
		material_b: ImpactMaterial,
		strength: impl Into<ImpactStrength>,
		world_pos: Vec3,
	) -> OutputVoiceId {
		let source = mixer.impact_source(material_a, material_b, strength, world_pos);
		self.sync_clips_from(mixer);
		self.play_source(source)
	}

	/// Pauses a single live voice smoothly.
	pub fn pause_voice(&mut self, voice: OutputVoiceId) {
		self.send(OutputCommand::SetVoicePaused {
			slot: voice.slot(),
			generation: voice.generation(),
			paused: true,
		});
	}

	/// Resumes a single live voice cleanly from its exact paused position.
	pub fn resume_voice(&mut self, voice: OutputVoiceId) {
		self.send(OutputCommand::SetVoicePaused {
			slot: voice.slot(),
			generation: voice.generation(),
			paused: false,
		});
	}

	/// Stops a single live voice.
	pub fn stop_voice(&mut self, voice: OutputVoiceId) {
		self.send(OutputCommand::StopVoice {
			slot: voice.slot(),
			generation: voice.generation(),
		});
	}

	/// Stops all currently playing live voices.
	pub fn stop_all(&mut self) {
		self.entity_voices.clear();
		self.entity_paused.clear();
		self.send(OutputCommand::StopAll);
	}

	/// Returns how far `voice` has actually been heard through the output buffer
	/// (in clip samples), accounting for device/ring-buffer latency.
	#[must_use]
	pub fn heard_cursor_samples(&self, voice: OutputVoiceId) -> f64 {
		if !self.telemetry.matches(voice) {
			return 0.0;
		}

		f64::from_bits(self.telemetry.voice_heard_cursor_bits[voice.slot()].load(Ordering::Relaxed))
	}

	/// Returns how far `voice` has actually been heard in seconds (for lip-sync
	/// and subtitles aligned to audible speaker output).
	#[must_use]
	pub fn heard_secs(&self, voice: OutputVoiceId) -> f64 {
		if !self.telemetry.matches(voice) {
			return 0.0;
		}

		f64::from_bits(self.telemetry.voice_heard_secs_bits[voice.slot()].load(Ordering::Relaxed))
	}

	/// Returns the voice's internal mix-ahead cursor in clip samples.
	#[must_use]
	pub fn mix_cursor_samples(&self, voice: OutputVoiceId) -> f64 {
		if !self.telemetry.matches(voice) {
			return 0.0;
		}

		f64::from_bits(self.telemetry.voice_mix_cursor_bits[voice.slot()].load(Ordering::Relaxed))
	}

	/// Whether `voice` is still active on the output engine.
	#[must_use]
	pub fn is_voice_active(&self, voice: OutputVoiceId) -> bool {
		self.telemetry.matches(voice)
			&& self.telemetry.voice_active[voice.slot()].load(Ordering::Acquire)
	}

	/// Renders one stereo buffer directly when running in silent/offline mode
	/// with an explicit simulated hardware latency in frames.
	pub fn pump_offline(&mut self, out_stereo: &mut [f32], simulated_latency_frames: u32) {
		match &mut self.backend {
			OutputBackend::Silent { core, .. } => {
				core.render_stereo(out_stereo, simulated_latency_frames);
			}
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			OutputBackend::Desktop { .. } => {}
			#[cfg(all(target_arch = "wasm32", feature = "web"))]
			OutputBackend::Web { .. } => {}
		}
	}

	/// Pumps Web Audio lookahead buffers (no-op on desktop where the `cpal`
	/// callback thread runs asynchronously).
	pub fn pump(&mut self) {
		#[cfg(all(target_arch = "wasm32", feature = "web"))]
		if let OutputBackend::Web { web, core } = &mut self.backend {
			web.pump(core);
		}
	}

	fn advance_silent_dt(&mut self, dt_secs: f32) {
		if !dt_secs.is_finite() || dt_secs <= 0.0 {
			return;
		}

		match &mut self.backend {
			OutputBackend::Silent { core, scratch } => {
				let frames = ((f64::from(dt_secs) * f64::from(self.sample_rate)).round() as usize)
					.clamp(1, MAX_SILENT_STEP_FRAMES);
				scratch.resize(frames * 2, 0.0);
				core.render_stereo(scratch, 0);
			}
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			OutputBackend::Desktop { .. } => {}
			#[cfg(all(target_arch = "wasm32", feature = "web"))]
			OutputBackend::Web { .. } => {}
		}
	}

	/// Synchronizes `AudioMixer` (clips, listener, master gain, paused state,
	/// pending one-shot impacts) and ECS [`SpatialAudioSource`] components with
	/// this live output, and writes real heard-positions back to ECS sources.
	pub fn sync_world(&mut self, world: &mut World) {
		self.sync_mixer_state(world);
		let delta = world
			.get::<crate::ecs::Time>()
			.map_or(0.0, |time| time.delta);
		self.advance_silent_dt(delta);
		self.sync_ecs_sources(world);
		self.pump();
	}

	fn sync_clips_from(&mut self, mixer: &AudioMixer) {
		let total = mixer.clip_count();

		while self.synced_clips < total {
			let id = AudioClipId(self.synced_clips as u32);

			if let Some(clip) = mixer.clip_arc(id) {
				self.register_clip(id, clip);
			}

			self.synced_clips += 1;
		}
	}

	fn collect_mixer_batch(&mut self, world: &mut World) -> Option<MixerSyncBatch> {
		let latency = self.latency_frames();
		let mixer = world.get_mut::<AudioMixer>()?;
		mixer.set_output_latency_frames(latency);

		let mut new_clips = Vec::new();
		let total = mixer.clip_count();

		while self.synced_clips < total {
			let id = AudioClipId(self.synced_clips as u32);

			if let Some(clip) = mixer.clip_arc(id) {
				new_clips.push((id, clip));
			}

			self.synced_clips += 1;
		}

		let mut pending_impacts = Vec::new();
		mixer.drain_pending_live_impacts(&mut pending_impacts);

		Some(MixerSyncBatch {
			listener: mixer.listener,
			master_gain: mixer.master_gain,
			paused: mixer.is_paused(),
			new_clips,
			pending_impacts,
		})
	}

	fn sync_mixer_state(&mut self, world: &mut World) {
		let Some(batch) = self.collect_mixer_batch(world) else {
			return;
		};

		for (id, clip) in batch.new_clips {
			self.register_clip(id, clip);
		}

		self.set_listener(batch.listener);
		self.set_master_gain(batch.master_gain);
		self.set_paused(batch.paused);

		for impact in batch.pending_impacts {
			let _ = self.play_source(impact);
		}
	}

	fn sync_ecs_sources(&mut self, world: &mut World) {
		let mut seen = Vec::new();
		world.for_each_read::<(Entity, &SpatialAudioSource)>(|(entity, src)| {
			seen.push((entity, *src));
		});

		let mut heard_updates = Vec::with_capacity(seen.len());

		for &(entity, src) in &seen {
			if let Some(update) = self.sync_one_ecs_source(entity, src) {
				heard_updates.push(update);
			}
		}

		self.stop_stale_ecs_voices(&seen);

		for (entity, heard_cursor, heard_secs) in heard_updates {
			if let Some(src) = world.get_component_mut::<SpatialAudioSource>(entity) {
				src.apply_live_heard_position(heard_cursor, heard_secs);
			}
		}
	}

	fn sync_one_ecs_source(
		&mut self,
		entity: Entity,
		src: SpatialAudioSource,
	) -> Option<(Entity, f64, f64)> {
		let Some(&voice) = self.entity_voices.get(&entity) else {
			if src.playing {
				let voice = self.play_source(src);
				self.entity_voices.insert(entity, voice);
				self.entity_paused.insert(entity, src.is_paused());
			}

			return None;
		};

		if !src.playing {
			self.stop_voice(voice);
			self.entity_voices.remove(&entity);
			self.entity_paused.remove(&entity);

			return None;
		}

		self.send(OutputCommand::UpdateVoice {
			slot: voice.slot(),
			generation: voice.generation(),
			position: src.position,
			velocity: src.velocity,
			gain: src.gain,
			pitch: src.pitch,
		});

		if self.entity_paused.get(&entity).copied() != Some(src.is_paused()) {
			self.entity_paused.insert(entity, src.is_paused());
			self.send(OutputCommand::SetVoicePaused {
				slot: voice.slot(),
				generation: voice.generation(),
				paused: src.is_paused(),
			});
		}

		Some((
			entity,
			self.heard_cursor_samples(voice),
			self.heard_secs(voice),
		))
	}

	fn stop_stale_ecs_voices(&mut self, seen: &[(Entity, SpatialAudioSource)]) {
		let stale: Vec<(Entity, OutputVoiceId)> = self
			.entity_voices
			.iter()
			.filter(|(entity, _)| !seen.iter().any(|(seen_entity, _)| seen_entity == *entity))
			.map(|(&entity, &voice)| (entity, voice))
			.collect();

		for (entity, voice) in stale {
			self.stop_voice(voice);
			self.entity_voices.remove(&entity);
			self.entity_paused.remove(&entity);
		}
	}

	fn allocate_slot(&mut self) -> usize {
		for offset in 0..MAX_OUTPUT_VOICES {
			let candidate = (self.next_slot + offset) % MAX_OUTPUT_VOICES;

			if !self.telemetry.voice_active[candidate].load(Ordering::Acquire) {
				self.next_slot = (candidate + 1) % MAX_OUTPUT_VOICES;

				return candidate;
			}
		}

		let stolen = self.next_slot;
		self.next_slot = (stolen + 1) % MAX_OUTPUT_VOICES;
		stolen
	}

	fn send(&mut self, command: OutputCommand) {
		match &mut self.backend {
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			OutputBackend::Desktop { queues, .. } => queues.push(command),
			#[cfg(all(target_arch = "wasm32", feature = "web"))]
			OutputBackend::Web { core, .. } => core.apply_command(command),
			OutputBackend::Silent { core, .. } => core.apply_command(command),
		}
	}
}

/// Plugin installing [`AudioPlugin`] together with a live [`AudioOutput`]
/// resource synced automatically every frame.
///
/// When no system audio device exists (such as in headless CI), logs one
/// warning once and runs cleanly in silence.
#[derive(Debug, Default, Clone, Copy)]
pub struct AudioOutputPlugin;

impl GamePlugin for AudioOutputPlugin {
	fn build(&self, app: &mut GameApp) {
		AudioPlugin.build(app);
		let output = AudioOutput::open();
		let rate = output.sample_rate();

		if let Some(mixer) = app.world_mut().get_mut::<AudioMixer>() {
			mixer.sample_rate = rate;
		}

		app.insert_resource(output);
	}
}
