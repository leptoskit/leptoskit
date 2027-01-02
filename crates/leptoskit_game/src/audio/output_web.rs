//! Browser Web Audio output (`wasm32-unknown-unknown` with `web` + `audio`).
//!
//! Creates a standard `AudioContext` + master `GainNode`, waits cleanly for the
//! first user gesture (`pointerdown`, `keydown`, or `touchend`) before resuming
//! playback, and streams stereo `f32` PCM from [`super::output::RealtimeCore`]
//! via gapless lookahead `AudioBufferSourceNode` chunks.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::AudioBufferSourceNode;
use web_sys::AudioContext;
use web_sys::AudioContextState;
use web_sys::AudioScheduledSourceNode;
use web_sys::Document;
use web_sys::GainNode;

use super::AudioError;
use super::PAUSE_FADE_SECS;
use super::realtime::RealtimeCore;

/// User gesture DOM events permitted to unlock a suspended `AudioContext`.
const UNLOCK_EVENTS: [&str; 3] = ["pointerdown", "keydown", "touchend"];
/// Stereo frames rendered per scheduled Web Audio buffer (~21.3 ms at 48 kHz).
const CHUNK_FRAMES: usize = 1_024;
/// Lookahead horizon in seconds kept queued ahead of `AudioContext::current_time`.
const LOOKAHEAD_SECS: f64 = 0.065;

/// Gesture-unlock listener state detached cleanly once unlocked or dropped.
struct UnlockState {
	context: AudioContext,
	closure: RefCell<Option<Closure<dyn FnMut()>>>,
}

impl Drop for UnlockState {
	fn drop(&mut self) {
		if let (Some(document), Some(closure)) = (document(), self.closure.borrow().as_ref()) {
			toggle_unlock_listeners(&document, closure, false);
		}
	}
}

/// Active Web Audio output scheduler.
pub(crate) struct WebAudioOutput {
	context: AudioContext,
	master_gain: GainNode,
	_unlock: Rc<UnlockState>,
	next_schedule_time: f64,
	scheduled: Vec<(f64, AudioBufferSourceNode)>,
	interleaved: Vec<f32>,
	left: Vec<f32>,
	right: Vec<f32>,
	paused: bool,
}

impl WebAudioOutput {
	/// Creates an `AudioContext` and wires first-user-gesture unlock listeners.
	pub(crate) fn open() -> Result<Self, AudioError> {
		let context = AudioContext::new().map_err(|err| web_err(&err))?;
		let master_gain = context.create_gain().map_err(|err| web_err(&err))?;
		master_gain
			.connect_with_audio_node(&context.destination())
			.map_err(|err| web_err(&err))?;

		let unlock = Rc::new(UnlockState {
			context: context.clone(),
			closure: RefCell::new(None),
		});
		register_unlock_listener(&unlock);

		Ok(Self {
			context,
			master_gain,
			_unlock: unlock,
			next_schedule_time: 0.0,
			scheduled: Vec::with_capacity(8),
			interleaved: vec![0.0; CHUNK_FRAMES * 2],
			left: vec![0.0; CHUNK_FRAMES],
			right: vec![0.0; CHUNK_FRAMES],
			paused: false,
		})
	}

	#[must_use]
	pub(crate) fn sample_rate(&self) -> u32 {
		(self.context.sample_rate().round() as u32).max(8_000)
	}

	/// `true` once the browser has unlocked and started the `AudioContext`.
	#[must_use]
	pub(crate) fn is_unlocked(&self) -> bool {
		self.context.state() == AudioContextState::Running
	}

	/// Estimated end-to-end output latency in frames (browser `baseLatency` +
	/// `outputLatency` + currently queued lookahead buffer).
	#[must_use]
	pub(crate) fn latency_frames(&self) -> u32 {
		let base = read_context_number(&self.context, "baseLatency");
		let output = read_context_number(&self.context, "outputLatency");
		let queued = (self.next_schedule_time - self.context.current_time()).max(0.0);
		let total_secs = base + output + queued;
		(total_secs * f64::from(self.sample_rate())).round() as u32
	}

	/// Smoothly silences within `< 100 ms` and stops future scheduled buffers,
	/// or resumes cleanly from the exact paused position.
	pub(crate) fn set_paused(&mut self, paused: bool) {
		if self.paused == paused {
			return;
		}

		self.paused = paused;
		let now = self.context.current_time();
		let gain = self.master_gain.gain();
		let _ = gain.cancel_scheduled_values(now);
		let _ = gain.set_value_at_time(gain.value(), now);

		if paused {
			let fade_end = now + f64::from(PAUSE_FADE_SECS);
			let _ = gain.linear_ramp_to_value_at_time(0.0, fade_end);
			self.stop_scheduled_at(fade_end);
			self.next_schedule_time = 0.0;
		} else {
			if self.context.state() == AudioContextState::Suspended {
				let _ = self.context.resume();
			}

			let _ = gain.linear_ramp_to_value_at_time(1.0, now + f64::from(PAUSE_FADE_SECS));
			self.next_schedule_time = now;
		}
	}

	/// Mixes and schedules lookahead chunks while the context is unlocked and
	/// unpaused. Does nothing until the first user gesture unlocks audio.
	pub(crate) fn pump(&mut self, core: &mut RealtimeCore) {
		let now = self.context.current_time();
		self.scheduled.retain(|(end, _)| *end > now);

		if !self.is_unlocked() || self.paused {
			return;
		}

		let sr = self.sample_rate();
		let chunk_secs = CHUNK_FRAMES as f64 / f64::from(sr);

		if self.next_schedule_time < now {
			self.next_schedule_time = now;
		}

		while self.next_schedule_time < now + LOOKAHEAD_SECS {
			let latency = self.latency_frames().max(CHUNK_FRAMES as u32);
			core.render_stereo(&mut self.interleaved, latency);

			if self.schedule_chunk(sr, self.next_schedule_time).is_err() {
				break;
			}

			self.next_schedule_time += chunk_secs;
		}
	}

	fn schedule_chunk(&mut self, sample_rate: u32, start_time: f64) -> Result<(), AudioError> {
		for (i, pair) in self.interleaved.as_chunks::<2>().0.iter().enumerate() {
			self.left[i] = pair[0];
			self.right[i] = pair[1];
		}

		let buffer = self
			.context
			.create_buffer(2, CHUNK_FRAMES as u32, sample_rate as f32)
			.map_err(|err| web_err(&err))?;
		buffer
			.copy_to_channel(&self.left, 0)
			.map_err(|err| web_err(&err))?;
		buffer
			.copy_to_channel(&self.right, 1)
			.map_err(|err| web_err(&err))?;

		let node = self
			.context
			.create_buffer_source()
			.map_err(|err| web_err(&err))?;
		node.set_buffer(Some(&buffer));
		node.connect_with_audio_node(&self.master_gain)
			.map_err(|err| web_err(&err))?;
		let scheduled: &AudioScheduledSourceNode = &node;
		scheduled
			.start_with_when(start_time)
			.map_err(|err| web_err(&err))?;

		let end_time = start_time + CHUNK_FRAMES as f64 / f64::from(sample_rate);
		self.scheduled.push((end_time, node));
		Ok(())
	}

	fn stop_scheduled_at(&mut self, end_time: f64) {
		for (_, node) in self.scheduled.drain(..) {
			let scheduled: &AudioScheduledSourceNode = &node;
			let _ = scheduled.stop_with_when(end_time);
		}
	}
}

impl Drop for WebAudioOutput {
	fn drop(&mut self) {
		let now = self.context.current_time();
		self.stop_scheduled_at(now);
		let _ = self.context.close();
	}
}

fn register_unlock_listener(state: &Rc<UnlockState>) {
	if state.context.state() == AudioContextState::Running {
		return;
	}

	let Some(doc) = document() else {
		return;
	};
	let weak = Rc::downgrade(state);
	let closure = Closure::<dyn FnMut()>::new(move || {
		let Some(state) = weak.upgrade() else {
			return;
		};
		let _ = state.context.resume();

		if let (Some(doc), Some(closure)) = (document(), state.closure.borrow().as_ref()) {
			toggle_unlock_listeners(&doc, closure, false);
		}
	});
	toggle_unlock_listeners(&doc, &closure, true);
	*state.closure.borrow_mut() = Some(closure);
}

fn toggle_unlock_listeners(doc: &Document, closure: &Closure<dyn FnMut()>, add: bool) {
	let callback = closure.as_ref().unchecked_ref();

	for event in UNLOCK_EVENTS {
		let _ = if add {
			doc.add_event_listener_with_callback(event, callback)
		} else {
			doc.remove_event_listener_with_callback(event, callback)
		};
	}
}

fn document() -> Option<Document> {
	web_sys::window()?.document()
}

fn read_context_number(context: &AudioContext, prop: &str) -> f64 {
	js_sys::Reflect::get(context, &JsValue::from_str(prop))
		.ok()
		.and_then(|val| val.as_f64())
		.filter(|val| val.is_finite() && *val >= 0.0)
		.unwrap_or(0.0)
}

fn web_err(value: &JsValue) -> AudioError {
	AudioError::WebAudio(format!("{value:?}"))
}
