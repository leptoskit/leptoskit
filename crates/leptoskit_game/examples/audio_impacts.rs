//! Concise desktop / headless audio example & benchmark for Slice 5a + Milestone E5.
//!
//! Run headless metrics (works with default features, zero extra deps):
//!   `cargo run --release -p leptoskit_game --example audio_impacts`
//!
//! Run with live audio output + device latency measurement:
//!   `cargo run --release -p leptoskit_game --features audio --example audio_impacts`
//!
//! Add `--audible` (with `--features audio`) to play Wood, Clay, Stone, and
//! Metal impacts at Light, Medium, and Hard strengths through your speakers.

use std::f32::consts::TAU;
use std::time::Instant;

use glam::Vec3;
use leptoskit_game::AudioMixer;
use leptoskit_game::ImpactMaterial;
use leptoskit_game::ImpactStrength;
use leptoskit_game::synthesize_impact;

const SAMPLE_RATE: u32 = 48_000;
const FRAME_FRAMES: usize = 800; // 16.67 ms (60 Hz frame) at 48 kHz
const BENCH_FRAMES: usize = 600;
const TRIGGER_STRIDE: usize = 6;
const DFT_WINDOW: usize = 4_096;
const DFT_BINS: usize = 160;
const DFT_BIN_HZ: f32 = 50.0;
const ENERGY_90_RATIO: f64 = 0.90;
const ZERO_EPSILON: f64 = 1.0e-12;
const MS_PER_SEC: f64 = 1_000.0;
const US_PER_SEC: f64 = 1_000_000.0;

#[cfg(feature = "audio")]
const AUDIBLE_GAIN: f32 = 0.8;
#[cfg(feature = "audio")]
const DEMO_STEP_MS: u64 = 320;
#[cfg(feature = "audio")]
const CALLBACK_TIMEOUT_SECS: u64 = 2;
#[cfg(feature = "audio")]
const POLL_MS: u64 = 2;
#[cfg(feature = "audio")]
const TRIGGER_POLL_US: u64 = 250;

fn rms(samples: &[f32]) -> f32 {
	let sum_sq: f64 = samples
		.iter()
		.map(|&sample| f64::from(sample) * f64::from(sample))
		.sum();
	(sum_sq / samples.len().max(1) as f64).sqrt() as f32
}

fn peak(samples: &[f32]) -> f32 {
	samples
		.iter()
		.fold(0.0_f32, |acc, &sample| acc.max(sample.abs()))
}

fn goertzel(samples: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
	let omega = TAU * freq_hz / sample_rate;
	let coeff = 2.0 * omega.cos();
	let (mut prev_one, mut prev_two) = (0.0_f32, 0.0_f32);

	for &sample in samples {
		let current = sample + coeff * prev_one - prev_two;
		prev_two = prev_one;
		prev_one = current;
	}

	(prev_one * prev_one + prev_two * prev_two - coeff * prev_one * prev_two)
		.max(0.0)
		.sqrt()
}

fn spectral_centroid_hz(samples: &[f32], sample_rate: u32) -> f32 {
	let slice = &samples[..samples.len().min(DFT_WINDOW)];
	let (mut weighted, mut total_mag) = (0.0_f64, 0.0_f64);

	for bin in 1..=DFT_BINS {
		let freq = bin as f32 * DFT_BIN_HZ;
		let mag = goertzel(slice, freq, sample_rate as f32);
		weighted += f64::from(freq) * f64::from(mag);
		total_mag += f64::from(mag);
	}

	if total_mag > ZERO_EPSILON {
		(weighted / total_mag) as f32
	} else {
		0.0
	}
}

fn energy_90_ms(samples: &[f32], sample_rate: u32) -> f32 {
	let total: f64 = samples
		.iter()
		.map(|&sample| f64::from(sample) * f64::from(sample))
		.sum();
	let target = total * ENERGY_90_RATIO;
	let mut acc = 0.0_f64;

	for (index, &sample) in samples.iter().enumerate() {
		acc += f64::from(sample) * f64::from(sample);

		if acc >= target {
			return (index as f64 / f64::from(sample_rate) * MS_PER_SEC) as f32;
		}
	}

	(samples.len() as f64 / f64::from(sample_rate) * MS_PER_SEC) as f32
}

fn print_material_table() {
	println!("=== Material Signatures (Medium strength, 48 kHz) ===");
	println!(
		"{:<8} {:>10} {:>8} {:>8} {:>10}",
		"Material", "Centroid", "RMS", "Peak", "T90 (ms)"
	);

	for mat in ImpactMaterial::ALL {
		let clip = synthesize_impact(mat, mat, ImpactStrength::MEDIUM, SAMPLE_RATE);
		println!(
			"{:<8} {:>7.0} Hz {:>8.4} {:>8.4} {:>8.1} ms",
			format!("{mat:?}"),
			spectral_centroid_hz(&clip.samples, SAMPLE_RATE),
			rms(&clip.samples),
			peak(&clip.samples),
			energy_90_ms(&clip.samples, SAMPLE_RATE),
		);
	}

	println!("\n=== Strength Separation (Light / Medium / Hard) ===");
	for mat in [
		ImpactMaterial::Wood,
		ImpactMaterial::Clay,
		ImpactMaterial::Stone,
		ImpactMaterial::Metal,
	] {
		let light = synthesize_impact(mat, mat, ImpactStrength::LIGHT, SAMPLE_RATE);
		let medium = synthesize_impact(mat, mat, ImpactStrength::MEDIUM, SAMPLE_RATE);
		let hard = synthesize_impact(mat, mat, ImpactStrength::HARD, SAMPLE_RATE);
		println!(
			"{:<6} | RMS: {:.4} / {:.4} / {:.4} | Centroid: {:4.0} / {:4.0} / {:4.0} Hz",
			format!("{mat:?}"),
			rms(&light.samples),
			rms(&medium.samples),
			rms(&hard.samples),
			spectral_centroid_hz(&light.samples, SAMPLE_RATE),
			spectral_centroid_hz(&medium.samples, SAMPLE_RATE),
			spectral_centroid_hz(&hard.samples, SAMPLE_RATE),
		);
	}
}

fn benchmark_cpu_overhead() {
	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	let prewarm_start = Instant::now();
	mixer.prewarm_impacts();
	let prewarm_ms = prewarm_start.elapsed().as_secs_f64() * MS_PER_SEC;

	let mut stereo = vec![0.0_f32; FRAME_FRAMES * 2];
	let start = Instant::now();

	for frame in 0..BENCH_FRAMES {
		if frame % TRIGGER_STRIDE == 0 {
			let first = ImpactMaterial::ALL[frame % ImpactMaterial::ALL.len()];
			let second = ImpactMaterial::ALL[(frame + 2) % ImpactMaterial::ALL.len()];
			mixer.play_impact(
				first,
				second,
				ImpactStrength::MEDIUM,
				Vec3::new(2.0, 0.0, -1.5),
			);
		}

		mixer.mix_impacts_stereo(&mut stereo);
	}

	let total_us = start.elapsed().as_secs_f64() * US_PER_SEC;
	let per_frame_us = total_us / BENCH_FRAMES as f64;
	println!("\n=== CPU Overhead ===");
	println!("Prewarm all 28x5 impact clips : {prewarm_ms:.2} ms");
	println!(
		"Steady-state mix + triggers   : {per_frame_us:.2} us / 60 Hz frame ({FRAME_FRAMES} stereo frames)"
	);
}

/// Opens the live audio device (or reports headless fallback) and measures
/// trigger-to-callback latency and reported hardware DAC latency.
#[cfg(feature = "audio")]
fn measure_live_output(audible: bool) {
	use std::time::Duration;

	use leptoskit_game::AudioOutput;

	println!("\n=== Live Audio Output ===");
	let mut output = AudioOutput::open();

	if output.is_silent_fallback() {
		println!("Device                        : none (headless silent fallback)");

		return;
	}

	let mut mixer = AudioMixer::new(output.sample_rate());
	mixer.prewarm_impacts();
	output.set_master_gain(if audible { AUDIBLE_GAIN } else { 0.0 });

	let deadline = Instant::now() + Duration::from_secs(CALLBACK_TIMEOUT_SECS);
	wait_for_callback(&output, 0, deadline, Duration::from_millis(POLL_MS));

	let trigger_start = Instant::now();
	let frames_before = output.played_frames();
	let _ = output.play_impact(
		&mut mixer,
		ImpactMaterial::Wood,
		ImpactMaterial::Stone,
		ImpactStrength::HARD,
		Vec3::new(1.5, 0.0, -1.0),
	);
	wait_for_callback(
		&output,
		frames_before,
		deadline,
		Duration::from_micros(TRIGGER_POLL_US),
	);

	let trigger_to_cb_ms = trigger_start.elapsed().as_secs_f64() * MS_PER_SEC;
	let hw_latency_ms = output.latency().as_secs_f64() * MS_PER_SEC;
	println!(
		"Device                        : {} @ {} Hz",
		output.device_name().unwrap_or("unknown"),
		output.sample_rate()
	);
	println!(
		"Callback buffer               : {} frames",
		output.callback_buffer_frames()
	);
	println!(
		"Hardware playback latency     : {hw_latency_ms:.2} ms ({} frames)",
		output.latency_frames()
	);
	println!("Trigger-to-callback latency   : {trigger_to_cb_ms:.2} ms");

	if audible {
		play_audible_demo(&mut output, &mut mixer);
	}
}

#[cfg(feature = "audio")]
fn wait_for_callback(
	output: &leptoskit_game::AudioOutput,
	baseline: u64,
	deadline: Instant,
	step: std::time::Duration,
) {
	while output.played_frames() == baseline && Instant::now() < deadline {
		std::thread::sleep(step);
	}
}

#[cfg(feature = "audio")]
fn play_audible_demo(output: &mut leptoskit_game::AudioOutput, mixer: &mut AudioMixer) {
	use std::time::Duration;

	for mat in [
		ImpactMaterial::Wood,
		ImpactMaterial::Clay,
		ImpactMaterial::Stone,
		ImpactMaterial::Metal,
	] {
		for strength in [
			ImpactStrength::LIGHT,
			ImpactStrength::MEDIUM,
			ImpactStrength::HARD,
		] {
			let _ = output.play_impact(mixer, mat, mat, strength, Vec3::new(0.0, 0.0, -1.0));
			std::thread::sleep(Duration::from_millis(DEMO_STEP_MS));
		}
	}
}

fn main() {
	let audible = std::env::args().any(|arg| arg == "--audible");
	print_material_table();
	benchmark_cpu_overhead();

	#[cfg(feature = "audio")]
	measure_live_output(audible);

	#[cfg(not(feature = "audio"))]
	let _ = audible;
}
