//! Desktop live audio output stream via `cpal`.
//!
//! Owns the platform `cpal::Stream` on a dedicated control thread and feeds it
//! from [`super::output::RealtimeCore`] inside the real-time audio callback
//! without locks or heap allocations.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use cpal::FromSample;
use cpal::SampleFormat;
use cpal::SizedSample;
use cpal::StreamConfig;
use cpal::traits::DeviceTrait;
use cpal::traits::HostTrait;
use cpal::traits::StreamTrait;

use super::AudioError;
use super::realtime::OutputTelemetry;
use super::realtime::RealtimeCore;
use super::realtime::RealtimeQueues;
use super::realtime::build_realtime_core;

/// Maximum stereo frames converted per scratch chunk for integer sample formats.
const SCRATCH_FRAMES: usize = 4_096;

type ReadyPayload = (u32, String, RealtimeQueues, Arc<OutputTelemetry>);
type ReadyResult = Result<ReadyPayload, AudioError>;
type StartedStream = (cpal::Stream, ReadyPayload);

/// Metadata reported when opening a desktop audio stream succeeds.
pub(crate) struct OpenedDesktopStream {
	pub sample_rate: u32,
	pub device_name: String,
	pub queues: RealtimeQueues,
	pub telemetry: Arc<OutputTelemetry>,
	pub stream: DesktopStream,
}

/// Handle keeping the `cpal` background thread and output stream alive.
pub(crate) struct DesktopStream {
	shutdown: mpsc::Sender<()>,
	lost: Arc<AtomicBool>,
}

impl DesktopStream {
	#[must_use]
	pub(crate) fn is_lost(&self) -> bool {
		self.lost.load(Ordering::Acquire)
	}
}

impl Drop for DesktopStream {
	fn drop(&mut self) {
		let _ = self.shutdown.send(());
	}
}

/// Attempts to open the system's default audio output device and start live
/// stereo mixing on it.
pub(crate) fn open_desktop_stream() -> Result<OpenedDesktopStream, AudioError> {
	let (shutdown, stop_rx) = mpsc::channel::<()>();
	let (ready_tx, ready_rx) = mpsc::sync_channel::<ReadyResult>(1);
	let lost = Arc::new(AtomicBool::new(false));
	let lost_flag = Arc::clone(&lost);

	std::thread::Builder::new()
		.name("leptoskit-game-audio".to_owned())
		.spawn(move || serve_stream(lost_flag, &ready_tx, &stop_rx))
		.map_err(|error| AudioError::OutputStream(error.to_string()))?;

	let (sample_rate, device_name, queues, telemetry) = ready_rx
		.recv()
		.map_err(|error| AudioError::OutputStream(error.to_string()))??;

	Ok(OpenedDesktopStream {
		sample_rate,
		device_name,
		queues,
		telemetry,
		stream: DesktopStream { shutdown, lost },
	})
}

fn serve_stream(
	lost: Arc<AtomicBool>,
	ready: &mpsc::SyncSender<ReadyResult>,
	stop_rx: &mpsc::Receiver<()>,
) {
	match start_cpal_stream(lost) {
		Ok((stream, payload)) => {
			if ready.send(Ok(payload)).is_ok() {
				let _ = stop_rx.recv();
			}

			drop(stream);
		}
		Err(error) => {
			let _ = ready.send(Err(error));
		}
	}
}

fn start_cpal_stream(lost: Arc<AtomicBool>) -> Result<StartedStream, AudioError> {
	let host = cpal::default_host();
	let device = host
		.default_output_device()
		.ok_or(AudioError::NoOutputDevice)?;
	let device_name = device
		.description()
		.map_or_else(|_| device.to_string(), |desc| desc.name().to_owned());
	let (config, format) = default_config(&device)?;
	let sample_rate = config.sample_rate;
	let (core, queues, telemetry) = build_realtime_core(sample_rate);

	let stream = match format {
		SampleFormat::F32 => build_f32_stream(&device, &config, core, lost),
		SampleFormat::I16 => build_converted_stream::<i16>(&device, &config, core, lost),
		SampleFormat::U16 => build_converted_stream::<u16>(&device, &config, core, lost),
		SampleFormat::I32 => build_converted_stream::<i32>(&device, &config, core, lost),
		other => Err(AudioError::OutputStream(format!(
			"unsupported device sample format: {other:?}"
		))),
	}?;

	stream
		.play()
		.map_err(|error| AudioError::OutputStream(error.to_string()))?;
	Ok((stream, (sample_rate, device_name, queues, telemetry)))
}

fn default_config(device: &cpal::Device) -> Result<(StreamConfig, SampleFormat), AudioError> {
	if cfg!(target_os = "android") {
		return Ok((
			StreamConfig {
				channels: 2,
				sample_rate: 48_000,
				buffer_size: cpal::BufferSize::Default,
			},
			SampleFormat::F32,
		));
	}

	let supported = device
		.default_output_config()
		.map_err(|_| AudioError::NoOutputDevice)?;
	Ok((supported.config(), supported.sample_format()))
}

fn on_stream_error(lost: Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
	move |error| {
		if matches!(
			error.kind(),
			cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
		) {
			lost.store(true, Ordering::Release);
		}
	}
}

fn callback_latency_frames(
	info: &cpal::OutputCallbackInfo,
	sample_rate: u32,
	buffer_frames: usize,
) -> u32 {
	let ts = info.timestamp();
	let duration = ts.playback.saturating_duration_since(ts.callback);
	let reported = (duration.as_secs_f64() * f64::from(sample_rate)).round() as u32;

	if reported > 0 {
		reported
	} else {
		buffer_frames as u32
	}
}

fn build_f32_stream(
	device: &cpal::Device,
	config: &StreamConfig,
	mut core: RealtimeCore,
	lost: Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError> {
	let channels = usize::from(config.channels).max(1);
	let sample_rate = config.sample_rate;
	let mut stereo_scratch = vec![0.0_f32; SCRATCH_FRAMES * 2];

	device
		.build_output_stream(
			*config,
			move |output: &mut [f32], info: &cpal::OutputCallbackInfo| {
				let total_frames = output.len() / channels;
				let latency = callback_latency_frames(info, sample_rate, total_frames);
				render_channels_f32(&mut core, output, channels, latency, &mut stereo_scratch);
			},
			on_stream_error(lost),
			None,
		)
		.map_err(|error| AudioError::OutputStream(error.to_string()))
}

fn build_converted_stream<T>(
	device: &cpal::Device,
	config: &StreamConfig,
	mut core: RealtimeCore,
	lost: Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError>
where
	T: SizedSample + FromSample<f32>,
{
	let channels = usize::from(config.channels).max(1);
	let sample_rate = config.sample_rate;
	let mut stereo_scratch = vec![0.0_f32; SCRATCH_FRAMES * 2];

	device
		.build_output_stream(
			*config,
			move |output: &mut [T], info: &cpal::OutputCallbackInfo| {
				let total_frames = output.len() / channels;
				let latency = callback_latency_frames(info, sample_rate, total_frames);
				render_channels_converted(
					&mut core,
					output,
					channels,
					latency,
					&mut stereo_scratch,
				);
			},
			on_stream_error(lost),
			None,
		)
		.map_err(|error| AudioError::OutputStream(error.to_string()))
}

fn render_channels_f32(
	core: &mut RealtimeCore,
	output: &mut [f32],
	channels: usize,
	latency_frames: u32,
	stereo_scratch: &mut [f32],
) {
	if channels == 2 {
		core.render_stereo(output, latency_frames);
		return;
	}

	let max_frames = stereo_scratch.len() / 2;

	for chunk in output.chunks_mut(max_frames * channels) {
		let frames = chunk.len() / channels;
		let stereo = &mut stereo_scratch[..frames * 2];
		core.render_stereo(stereo, latency_frames);
		spread_stereo(stereo, chunk, channels);
	}
}

fn render_channels_converted<T: SizedSample + FromSample<f32>>(
	core: &mut RealtimeCore,
	output: &mut [T],
	channels: usize,
	latency_frames: u32,
	stereo_scratch: &mut [f32],
) {
	let max_frames = stereo_scratch.len() / 2;

	for chunk in output.chunks_mut(max_frames * channels) {
		let frames = chunk.len() / channels;
		let stereo = &mut stereo_scratch[..frames * 2];
		core.render_stereo(stereo, latency_frames);
		spread_stereo_converted(stereo, chunk, channels);
	}
}

fn spread_stereo(stereo: &[f32], output: &mut [f32], channels: usize) {
	for (frame, pair) in output
		.chunks_exact_mut(channels)
		.zip(stereo.as_chunks::<2>().0)
	{
		if channels == 1 {
			frame[0] = f32::midpoint(pair[0], pair[1]);
		} else {
			frame[0] = pair[0];
			frame[1] = pair[1];
			frame[2..].fill(0.0);
		}
	}
}

fn spread_stereo_converted<T: SizedSample + FromSample<f32>>(
	stereo: &[f32],
	output: &mut [T],
	channels: usize,
) {
	for (frame, pair) in output
		.chunks_exact_mut(channels)
		.zip(stereo.as_chunks::<2>().0)
	{
		if channels == 1 {
			frame[0] = T::from_sample(f32::midpoint(pair[0], pair[1]));
		} else {
			frame[0] = T::from_sample(pair[0]);
			frame[1] = T::from_sample(pair[1]);

			for extra in &mut frame[2..] {
				*extra = T::from_sample(0.0);
			}
		}
	}
}
