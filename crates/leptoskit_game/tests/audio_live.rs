//! Live audio output, MP3 / Ogg Vorbis decoding, heard-position tracking, and
//! pause/resume tests (compiled when `--features audio` is enabled).

#![cfg(feature = "audio")]

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use glam::Vec3;
use leptoskit_game::AudioClip;
use leptoskit_game::AudioError;
use leptoskit_game::AudioMixer;
use leptoskit_game::AudioOutput;
use leptoskit_game::AudioOutputPlugin;
use leptoskit_game::GameApp;
use leptoskit_game::ImpactMaterial;
use leptoskit_game::ImpactStrength;
use leptoskit_game::SpatialAudioSource;

const FIXTURE_RATE: u32 = 44_100;
const FIXTURE_MIN_SAMPLES: usize = 9_500;
const FIXTURE_MAX_SAMPLES: usize = 14_500;
const DFT_START: usize = 2_000;
const DFT_END: usize = 8_000;
const LEFT_TONE_HZ: f32 = 440.0;
const RIGHT_TONE_HZ: f32 = 880.0;
const NOISE_FLOOR_HZ: f32 = 660.0;
const MIN_MONO_MAGNITUDE: f32 = 100.0;
const MIN_MONO_SNR: f32 = 10.0;
const MIN_STEREO_MAGNITUDE: f32 = 50.0;
const MIN_STEREO_SNR: f32 = 5.0;

const GARBAGE_BYTE: u8 = 0xA5;
const GARBAGE_LEN: usize = 512;
const MP3_TAIL_TRIM: usize = 12;
const OGG_TAIL_TRIM: usize = 16;

const OUTPUT_RATE: u32 = 48_000;
const SIM_LATENCY_FRAMES: u32 = 1_024;
const IMPACT_LATENCY_FRAMES: u32 = 512;
const BLOCK_FRAMES: usize = 2_048;
const RESUME_FRAMES: usize = 1_024;
const PAUSE_BUDGET_FRAMES: usize = 4_800; // 100 ms at 48 kHz
const SILENCE_SETTLE_FRAMES: usize = 720; // 15 ms at 48 kHz
const RESUME_SETTLE_FRAMES: usize = 512;
const MAX_PAUSE_STEP: f32 = 0.08;
const MAX_RESUME_START: f32 = 0.05;
const MIN_RESUMED_PEAK: f32 = 0.5;
const CURSOR_TOLERANCE: f64 = 1.0e-6;
const FRAME_STEP_SECS: f32 = 1.0 / 60.0;
const CALLBACK_TIMEOUT_SECS: u64 = 2;
const PAUSE_BUDGET_MS: u64 = 100;
const POLL_MILLIS: u64 = 5;
const PAUSE_POLL_MILLIS: u64 = 2;

fn fixture_bytes(name: &str) -> Vec<u8> {
	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("tests/fixtures")
		.join(name);
	std::fs::read(&path).unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn goertzel_magnitude(samples: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
	let omega = TAU * freq_hz / sample_rate;
	let coeff = 2.0 * omega.cos();
	let mut prev_one = 0.0_f32;
	let mut prev_two = 0.0_f32;

	for &sample in samples {
		let current = sample + coeff * prev_one - prev_two;
		prev_two = prev_one;
		prev_one = current;
	}

	(prev_one * prev_one + prev_two * prev_two - coeff * prev_one * prev_two)
		.max(0.0)
		.sqrt()
}

fn peak(samples: &[f32]) -> f32 {
	samples
		.iter()
		.fold(0.0_f32, |acc, &sample| acc.max(sample.abs()))
}

#[test]
fn decodes_mp3_and_ogg_vorbis_with_clean_stereo_downmix() {
	let mp3_mono_bytes = fixture_bytes("tone_440_mono.mp3");
	let mp3_stereo_bytes = fixture_bytes("tone_stereo_440_880.mp3");
	let ogg_stereo_bytes = fixture_bytes("tone_stereo_440_880.ogg");

	let mono_mp3 = AudioClip::from_mp3(&mp3_mono_bytes).expect("valid mono MP3 must decode");
	let stereo_mp3 = AudioClip::from_mp3(&mp3_stereo_bytes).expect("valid stereo MP3 must decode");
	let stereo_ogg = AudioClip::from_ogg(&ogg_stereo_bytes).expect("valid stereo Ogg must decode");
	let auto_mp3 = AudioClip::decode(&mp3_stereo_bytes).expect("auto-probe MP3 must decode");
	let auto_ogg = AudioClip::decode(&ogg_stereo_bytes).expect("auto-probe Ogg must decode");

	assert_eq!(stereo_mp3.samples, auto_mp3.samples);
	assert_eq!(stereo_ogg.samples, auto_ogg.samples);

	for (label, clip) in [
		("mono_mp3", &mono_mp3),
		("stereo_mp3", &stereo_mp3),
		("stereo_ogg", &stereo_ogg),
	] {
		assert_eq!(clip.sample_rate, FIXTURE_RATE, "{label} sample rate");
		assert!(
			(FIXTURE_MIN_SAMPLES..=FIXTURE_MAX_SAMPLES).contains(&clip.samples.len()),
			"{label} sample count {}",
			clip.samples.len()
		);
		assert!(
			clip.samples
				.iter()
				.all(|sample| sample.is_finite() && sample.abs() <= 1.0),
			"{label} must contain finite normalized PCM in [-1.0, 1.0]"
		);
	}

	let rate_f32 = FIXTURE_RATE as f32;
	let mid = &mono_mp3.samples[DFT_START..DFT_END];
	let mag_440 = goertzel_magnitude(mid, LEFT_TONE_HZ, rate_f32);
	let mag_880 = goertzel_magnitude(mid, RIGHT_TONE_HZ, rate_f32);
	assert!(
		mag_440 > MIN_MONO_MAGNITUDE && mag_440 > mag_880 * MIN_MONO_SNR,
		"mono MP3: {mag_440} vs {mag_880}"
	);

	for (label, clip) in [("stereo_mp3", &stereo_mp3), ("stereo_ogg", &stereo_ogg)] {
		let slice = &clip.samples[DFT_START..DFT_END];
		let energy_left = goertzel_magnitude(slice, LEFT_TONE_HZ, rate_f32);
		let energy_right = goertzel_magnitude(slice, RIGHT_TONE_HZ, rate_f32);
		let energy_noise = goertzel_magnitude(slice, NOISE_FLOOR_HZ, rate_f32);
		assert!(
			energy_left > MIN_STEREO_MAGNITUDE
				&& energy_right > MIN_STEREO_MAGNITUDE
				&& energy_left > energy_noise * MIN_STEREO_SNR
				&& energy_right > energy_noise * MIN_STEREO_SNR,
			"{label} stereo downmix must retain both L (440 Hz={energy_left}) and R (880 Hz={energy_right}) over noise ({energy_noise})"
		);
	}
}

#[test]
fn rejects_empty_garbage_corrupt_and_truncated_audio_bytes() {
	assert!(matches!(
		AudioClip::from_mp3(&[]),
		Err(AudioError::EmptyInput)
	));
	assert!(matches!(
		AudioClip::from_ogg(&[]),
		Err(AudioError::EmptyInput)
	));
	assert!(matches!(
		AudioClip::decode(&[]),
		Err(AudioError::EmptyInput)
	));

	let garbage = vec![GARBAGE_BYTE; GARBAGE_LEN];
	assert!(AudioClip::from_mp3(&garbage).is_err());
	assert!(AudioClip::from_ogg(&garbage).is_err());
	assert!(AudioClip::decode(&garbage).is_err());

	let mp3 = fixture_bytes("tone_stereo_440_880.mp3");
	assert!(AudioClip::from_mp3(&mp3[..mp3.len() / 2]).is_err());
	assert!(AudioClip::from_mp3(&mp3[..mp3.len() - MP3_TAIL_TRIM]).is_err());
	assert!(AudioClip::decode(&mp3[..mp3.len() - MP3_TAIL_TRIM]).is_err());

	let ogg = fixture_bytes("tone_stereo_440_880.ogg");
	assert!(AudioClip::from_ogg(&ogg[..ogg.len() / 2]).is_err());
	assert!(AudioClip::from_ogg(&ogg[..ogg.len() - OGG_TAIL_TRIM]).is_err());
	assert!(AudioClip::decode(&ogg[..ogg.len() - OGG_TAIL_TRIM]).is_err());

	let mut bad_ogg = ogg.clone();
	bad_ogg[0] = b'X';
	assert!(AudioClip::from_ogg(&bad_ogg).is_err());

	assert!(AudioClip::from_ogg(&mp3).is_err());
	assert!(AudioClip::from_mp3(&ogg).is_err());
}

#[test]
fn offline_output_tracks_heard_position_and_pauses_within_100ms() {
	let mut output = AudioOutput::open_silent(OUTPUT_RATE);
	let mut mixer = AudioMixer::new(OUTPUT_RATE);
	let clip = std::sync::Arc::new(AudioClip::sine(LEFT_TONE_HZ, 1.0, OUTPUT_RATE));
	let clip_id = mixer.add_clip((*clip).clone());
	output.register_clip(clip_id, clip);

	let voice = output.play_source(SpatialAudioSource::ambient_2d(clip_id).looping(true));
	let mut buf = vec![0.0_f32; BLOCK_FRAMES * 2];
	output.pump_offline(&mut buf, SIM_LATENCY_FRAMES);

	assert!((output.mix_cursor_samples(voice) - BLOCK_FRAMES as f64).abs() < CURSOR_TOLERANCE);
	assert!(
		(output.heard_cursor_samples(voice) - f64::from(SIM_LATENCY_FRAMES)).abs()
			< CURSOR_TOLERANCE
	);
	assert!(
		(output.heard_secs(voice) - (f64::from(SIM_LATENCY_FRAMES) / f64::from(OUTPUT_RATE))).abs()
			< CURSOR_TOLERANCE
	);
	assert!(output.is_voice_active(voice));

	let last_left = buf[buf.len() - 2];
	output.pause();
	let paused_mix = output.mix_cursor_samples(voice);
	let mut pause_buf = vec![0.0_f32; PAUSE_BUDGET_FRAMES * 2];
	output.pump_offline(&mut pause_buf, SIM_LATENCY_FRAMES);

	assert!(output.is_silenced());
	assert_eq!(output.mix_cursor_samples(voice), paused_mix);
	assert!(
		(pause_buf[0] - last_left).abs() < MAX_PAUSE_STEP,
		"pause must not click"
	);
	assert_eq!(peak(&pause_buf[SILENCE_SETTLE_FRAMES * 2..]), 0.0);

	output.resume();
	let mut resume_buf = vec![0.0_f32; RESUME_FRAMES * 2];
	output.pump_offline(&mut resume_buf, SIM_LATENCY_FRAMES);

	assert!(!output.is_silenced());
	assert!(
		(output.mix_cursor_samples(voice) - (paused_mix + RESUME_FRAMES as f64)).abs()
			< CURSOR_TOLERANCE
	);
	assert!(
		resume_buf[0].abs() < MAX_RESUME_START,
		"resume must not click"
	);
	assert!(peak(&resume_buf[RESUME_SETTLE_FRAMES * 2..]) > MIN_RESUMED_PEAK);

	output.stop_all();
	let mut impact_buf = vec![0.0_f32; BLOCK_FRAMES * 2];
	let _ = output.play_impact(
		&mut mixer,
		ImpactMaterial::Wood,
		ImpactMaterial::Metal,
		ImpactStrength::HARD,
		Vec3::new(4.0, 0.0, 0.0),
	);
	output.pump_offline(&mut impact_buf, IMPACT_LATENCY_FRAMES);
	let energy_left: f32 = impact_buf
		.as_chunks::<2>()
		.0
		.iter()
		.map(|pair| pair[0] * pair[0])
		.sum();
	let energy_right: f32 = impact_buf
		.as_chunks::<2>()
		.0
		.iter()
		.map(|pair| pair[1] * pair[1])
		.sum();
	assert!(energy_right > energy_left * 2.0);
}

#[test]
fn live_audio_output_plugin_runs_silently_or_streams_on_device() {
	let mut app = GameApp::new();
	app.add_plugin(AudioOutputPlugin);

	if let Some(mixer) = app.world_mut().get_mut::<AudioMixer>() {
		mixer.master_gain = 0.0;
		let sample_rate = mixer.sample_rate;
		let clip = mixer.add_clip(AudioClip::sine(LEFT_TONE_HZ, 1.0, sample_rate));
		app.world_mut()
			.spawn((SpatialAudioSource::ambient_2d(clip).looping(true),));
	}

	app.update(FRAME_STEP_SECS);
	let is_fallback = app
		.world()
		.get::<AudioOutput>()
		.expect("AudioOutputPlugin installs AudioOutput")
		.is_silent_fallback();

	if is_fallback {
		app.update(FRAME_STEP_SECS);
		assert!(app.world().get::<AudioOutput>().unwrap().played_frames() > 0);

		return;
	}

	let deadline = Instant::now() + Duration::from_secs(CALLBACK_TIMEOUT_SECS);

	while app.world().get::<AudioOutput>().unwrap().played_frames() == 0 {
		assert!(Instant::now() < deadline, "audio callback never fired");
		std::thread::sleep(Duration::from_millis(POLL_MILLIS));
	}

	app.world_mut().get_mut::<AudioMixer>().unwrap().pause();
	let pause_start = Instant::now();
	app.update(FRAME_STEP_SECS);

	while !app.world().get::<AudioOutput>().unwrap().is_silenced() {
		assert!(
			pause_start.elapsed() < Duration::from_millis(PAUSE_BUDGET_MS),
			"live audio pause exceeded 100 ms budget ({:?})",
			pause_start.elapsed()
		);
		std::thread::sleep(Duration::from_millis(PAUSE_POLL_MILLIS));
	}
}
