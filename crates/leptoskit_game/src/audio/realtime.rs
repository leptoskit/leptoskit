//! Lock-free real-time stereo mixer core and atomic telemetry shared between
//! the desktop `cpal` callback, browser Web Audio scheduler, and offline tests.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use glam::Vec3;

use super::AudioClip;
use super::AudioListener;
use super::MixContext;
use super::PAUSE_FADE_SECS;
use super::SpatialAudioSource;
use super::mix_single_source;
use super::step_pause_envelope;

/// Simultaneous real-time output voices supported without heap allocations.
pub const MAX_OUTPUT_VOICES: usize = 64;
/// Maximum clips addressable by the lock-free output engine.
const MAX_OUTPUT_CLIPS: usize = 512;
const MIN_SAMPLE_RATE: u32 = 8_000;
/// Lock-free command queue depth between game thread and audio callback.
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
const COMMAND_CAPACITY: usize = 512;
/// Retired clip queue depth so `Arc<AudioClip>` is never dropped in callbacks.
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
const RETIRED_CAPACITY: usize = 128;

/// Generational handle to a voice playing on [`super::AudioOutput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputVoiceId {
	slot: u16,
	generation: u32,
}

impl OutputVoiceId {
	#[inline]
	pub(crate) const fn new(slot: usize, generation: u32) -> Self {
		Self {
			slot: slot as u16,
			generation,
		}
	}

	#[inline]
	pub(crate) const fn slot(self) -> usize {
		self.slot as usize
	}

	#[inline]
	pub(crate) const fn generation(self) -> u32 {
		self.generation
	}
}

/// Commands dispatched from the game thread to [`RealtimeCore`].
pub(crate) enum OutputCommand {
	RegisterClip {
		id: u32,
		clip: Arc<AudioClip>,
	},
	SetListener(AudioListener),
	SetMasterGain(f32),
	SetMasterPaused(bool),
	StartVoice {
		slot: usize,
		generation: u32,
		source: SpatialAudioSource,
	},
	UpdateVoice {
		slot: usize,
		generation: u32,
		position: Vec3,
		velocity: Vec3,
		gain: f32,
		pitch: f32,
	},
	SetVoicePaused {
		slot: usize,
		generation: u32,
		paused: bool,
	},
	StopVoice {
		slot: usize,
		generation: u32,
	},
	StopAll,
}

/// Lock-free telemetry shared from the audio callback back to the game thread.
pub(crate) struct OutputTelemetry {
	pub played_frames: AtomicU64,
	pub latency_frames: AtomicU32,
	pub callback_frames: AtomicU32,
	pub silenced: AtomicBool,
	pub voice_generation: [AtomicU32; MAX_OUTPUT_VOICES],
	pub voice_active: [AtomicBool; MAX_OUTPUT_VOICES],
	pub voice_heard_cursor_bits: [AtomicU64; MAX_OUTPUT_VOICES],
	pub voice_heard_secs_bits: [AtomicU64; MAX_OUTPUT_VOICES],
	pub voice_mix_cursor_bits: [AtomicU64; MAX_OUTPUT_VOICES],
}

impl OutputTelemetry {
	pub(crate) fn new() -> Self {
		Self {
			played_frames: AtomicU64::new(0),
			latency_frames: AtomicU32::new(0),
			callback_frames: AtomicU32::new(0),
			silenced: AtomicBool::new(false),
			voice_generation: std::array::from_fn(|_| AtomicU32::new(0)),
			voice_active: std::array::from_fn(|_| AtomicBool::new(false)),
			voice_heard_cursor_bits: std::array::from_fn(|_| AtomicU64::new(0)),
			voice_heard_secs_bits: std::array::from_fn(|_| AtomicU64::new(0)),
			voice_mix_cursor_bits: std::array::from_fn(|_| AtomicU64::new(0)),
		}
	}

	pub(crate) fn matches(&self, id: OutputVoiceId) -> bool {
		let slot = id.slot();
		slot < MAX_OUTPUT_VOICES
			&& self.voice_generation[slot].load(Ordering::Acquire) == id.generation()
	}
}

/// Control-thread ends of the lock-free queues to [`RealtimeCore`].
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
pub(crate) struct RealtimeQueues {
	commands: rtrb::Producer<OutputCommand>,
	retired: rtrb::Consumer<Arc<AudioClip>>,
}

#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
impl RealtimeQueues {
	pub(crate) fn push(&mut self, command: OutputCommand) {
		self.drain_retired();
		let _ = self.commands.push(command);
	}

	fn drain_retired(&mut self) {
		while self.retired.pop().is_ok() {}
	}
}

struct ActiveSlot {
	generation: u32,
	source: SpatialAudioSource,
}

/// Allocation-free real-time stereo mixer executed inside the audio callback
/// (or pumped directly in Web Audio and offline tests).
pub(crate) struct RealtimeCore {
	sample_rate: u32,
	listener: AudioListener,
	master_gain: f32,
	master_paused: bool,
	master_pause_env: f32,
	last_master: [f32; 2],
	clips: Box<[Option<Arc<AudioClip>>]>,
	voices: Box<[Option<ActiveSlot>]>,
	#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
	commands: Option<rtrb::Consumer<OutputCommand>>,
	#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
	retired: Option<rtrb::Producer<Arc<AudioClip>>>,
	telemetry: Arc<OutputTelemetry>,
}

/// Creates a live [`RealtimeCore`] wired to lock-free `rtrb` queues.
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
pub(crate) fn build_realtime_core(
	sample_rate: u32,
) -> (RealtimeCore, RealtimeQueues, Arc<OutputTelemetry>) {
	let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(COMMAND_CAPACITY);
	let (ret_tx, ret_rx) = rtrb::RingBuffer::new(RETIRED_CAPACITY);
	let telemetry = Arc::new(OutputTelemetry::new());
	let core = RealtimeCore {
		sample_rate: sample_rate.max(MIN_SAMPLE_RATE),
		listener: AudioListener::default(),
		master_gain: 1.0,
		master_paused: false,
		master_pause_env: 1.0,
		last_master: [0.0; 2],
		clips: vec![None; MAX_OUTPUT_CLIPS].into_boxed_slice(),
		voices: (0..MAX_OUTPUT_VOICES).map(|_| None).collect(),
		commands: Some(cmd_rx),
		retired: Some(ret_tx),
		telemetry: Arc::clone(&telemetry),
	};
	let queues = RealtimeQueues {
		commands: cmd_tx,
		retired: ret_rx,
	};

	(core, queues, telemetry)
}

pub(crate) fn build_direct_core(sample_rate: u32) -> (RealtimeCore, Arc<OutputTelemetry>) {
	let telemetry = Arc::new(OutputTelemetry::new());
	let core = RealtimeCore {
		sample_rate: sample_rate.max(MIN_SAMPLE_RATE),
		listener: AudioListener::default(),
		master_gain: 1.0,
		master_paused: false,
		master_pause_env: 1.0,
		last_master: [0.0; 2],
		clips: vec![None; MAX_OUTPUT_CLIPS].into_boxed_slice(),
		voices: (0..MAX_OUTPUT_VOICES).map(|_| None).collect(),
		#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
		commands: None,
		#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
		retired: None,
		telemetry: Arc::clone(&telemetry),
	};

	(core, telemetry)
}

impl RealtimeCore {
	/// Applies one command directly (used by single-threaded Web / offline modes).
	pub(crate) fn apply_command(&mut self, command: OutputCommand) {
		match command {
			OutputCommand::RegisterClip { id, clip } => self.register_clip(id, clip),
			OutputCommand::SetListener(listener) => self.listener = listener,
			OutputCommand::SetMasterGain(gain) => self.master_gain = gain.max(0.0),
			OutputCommand::SetMasterPaused(paused) => self.master_paused = paused,
			OutputCommand::StartVoice {
				slot,
				generation,
				source,
			} => self.start_voice(slot, generation, source),
			OutputCommand::UpdateVoice {
				slot,
				generation,
				position,
				velocity,
				gain,
				pitch,
			} => self.update_voice(slot, generation, position, velocity, gain, pitch),
			OutputCommand::SetVoicePaused {
				slot,
				generation,
				paused,
			} => self.set_voice_paused(slot, generation, paused),
			OutputCommand::StopVoice { slot, generation } => self.stop_voice(slot, generation),
			OutputCommand::StopAll => self.stop_all(),
		}
	}

	/// Rewinds every voice's mix-ahead cursor to its heard cursor (used when
	/// cancelling lookahead buffers on Web pause so resume stays exact).
	#[cfg(all(target_arch = "wasm32", feature = "web"))]
	pub(crate) fn snap_cursors_to_heard(&mut self) {
		for entry in self.voices.iter_mut().flatten() {
			entry.source.cursor = entry.source.heard_cursor;
		}
	}

	fn register_clip(&mut self, id: u32, clip: Arc<AudioClip>) {
		let idx = id as usize;

		if idx >= self.clips.len() {
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			self.retire_clip(clip);
			#[cfg(not(all(not(target_arch = "wasm32"), not(target_env = "ohos"))))]
			drop(clip);

			return;
		}

		if let Some(old) = self.clips[idx].replace(clip) {
			#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
			self.retire_clip(old);
			#[cfg(not(all(not(target_arch = "wasm32"), not(target_env = "ohos"))))]
			drop(old);
		}
	}

	#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
	fn retire_clip(&mut self, clip: Arc<AudioClip>) {
		if let Some(retired) = &mut self.retired {
			let _ = retired.push(clip);
			return;
		}

		drop(clip);
	}

	fn start_voice(&mut self, slot: usize, generation: u32, source: SpatialAudioSource) {
		if slot >= self.voices.len() {
			return;
		}

		self.voices[slot] = Some(ActiveSlot { generation, source });
		self.telemetry.voice_generation[slot].store(generation, Ordering::Release);
		publish_voice_telemetry(&self.telemetry, slot, &source);
	}

	fn update_voice(
		&mut self,
		slot: usize,
		generation: u32,
		position: Vec3,
		velocity: Vec3,
		gain: f32,
		pitch: f32,
	) {
		if let Some(active) = self.voices.get_mut(slot).and_then(Option::as_mut)
			&& active.generation == generation
		{
			active.source.position = position;
			active.source.velocity = velocity;
			active.source.gain = gain;
			active.source.pitch = pitch;
		}
	}

	fn set_voice_paused(&mut self, slot: usize, generation: u32, paused: bool) {
		if let Some(active) = self.voices.get_mut(slot).and_then(Option::as_mut)
			&& active.generation == generation
		{
			if paused {
				active.source.pause();
			} else {
				active.source.resume();
			}
		}
	}

	fn stop_voice(&mut self, slot: usize, generation: u32) {
		if let Some(active) = self.voices.get(slot).and_then(Option::as_ref)
			&& active.generation == generation
		{
			self.voices[slot] = None;
			self.telemetry.voice_active[slot].store(false, Ordering::Release);
		}
	}

	fn stop_all(&mut self) {
		for (slot, entry) in self.voices.iter_mut().enumerate() {
			*entry = None;
			self.telemetry.voice_active[slot].store(false, Ordering::Release);
		}
	}

	#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
	fn drain_commands(&mut self) {
		if self.commands.is_some() {
			while let Some(command) = self.commands.as_mut().and_then(|rx| rx.pop().ok()) {
				self.apply_command(command);
			}
		}
	}

	/// Renders `out_stereo` (`[L0, R0, ...]`) using zero heap allocations and
	/// updates atomic telemetry with `latency_frames`.
	pub(crate) fn render_stereo(&mut self, out_stereo: &mut [f32], latency_frames: u32) {
		#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
		self.drain_commands();

		out_stereo.fill(0.0);
		let frames = out_stereo.len() / 2;

		if frames == 0 {
			return;
		}

		self.telemetry
			.latency_frames
			.store(latency_frames, Ordering::Relaxed);
		self.telemetry
			.callback_frames
			.store(frames as u32, Ordering::Relaxed);

		if self.master_paused {
			self.render_master_paused(out_stereo, frames);
			self.telemetry
				.played_frames
				.fetch_add(frames as u64, Ordering::Relaxed);

			return;
		}

		self.telemetry.silenced.store(false, Ordering::Release);
		self.mix_all_voices(out_stereo, frames, latency_frames);
		self.apply_master_bus(out_stereo);
		self.telemetry
			.played_frames
			.fetch_add(frames as u64, Ordering::Relaxed);
	}

	fn render_master_paused(&mut self, out_stereo: &mut [f32], frames: usize) {
		let step = 1.0 / (PAUSE_FADE_SECS * self.sample_rate as f32).max(1.0);

		for pair in out_stereo[..frames * 2].as_chunks_mut::<2>().0 {
			let env = step_pause_envelope(&mut self.master_pause_env, true, step);
			pair[0] = self.last_master[0] * env;
			pair[1] = self.last_master[1] * env;
		}

		if self.master_pause_env <= 0.0 {
			self.last_master = [0.0; 2];
			self.telemetry.silenced.store(true, Ordering::Release);
		}
	}

	fn mix_all_voices(&mut self, out_stereo: &mut [f32], frames: usize, latency_frames: u32) {
		let ctx = MixContext {
			listener: &self.listener,
			output_sample_rate: self.sample_rate,
			latency_frames,
		};

		for (slot, entry) in self.voices.iter_mut().enumerate() {
			let Some(active) = entry.as_mut() else {
				continue;
			};
			let clip_idx = active.source.clip.0 as usize;
			let Some(clip) = self.clips.get(clip_idx).and_then(Option::as_deref) else {
				continue;
			};

			mix_single_source(ctx, clip, &mut active.source, out_stereo, frames);
			publish_voice_telemetry(&self.telemetry, slot, &active.source);

			if !active.source.playing {
				*entry = None;
			}
		}
	}

	fn apply_master_bus(&mut self, out_stereo: &mut [f32]) {
		let master = self.master_gain.max(0.0);
		let step = 1.0 / (PAUSE_FADE_SECS * self.sample_rate as f32).max(1.0);

		for pair in out_stereo.as_chunks_mut::<2>().0 {
			let env = step_pause_envelope(&mut self.master_pause_env, false, step);
			let gain = master * env;
			pair[0] = (pair[0] * gain).tanh();
			pair[1] = (pair[1] * gain).tanh();
			self.last_master = *pair;
		}
	}
}

fn publish_voice_telemetry(telemetry: &OutputTelemetry, slot: usize, source: &SpatialAudioSource) {
	telemetry.voice_heard_cursor_bits[slot]
		.store(source.heard_cursor_samples().to_bits(), Ordering::Relaxed);
	telemetry.voice_heard_secs_bits[slot].store(source.heard_secs().to_bits(), Ordering::Relaxed);
	telemetry.voice_mix_cursor_bits[slot].store(source.cursor.to_bits(), Ordering::Relaxed);
	telemetry.voice_active[slot].store(source.playing, Ordering::Release);
}
