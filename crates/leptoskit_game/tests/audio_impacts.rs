//! Material impact acoustics (Engine Milestone E5), deterministic offscreen
//! mixing, latency-compensated heard-position tracking, and click-free
//! pause/resume tests. Runs both with `audio` OFF (default) and ON.

use std::f32::consts::TAU;

use glam::Vec3;
use leptoskit_game::AudioClip;
use leptoskit_game::AudioMixer;
use leptoskit_game::ImpactMaterial;
use leptoskit_game::ImpactStrength;
use leptoskit_game::MaterialAcousticProfile;
use leptoskit_game::SpatialAudioSource;
use leptoskit_game::World;
use leptoskit_game::play_impact;
use leptoskit_game::synthesize_impact;

const SAMPLE_RATE: u32 = 48_000;
const DFT_WINDOW_SAMPLES: usize = 4_096;
const DFT_BIN_COUNT: usize = 160;
const DFT_BIN_STEP_HZ: f32 = 50.0;
const ENERGY_THRESHOLD_RATIO: f64 = 0.90;
const MS_PER_SEC: f32 = 1_000.0;
const ZERO_EPSILON: f64 = 1.0e-12;

const TEST_TONE_HZ: f32 = 440.0;
const TEST_BLOCK_FRAMES: usize = 2_048;
const TEST_SHORT_BLOCK_FRAMES: usize = 1_024;
const TEST_NOISE_SEED: u32 = 77;
const ATTACK_WINDOW_SAMPLES: usize = 480;
const WATER_EARLY_SAMPLES: usize = 600;
const WATER_BODY_END_SAMPLES: usize = 2_400;
const SIMULATED_LATENCY_FRAMES: u32 = 1_024;
const END_MIX_FRAMES: usize = 1_728;
const CLIP_LEN_SAMPLES: f64 = 4_800.0;
const PAUSE_BUDGET_FRAMES: usize = 4_800; // 100 ms at 48 kHz
const SILENCE_SETTLE_FRAMES: usize = 720; // 15 ms at 48 kHz
const RESUME_SETTLE_FRAMES: usize = 512;
const MAX_PAUSE_STEP: f32 = 0.08;
const MAX_RESUME_START: f32 = 0.05;
const MIN_RESUMED_PEAK: f32 = 0.5;
const CURSOR_TOLERANCE: f64 = 1.0e-6;

/// Computes RMS amplitude of a mono signal.
fn rms(samples: &[f32]) -> f32 {
	if samples.is_empty() {
		return 0.0;
	}

	let sum_sq: f64 = samples
		.iter()
		.map(|&sample| f64::from(sample) * f64::from(sample))
		.sum();
	(sum_sq / samples.len() as f64).sqrt() as f32
}

/// Computes peak absolute amplitude of a signal.
fn peak(samples: &[f32]) -> f32 {
	samples
		.iter()
		.fold(0.0_f32, |acc, &sample| acc.max(sample.abs()))
}

/// Computes peak sample-to-sample derivative (transient attack sharpness) over
/// the first `window_samples`.
fn max_slew(samples: &[f32], window_samples: usize) -> f32 {
	let end = samples.len().min(window_samples);
	samples[..end]
		.windows(2)
		.fold(0.0_f32, |acc, pair| acc.max((pair[1] - pair[0]).abs()))
}

/// Computes magnitude-weighted spectral centroid in Hz up to 8 kHz.
fn spectral_centroid_hz(samples: &[f32], sample_rate: u32) -> f32 {
	let len = samples.len().min(DFT_WINDOW_SAMPLES);

	if len == 0 {
		return 0.0;
	}

	let rate_f32 = sample_rate as f32;
	let mut weighted_sum = 0.0_f64;
	let mut mag_sum = 0.0_f64;

	for bin in 1..=DFT_BIN_COUNT {
		let freq = bin as f32 * DFT_BIN_STEP_HZ;
		let mag = goertzel_magnitude(&samples[..len], freq, rate_f32);
		weighted_sum += f64::from(freq) * f64::from(mag);
		mag_sum += f64::from(mag);
	}

	if mag_sum <= ZERO_EPSILON {
		0.0
	} else {
		(weighted_sum / mag_sum) as f32
	}
}

/// Single-frequency DFT magnitude using Goertzel's recurrence.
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

	let power = (prev_one * prev_one + prev_two * prev_two - coeff * prev_one * prev_two).max(0.0);
	power.sqrt()
}

/// Time in milliseconds until 90% of cumulative signal energy has elapsed.
fn energy_90_ms(samples: &[f32], sample_rate: u32) -> f32 {
	let total: f64 = samples
		.iter()
		.map(|&sample| f64::from(sample) * f64::from(sample))
		.sum();

	if total <= ZERO_EPSILON {
		return 0.0;
	}

	let target = total * ENERGY_THRESHOLD_RATIO;
	let mut accumulated = 0.0_f64;

	for (index, &sample) in samples.iter().enumerate() {
		accumulated += f64::from(sample) * f64::from(sample);

		if accumulated >= target {
			return (index as f32 / sample_rate as f32) * MS_PER_SEC;
		}
	}

	(samples.len() as f32 / sample_rate as f32) * MS_PER_SEC
}

fn channel_rms(stereo: &[f32]) -> (f32, f32) {
	let left: Vec<f32> = stereo
		.as_chunks::<2>()
		.0
		.iter()
		.map(|pair| pair[0])
		.collect();
	let right: Vec<f32> = stereo
		.as_chunks::<2>()
		.0
		.iter()
		.map(|pair| pair[1])
		.collect();

	(rms(&left), rms(&right))
}

#[test]
fn offscreen_mix_stereo_is_bit_for_bit_deterministic() {
	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	let tone = mixer.add_clip(AudioClip::sine(TEST_TONE_HZ, 0.25, SAMPLE_RATE));
	let noise = mixer.add_clip(AudioClip::white_noise(0.25, SAMPLE_RATE, TEST_NOISE_SEED));

	let make_sources = || {
		[
			SpatialAudioSource::new(tone)
				.at(Vec3::new(3.0, 0.0, -2.0))
				.looping(true),
			SpatialAudioSource::new(noise).at(Vec3::new(-2.0, 1.0, -1.0)),
		]
	};

	let mut first = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	let mut second = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	let mut sources_a = make_sources();
	let mut sources_b = make_sources();

	mixer.mix_stereo(&mut sources_a, &mut first);
	mixer.mix_stereo(&mut sources_b, &mut second);

	assert_eq!(first, second, "offscreen mixing must be deterministic");
	assert!(
		first
			.iter()
			.all(|sample| sample.is_finite() && sample.abs() <= 1.0)
	);
}

#[test]
fn materials_have_distinct_spectral_and_decay_signatures() {
	const CLAY_OVER_WOOD_HZ: f32 = 400.0;
	const STONE_OVER_CLAY_HZ: f32 = 500.0;
	const METAL_MIN_CENTROID_HZ: f32 = 1_800.0;
	const METAL_DECAY_RATIO: f32 = 2.5;
	const CLOTH_RMS_CEILING: f32 = 0.75;

	let wood = synthesize_impact(
		ImpactMaterial::Wood,
		ImpactMaterial::Wood,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);
	let clay = synthesize_impact(
		ImpactMaterial::Clay,
		ImpactMaterial::Clay,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);
	let stone = synthesize_impact(
		ImpactMaterial::Stone,
		ImpactMaterial::Stone,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);
	let metal = synthesize_impact(
		ImpactMaterial::Metal,
		ImpactMaterial::Metal,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);
	let cloth = synthesize_impact(
		ImpactMaterial::Cloth,
		ImpactMaterial::Cloth,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);
	let water = synthesize_impact(
		ImpactMaterial::Water,
		ImpactMaterial::Water,
		ImpactStrength::MEDIUM,
		SAMPLE_RATE,
	);

	let wood_hz = spectral_centroid_hz(&wood.samples, SAMPLE_RATE);
	let clay_hz = spectral_centroid_hz(&clay.samples, SAMPLE_RATE);
	let stone_hz = spectral_centroid_hz(&stone.samples, SAMPLE_RATE);
	let metal_hz = spectral_centroid_hz(&metal.samples, SAMPLE_RATE);
	let cloth_hz = spectral_centroid_hz(&cloth.samples, SAMPLE_RATE);

	let stone_decay = energy_90_ms(&stone.samples, SAMPLE_RATE);
	let metal_decay = energy_90_ms(&metal.samples, SAMPLE_RATE);

	assert!(
		wood_hz + CLAY_OVER_WOOD_HZ < clay_hz,
		"Clay ({clay_hz:.0} Hz) must ring brighter than Wood ({wood_hz:.0} Hz)"
	);
	assert!(
		clay_hz + STONE_OVER_CLAY_HZ < stone_hz,
		"Stone ({stone_hz:.0} Hz) must be brighter than Clay ({clay_hz:.0} Hz)"
	);
	assert!(
		metal_hz > METAL_MIN_CENTROID_HZ && metal_decay > stone_decay * METAL_DECAY_RATIO,
		"Metal ({metal_hz:.0} Hz, {metal_decay:.1} ms) must ring much longer than Stone ({stone_decay:.1} ms)"
	);
	assert!(
		rms(&cloth.samples) < rms(&wood.samples) * CLOTH_RMS_CEILING && cloth_hz < clay_hz,
		"Cloth must be softer and duller than Wood/Clay"
	);

	let water_early = spectral_centroid_hz(&water.samples[..WATER_EARLY_SAMPLES], SAMPLE_RATE);
	let water_body = spectral_centroid_hz(
		&water.samples[WATER_EARLY_SAMPLES..WATER_BODY_END_SAMPLES],
		SAMPLE_RATE,
	);
	assert!(
		water_body > water_early,
		"Water bubble should chirp upward ({water_early:.0} Hz -> {water_body:.0} Hz)"
	);

	let pair_ab = synthesize_impact(
		ImpactMaterial::Wood,
		ImpactMaterial::Metal,
		ImpactStrength::HARD,
		SAMPLE_RATE,
	);
	let pair_ba = synthesize_impact(
		ImpactMaterial::Metal,
		ImpactMaterial::Wood,
		ImpactStrength::HARD,
		SAMPLE_RATE,
	);
	assert_eq!(pair_ab.samples, pair_ba.samples);
}

#[test]
fn three_impact_strengths_separate_rms_sharpness_and_brightness() {
	const MEDIUM_RMS_MULT: f32 = 1.6;
	const HARD_RMS_MULT: f32 = 1.4;
	const DEADZONE_SPEED: f32 = 0.05;
	const LIGHT_SPEED: f32 = 0.9;
	const MEDIUM_SPEED: f32 = 2.8;
	const HARD_SPEED: f32 = 6.5;

	for material in [
		ImpactMaterial::Wood,
		ImpactMaterial::Clay,
		ImpactMaterial::Stone,
		ImpactMaterial::Metal,
	] {
		let light = synthesize_impact(material, material, ImpactStrength::LIGHT, SAMPLE_RATE);
		let medium = synthesize_impact(material, material, ImpactStrength::MEDIUM, SAMPLE_RATE);
		let hard = synthesize_impact(material, material, ImpactStrength::HARD, SAMPLE_RATE);

		let (rms_light, rms_med, rms_hard) = (
			rms(&light.samples),
			rms(&medium.samples),
			rms(&hard.samples),
		);
		let (peak_light, peak_med, peak_hard) = (
			peak(&light.samples),
			peak(&medium.samples),
			peak(&hard.samples),
		);
		let (slew_light, slew_med, slew_hard) = (
			max_slew(&light.samples, ATTACK_WINDOW_SAMPLES),
			max_slew(&medium.samples, ATTACK_WINDOW_SAMPLES),
			max_slew(&hard.samples, ATTACK_WINDOW_SAMPLES),
		);
		let (hz_light, hz_med, hz_hard) = (
			spectral_centroid_hz(&light.samples, SAMPLE_RATE),
			spectral_centroid_hz(&medium.samples, SAMPLE_RATE),
			spectral_centroid_hz(&hard.samples, SAMPLE_RATE),
		);

		assert!(
			rms_med > rms_light * MEDIUM_RMS_MULT && rms_hard > rms_med * HARD_RMS_MULT,
			"{material:?} RMS must separate cleanly: light={rms_light:.4} medium={rms_med:.4} hard={rms_hard:.4}"
		);
		assert!(
			peak_light < peak_med && peak_med < peak_hard,
			"{material:?} peak must rise: {peak_light:.4} < {peak_med:.4} < {peak_hard:.4}"
		);
		assert!(
			slew_light < slew_med && slew_med < slew_hard,
			"{material:?} transient sharpness must rise: {slew_light:.4} < {slew_med:.4} < {slew_hard:.4}"
		);
		assert!(
			hz_light < hz_med && hz_med < hz_hard,
			"{material:?} spectral brightness must rise: {hz_light:.0} < {hz_med:.0} < {hz_hard:.0} Hz"
		);
	}

	assert_eq!(ImpactStrength::from_speed(DEADZONE_SPEED).level(), 0.0);
	assert!(
		ImpactStrength::from_speed(LIGHT_SPEED).level()
			< ImpactStrength::from_speed(MEDIUM_SPEED).level()
	);
	assert!(
		ImpactStrength::from_speed(MEDIUM_SPEED).level()
			< ImpactStrength::from_speed(HARD_SPEED).level()
	);
}

#[test]
fn play_impact_spatializes_and_attenuates_with_distance() {
	const RIGHT_PAN_RATIO: f32 = 2.0;
	const LEFT_PAN_RATIO: f32 = 1.8;
	const NEAR_OVER_FAR_RATIO: f32 = 4.0;
	const WORLD_IMPACT_STRENGTH: f32 = 0.8;

	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	mixer.play_impact(
		ImpactMaterial::Wood,
		ImpactMaterial::Stone,
		ImpactStrength::HARD,
		Vec3::new(4.0, 0.0, 0.0),
	);
	let mut right_pcm = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	mixer.mix_impacts_stereo(&mut right_pcm);
	let (right_l, right_r) = channel_rms(&right_pcm);
	assert!(
		right_r > right_l * RIGHT_PAN_RATIO,
		"impact at +X must pan right ({right_l:.4} vs {right_r:.4})"
	);

	let mut near_mixer = AudioMixer::new(SAMPLE_RATE);
	near_mixer.play_impact(
		ImpactMaterial::Clay,
		ImpactMaterial::Stone,
		ImpactStrength::HARD,
		Vec3::new(0.0, 0.0, -1.0),
	);
	let mut far_mixer = AudioMixer::new(SAMPLE_RATE);
	far_mixer.play_impact(
		ImpactMaterial::Clay,
		ImpactMaterial::Stone,
		ImpactStrength::HARD,
		Vec3::new(0.0, 0.0, -12.0),
	);
	let mut near_pcm = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	let mut far_pcm = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	near_mixer.mix_impacts_stereo(&mut near_pcm);
	far_mixer.mix_impacts_stereo(&mut far_pcm);
	assert!(rms(&near_pcm) > rms(&far_pcm) * NEAR_OVER_FAR_RATIO);

	let mut world = World::new();
	play_impact(
		&mut world,
		ImpactMaterial::Wood,
		ImpactMaterial::Clay,
		WORLD_IMPACT_STRENGTH,
		Vec3::new(-3.0, 0.0, 0.0),
	);
	let mut world_mixer = world.remove_resource::<AudioMixer>().unwrap();
	let mut world_pcm = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	world_mixer.mix_world_into(&mut world, &mut world_pcm);
	let (world_l, world_r) = channel_rms(&world_pcm);
	assert!(
		world_l > world_r * LEFT_PAN_RATIO,
		"world impact at -X must pan left ({world_l:.4} vs {world_r:.4})"
	);
}

#[test]
fn custom_material_profile_invalidates_cache_and_shifts_centroid() {
	const MIN_SHIFT_HZ: f32 = 1_500.0;
	const HIGH_MODES: [f32; 4] = [3_200.0, 4_400.0, 5_800.0, 7_100.0];

	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	let before_src = mixer.impact_source(
		ImpactMaterial::Wood,
		ImpactMaterial::Wood,
		ImpactStrength::MEDIUM,
		Vec3::ZERO,
	);
	let before_hz =
		spectral_centroid_hz(&mixer.clip(before_src.clip).unwrap().samples, SAMPLE_RATE);

	let custom = MaterialAcousticProfile {
		modes_hz: HIGH_MODES,
		..ImpactMaterial::Wood.profile()
	};
	mixer.set_material_profile(ImpactMaterial::Wood, custom);

	let after_src = mixer.impact_source(
		ImpactMaterial::Wood,
		ImpactMaterial::Wood,
		ImpactStrength::MEDIUM,
		Vec3::ZERO,
	);
	let after_hz = spectral_centroid_hz(&mixer.clip(after_src.clip).unwrap().samples, SAMPLE_RATE);
	assert!(
		after_hz > before_hz + MIN_SHIFT_HZ,
		"custom profile must shift centroid ({before_hz:.0} -> {after_hz:.0} Hz)"
	);
}

#[test]
fn heard_position_accounts_for_output_latency_and_drains_tail() {
	const SHORT_CLIP_SECS: f32 = 0.1;
	const MID_CURSOR_EXPECTED: f64 = 3_072.0;
	const MID_HEARD_EXPECTED: f64 = 2_048.0;
	const TAIL_HEARD_BEFORE_DRAIN: f64 = 3_776.0;

	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	mixer.set_output_latency_frames(SIMULATED_LATENCY_FRAMES);
	let clip = mixer.add_clip(AudioClip::sine(TEST_TONE_HZ, SHORT_CLIP_SECS, SAMPLE_RATE));
	let mut src = SpatialAudioSource::ambient_2d(clip);

	let mut buf = vec![0.0_f32; SIMULATED_LATENCY_FRAMES as usize * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut buf);
	assert_eq!(src.cursor, f64::from(SIMULATED_LATENCY_FRAMES));
	assert_eq!(src.heard_cursor_samples(), 0.0);
	assert_eq!(src.heard_secs(), 0.0);

	let mut mid = vec![0.0_f32; TEST_BLOCK_FRAMES * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut mid);
	assert!((src.cursor - MID_CURSOR_EXPECTED).abs() < CURSOR_TOLERANCE);
	assert!((src.heard_cursor_samples() - MID_HEARD_EXPECTED).abs() < CURSOR_TOLERANCE);
	assert!(
		(src.heard_secs() - (MID_HEARD_EXPECTED / f64::from(SAMPLE_RATE))).abs() < CURSOR_TOLERANCE
	);

	let mut end_mix = vec![0.0_f32; END_MIX_FRAMES * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut end_mix);
	assert!(src.playing, "source stays active while latency tail drains");
	assert!((src.cursor - CLIP_LEN_SAMPLES).abs() < CURSOR_TOLERANCE);
	assert!((src.heard_cursor_samples() - TAIL_HEARD_BEFORE_DRAIN).abs() < CURSOR_TOLERANCE);

	let mut tail = vec![0.0_f32; SIMULATED_LATENCY_FRAMES as usize * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut tail);
	assert!(!src.playing);
	assert!((src.heard_cursor_samples() - CLIP_LEN_SAMPLES).abs() < CURSOR_TOLERANCE);
	assert!((src.heard_secs() - f64::from(SHORT_CLIP_SECS)).abs() < CURSOR_TOLERANCE);
	assert_eq!(
		peak(&tail),
		0.0,
		"draining tail emits no extra mixed samples"
	);
}

#[test]
fn pause_silences_under_100ms_and_resumes_from_exact_cursor_without_clicks() {
	let mut mixer = AudioMixer::new(SAMPLE_RATE);
	let clip = mixer.add_clip(AudioClip::sine(TEST_TONE_HZ, 1.0, SAMPLE_RATE));
	let mut src = SpatialAudioSource::ambient_2d(clip).looping(true);

	let mut active_buf = vec![0.0_f32; TEST_SHORT_BLOCK_FRAMES * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut active_buf);
	let last_before_pause = active_buf[active_buf.len() - 2];

	src.pause();
	let paused_cursor = src.cursor;
	let mut pause_buf = vec![0.0_f32; PAUSE_BUDGET_FRAMES * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut pause_buf);

	assert_eq!(src.cursor, paused_cursor, "paused cursor must not drift");
	assert!(src.is_silenced(), "source must be silent within 100 ms");

	let step_at_pause = (pause_buf[0] - last_before_pause).abs();
	assert!(
		step_at_pause < MAX_PAUSE_STEP,
		"pause transition must not click (delta {step_at_pause})"
	);
	assert_eq!(
		peak(&pause_buf[SILENCE_SETTLE_FRAMES * 2..]),
		0.0,
		"output must be exact silence well within 100 ms"
	);

	src.resume();
	let mut resume_buf = vec![0.0_f32; TEST_SHORT_BLOCK_FRAMES * 2];
	mixer.mix_stereo(std::slice::from_mut(&mut src), &mut resume_buf);
	assert!(
		(src.cursor - (paused_cursor + TEST_SHORT_BLOCK_FRAMES as f64)).abs() < CURSOR_TOLERANCE,
		"resume must continue from exact paused cursor"
	);
	assert!(
		resume_buf[0].abs() < MAX_RESUME_START,
		"resume must fade in smoothly without clicking (first sample {})",
		resume_buf[0]
	);
	assert!(
		peak(&resume_buf[RESUME_SETTLE_FRAMES * 2..]) > MIN_RESUMED_PEAK,
		"resume must return to full signal amplitude"
	);
}
