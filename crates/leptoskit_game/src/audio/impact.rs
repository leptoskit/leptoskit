//! Procedural physical material impact sound synthesis and caching.
//!
//! One call — two materials, an impact strength, and a world position — yields
//! a deterministic, spatialized impact sound synthesized from Hertzian contact
//! physics, modal body resonances, transient strike clicks, and filtered noise
//! bursts. No external asset files are required, and once cached in
//! [`ImpactBank`], steady-state playback performs zero heap allocations.

use std::f32::consts::PI;
use std::f32::consts::TAU;

use super::AudioClip;
use super::AudioClipId;

/// Number of built-in physical materials in [`ImpactMaterial`].
pub(crate) const MATERIAL_COUNT: usize = 7;
/// Number of unordered material pairs (`N * (N + 1) / 2`).
const PAIR_COUNT: usize = MATERIAL_COUNT * (MATERIAL_COUNT + 1) / 2;
/// Number of timbral strength buckets cached per material pair.
const STRENGTH_BUCKETS: usize = 5;
/// Canonical normalized strength center for each cached timbral bucket.
const BUCKET_LEVELS: [f32; STRENGTH_BUCKETS] = [0.22, 0.38, 0.55, 0.76, 0.95];
/// Total cache slots (`28 pairs * 5 strength buckets = 140`).
const CACHE_SLOTS: usize = PAIR_COUNT * STRENGTH_BUCKETS;
/// Number of modal oscillators per colliding material.
const MODES_PER_BODY: usize = 4;

// Acoustic synthesis and Hertzian contact scaling constants.
const MIN_SAMPLE_RATE: u32 = 8_000;
const MIN_STRENGTH: f32 = 1.0e-3;
const SILENT_CLIP_SAMPLES: usize = 64;
const SPEED_DEADZONE_MPS: f32 = 0.15;
const SPEED_SPAN_MPS: f32 = 6.35;
const SPEED_CURVE_EXPONENT: f32 = 0.68;
const SAME_MATERIAL_DETUNE: f32 = 1.042;
const SEED_HASH_MULT: u32 = 0x9E37_79B9;
const SEED_PRIME_A: u32 = 31;
const SEED_PRIME_B: u32 = 131;

const NYQUIST_RATIO: f32 = 0.45;
const NOISE_NYQUIST_RATIO: f32 = 0.42;
const MIN_MODE_HZ: f32 = 25.0;
const MIN_TRANSIENT_HZ: f32 = 200.0;
const MIN_NOISE_CUTOFF_HZ: f32 = 120.0;
const MIN_HARDNESS: f32 = 0.02;
const MIN_LOUDNESS: f32 = 0.05;
const MAX_LOUDNESS: f32 = 2.0;
const MIN_MODE_DAMPING: f32 = 1.5;
const MIN_SLOWEST_DAMPING: f32 = 3.5;
const MIN_NOISE_DAMPING: f32 = 4.0;
const DAMP_SCALE_BASE: f32 = 1.24;
const DAMP_SCALE_SLOPE: f32 = 0.34;
const BRIGHT_BASE: f32 = 0.16;
const BRIGHT_SLOPE: f32 = 0.84;
const BRIGHT_ORDER_EXP: f32 = 0.95;
const HARD_TILT_BASE: f32 = 0.45;
const HARD_TILT_SLOPE: f32 = 0.55;
const HARD_TILT_ORDER_EXP: f32 = 0.5;
const DECAY_TIME_CONSTANTS: f32 = 5.2;
const MIN_DURATION_SECS: f32 = 0.085;
const MAX_DURATION_SECS: f32 = 0.72;
const MIN_CLIP_SAMPLES: usize = 128;

const TRANSIENT_HZ_BASE: f32 = 0.72;
const TRANSIENT_HZ_SLOPE: f32 = 0.42;
const TRANSIENT_GAIN_EXP: f32 = 1.55;
const TRANSIENT_DAMP_BASE: f32 = 220.0;
const TRANSIENT_DAMP_HARD_SLOPE: f32 = 380.0;
const TRANSIENT_DAMP_STRENGTH_BASE: f32 = 0.85;
const TRANSIENT_DAMP_STRENGTH_SLOPE: f32 = 0.35;

const NOISE_GAIN_BASE: f32 = 0.22;
const NOISE_GAIN_SLOPE: f32 = 0.78;
const NOISE_GAIN_EXP: f32 = 1.25;
const NOISE_CUTOFF_BASE: f32 = 0.52;
const NOISE_CUTOFF_SLOPE: f32 = 0.68;
const NOISE_ALPHA_MIN: f32 = 0.01;
const NOISE_ALPHA_MAX: f32 = 0.99;
const NOISE_DAMP_BASE: f32 = 1.20;
const NOISE_DAMP_SLOPE: f32 = 0.25;

const ATTACK_BASE_SECS: f32 = 0.0046;
const ATTACK_STRENGTH_SLOPE: f32 = 0.0038;
const ATTACK_HARD_BASE: f32 = 1.35;
const ATTACK_HARD_SLOPE: f32 = 0.75;
const ATTACK_MIN_SECS: f32 = 0.0003;
const ATTACK_MAX_SECS: f32 = 0.008;
const OUTPUT_GAIN_BASE: f32 = 0.12;
const OUTPUT_GAIN_SLOPE: f32 = 0.88;
const OUTPUT_GAIN_EXP: f32 = 1.35;

const GLIDE_DECAY_HZ: f32 = 34.0;
const MODAL_MIX_WEIGHT: f32 = 0.52;
const TRANSIENT_MIX_WEIGHT: f32 = 0.45;
const NOISE_MIX_WEIGHT: f32 = 0.42;
const XORSHIFT_A: u32 = 13;
const XORSHIFT_B: u32 = 17;
const XORSHIFT_C: u32 = 5;
const MIN_PEAK_EPSILON: f32 = 1.0e-6;
const MAX_NORM_BOOST: f32 = 2.5;
const TAIL_FADE_SECS: f32 = 0.010;
const MIN_BUCKET_GAIN_RATIO: f32 = 0.35;
const MAX_BUCKET_GAIN_RATIO: f32 = 1.35;

/// Handle to a one-shot impact voice queued on [`super::AudioMixer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImpactVoiceId(pub u32);

/// Generic physical surface materials with distinct acoustic signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImpactMaterial {
	/// Warm, hollow mid-low knock (timber, boards, logs).
	Wood,
	/// Crisp, dry hollow ceramic ring (terracotta, pottery, fired clay).
	Clay,
	/// Hard, brittle high-frequency clack with rapid decay (rock, brick, tile).
	Stone,
	/// Bright, sustained shimmering inharmonic ring (steel, bronze, iron).
	Metal,
	/// Soft, heavily damped low thump with fabric rustle (fabric, felt, leather).
	Cloth,
	/// Deep low-frequency thud with granular dirt scatter (soil, sand, turf).
	Earth,
	/// Upward-chirping resonant bubble plop with frothy splash (water, puddles).
	Water,
}

impl ImpactMaterial {
	/// Every built-in material variant in canonical index order.
	pub const ALL: [Self; MATERIAL_COUNT] = [
		Self::Wood,
		Self::Clay,
		Self::Stone,
		Self::Metal,
		Self::Cloth,
		Self::Earth,
		Self::Water,
	];

	/// Zero-based canonical index in `0..7`.
	#[must_use]
	pub const fn index(self) -> usize {
		match self {
			Self::Wood => 0,
			Self::Clay => 1,
			Self::Stone => 2,
			Self::Metal => 3,
			Self::Cloth => 4,
			Self::Earth => 5,
			Self::Water => 6,
		}
	}

	/// Default physical acoustic profile for this material.
	#[must_use]
	pub const fn profile(self) -> MaterialAcousticProfile {
		match self {
			Self::Wood => WOOD_PROFILE,
			Self::Clay => CLAY_PROFILE,
			Self::Stone => STONE_PROFILE,
			Self::Metal => METAL_PROFILE,
			Self::Cloth => CLOTH_PROFILE,
			Self::Earth => EARTH_PROFILE,
			Self::Water => WATER_PROFILE,
		}
	}
}

/// Tunable physical acoustic parameters for a surface material.
///
/// Games can customize any built-in material's profile via
/// [`super::AudioMixer::set_material_profile`] or synthesize custom pairs
/// directly with [`synthesize_impact_profiles`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialAcousticProfile {
	/// Four modal resonance frequencies in Hz (fundamental plus overtones).
	pub modes_hz: [f32; MODES_PER_BODY],
	/// Relative amplitude weights for each modal partial (`>= 0.0`).
	pub mode_gains: [f32; MODES_PER_BODY],
	/// Exponential decay rates (`1/s`) for each mode (higher damps faster).
	pub mode_dampings: [f32; MODES_PER_BODY],
	/// Initial pitch-glide ratio (`> 0` sweeps down, `< 0` chirps up like water).
	pub pitch_glide: f32,
	/// Sharp contact transient click strength (`0.0..=1.0`).
	pub transient_gain: f32,
	/// Center frequency of the contact transient impulse in Hz.
	pub transient_hz: f32,
	/// Filtered surface noise burst amplitude (`0.0..=1.0`).
	pub noise_gain: f32,
	/// Low-pass cutoff frequency of the noise burst in Hz.
	pub noise_cutoff_hz: f32,
	/// Exponential decay rate (`1/s`) of the noise burst.
	pub noise_damping: f32,
	/// Surface hardness in `0.0..=1.0` (governs Hertzian contact sharpness).
	pub hardness: f32,
	/// Relative acoustic radiation efficiency (`> 0.0`).
	pub loudness: f32,
}

const WOOD_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [240.0, 520.0, 890.0, 1480.0],
	mode_gains: [1.0, 0.58, 0.30, 0.14],
	mode_dampings: [24.0, 34.0, 48.0, 68.0],
	pitch_glide: 0.08,
	transient_gain: 0.32,
	transient_hz: 1650.0,
	noise_gain: 0.14,
	noise_cutoff_hz: 1100.0,
	noise_damping: 55.0,
	hardness: 0.55,
	loudness: 0.92,
};

const CLAY_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [720.0, 1290.0, 2080.0, 3050.0],
	mode_gains: [1.0, 0.65, 0.42, 0.24],
	mode_dampings: [14.0, 21.0, 30.0, 44.0],
	pitch_glide: 0.03,
	transient_gain: 0.45,
	transient_hz: 2650.0,
	noise_gain: 0.18,
	noise_cutoff_hz: 2100.0,
	noise_damping: 65.0,
	hardness: 0.72,
	loudness: 0.95,
};

const STONE_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [1580.0, 2640.0, 3980.0, 5420.0],
	mode_gains: [0.82, 0.78, 0.62, 0.42],
	mode_dampings: [52.0, 68.0, 88.0, 115.0],
	pitch_glide: 0.0,
	transient_gain: 0.88,
	transient_hz: 4400.0,
	noise_gain: 0.42,
	noise_cutoff_hz: 3800.0,
	noise_damping: 85.0,
	hardness: 0.92,
	loudness: 1.0,
};

const METAL_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [1040.0, 2450.0, 4180.0, 6350.0],
	mode_gains: [0.95, 0.82, 0.66, 0.48],
	mode_dampings: [4.2, 6.4, 9.8, 14.5],
	pitch_glide: 0.0,
	transient_gain: 0.72,
	transient_hz: 5200.0,
	noise_gain: 0.08,
	noise_cutoff_hz: 5000.0,
	noise_damping: 120.0,
	hardness: 0.98,
	loudness: 1.0,
};

const CLOTH_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [105.0, 195.0, 340.0, 560.0],
	mode_gains: [0.90, 0.42, 0.16, 0.06],
	mode_dampings: [38.0, 58.0, 82.0, 110.0],
	pitch_glide: 0.10,
	transient_gain: 0.06,
	transient_hz: 520.0,
	noise_gain: 0.55,
	noise_cutoff_hz: 700.0,
	noise_damping: 22.0,
	hardness: 0.14,
	loudness: 0.52,
};

const EARTH_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [82.0, 158.0, 290.0, 480.0],
	mode_gains: [1.0, 0.48, 0.22, 0.10],
	mode_dampings: [24.0, 38.0, 56.0, 80.0],
	pitch_glide: 0.14,
	transient_gain: 0.22,
	transient_hz: 900.0,
	noise_gain: 0.72,
	noise_cutoff_hz: 1400.0,
	noise_damping: 18.0,
	hardness: 0.30,
	loudness: 0.78,
};

const WATER_PROFILE: MaterialAcousticProfile = MaterialAcousticProfile {
	modes_hz: [360.0, 640.0, 1080.0, 1740.0],
	mode_gains: [1.0, 0.58, 0.32, 0.16],
	mode_dampings: [14.0, 22.0, 34.0, 48.0],
	pitch_glide: -0.42,
	transient_gain: 0.18,
	transient_hz: 1500.0,
	noise_gain: 0.78,
	noise_cutoff_hz: 2600.0,
	noise_damping: 11.0,
	hardness: 0.18,
	loudness: 0.80,
};

/// Normalized impact intensity in `[0.0, 1.0]`, shaping RMS energy, attack
/// sharpness, and spectral brightness.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct ImpactStrength(f32);

impl ImpactStrength {
	/// Gentle tap or brush (`0.22`).
	pub const LIGHT: Self = Self(0.22);
	/// Firm knock or drop (`0.55`).
	pub const MEDIUM: Self = Self(0.55);
	/// Heavy blow or crash (`0.95`).
	pub const HARD: Self = Self(0.95);

	/// Clamps a normalized strength into `[0.0, 1.0]` (non-finite maps to `0.0`).
	#[must_use]
	pub fn new(strength: f32) -> Self {
		if strength.is_finite() {
			Self(strength.clamp(0.0, 1.0))
		} else {
			Self(0.0)
		}
	}

	/// Maps a physical contact speed in m/s to a perceptual impact strength.
	///
	/// Speeds below `0.15 m/s` stay silent, `~0.9 m/s` lands near [`Self::LIGHT`],
	/// `~2.6 m/s` near [`Self::MEDIUM`], and `>= 6.5 m/s` near [`Self::HARD`].
	#[must_use]
	pub fn from_speed(meters_per_sec: f32) -> Self {
		if !meters_per_sec.is_finite() || meters_per_sec <= SPEED_DEADZONE_MPS {
			return Self(0.0);
		}

		let normalized = ((meters_per_sec - SPEED_DEADZONE_MPS) / SPEED_SPAN_MPS).clamp(0.0, 1.0);
		Self(normalized.powf(SPEED_CURVE_EXPONENT))
	}

	/// Normalized strength value in `[0.0, 1.0]`.
	#[inline]
	#[must_use]
	pub const fn level(self) -> f32 {
		self.0
	}
}

impl From<f32> for ImpactStrength {
	fn from(value: f32) -> Self {
		Self::new(value)
	}
}

/// Modal oscillator state for one resonant partial.
#[derive(Clone, Copy)]
struct ModalVoice {
	freq_hz: f32,
	gain: f32,
	decay_per_sample: f32,
	envelope: f32,
	glide: f32,
	phase: f32,
}

impl ModalVoice {
	#[inline]
	fn step(&mut self, inv_sample_rate: f32, glide_env: f32) -> f32 {
		let freq = self.freq_hz * (1.0 + self.glide * glide_env);
		self.phase += TAU * freq * inv_sample_rate;
		let sample = self.phase.sin() * self.envelope * self.gain;
		self.envelope *= self.decay_per_sample;
		sample
	}
}

struct ModeContext {
	strength: f32,
	hardness: f32,
	sample_rate: f32,
}

/// Synthesis parameters derived from a colliding pair and impact strength.
struct PairSynthesis {
	modes: [ModalVoice; MODES_PER_BODY * 2],
	transient_gain: f32,
	transient_hz: f32,
	transient_decay: f32,
	noise_gain: f32,
	noise_alpha: f32,
	noise_decay: f32,
	attack_samples: f32,
	output_gain: f32,
	sample_count: usize,
}

/// Synthesizes a deterministic mono [`AudioClip`] for `material_a` striking
/// `material_b` at `strength` and `sample_rate` Hz.
#[must_use]
pub fn synthesize_impact(
	material_a: ImpactMaterial,
	material_b: ImpactMaterial,
	strength: impl Into<ImpactStrength>,
	sample_rate: u32,
) -> AudioClip {
	let (first, second) = canonical_pair(material_a, material_b);
	let seed = pair_seed(first.index(), second.index());
	synthesize_impact_profiles(
		&first.profile(),
		&second.profile(),
		strength,
		sample_rate,
		seed,
	)
}

/// Synthesizes a deterministic mono [`AudioClip`] from two custom acoustic
/// profiles at `strength` and `sample_rate` Hz.
#[must_use]
pub fn synthesize_impact_profiles(
	profile_a: &MaterialAcousticProfile,
	profile_b: &MaterialAcousticProfile,
	strength: impl Into<ImpactStrength>,
	sample_rate: u32,
	seed: u32,
) -> AudioClip {
	let clamped_rate = sample_rate.max(MIN_SAMPLE_RATE);
	let level = strength.into().level();

	if level < MIN_STRENGTH {
		return AudioClip::new(clamped_rate, vec![0.0; SILENT_CLIP_SAMPLES]);
	}

	let same_material = profile_a == profile_b;
	let mut synth = build_pair_synthesis(profile_a, profile_b, level, clamped_rate, same_material);
	let samples = render_impact_samples(&mut synth, clamped_rate, seed);
	AudioClip::new(clamped_rate, samples)
}

/// Canonicalizes an unordered material pair so `(first, second)` and
/// `(second, first)` share the same acoustic signature and cache entry.
#[inline]
const fn canonical_pair(
	first: ImpactMaterial,
	second: ImpactMaterial,
) -> (ImpactMaterial, ImpactMaterial) {
	if first.index() <= second.index() {
		(first, second)
	} else {
		(second, first)
	}
}

/// Maps an unordered pair into `0..PAIR_COUNT`.
#[inline]
const fn pair_index(first: usize, second: usize) -> usize {
	let (low, high) = if first <= second {
		(first, second)
	} else {
		(second, first)
	};
	high * (high + 1) / 2 + low
}

#[inline]
const fn pair_seed(first: usize, second: usize) -> u32 {
	let (low, high) = if first <= second {
		(first, second)
	} else {
		(second, first)
	};
	let mixed =
		(low as u32 + 1).wrapping_mul(SEED_PRIME_A) ^ (high as u32 + 1).wrapping_mul(SEED_PRIME_B);
	SEED_HASH_MULT.wrapping_mul(mixed) | 1
}

/// Hertzian contact stiffness combines the two surfaces via their harmonic mean
/// so a soft body (cloth, water) cushions a hard striker (metal, stone).
#[inline]
fn effective_hardness(first: &MaterialAcousticProfile, second: &MaterialAcousticProfile) -> f32 {
	let hard_a = first.hardness.clamp(MIN_HARDNESS, 1.0);
	let hard_b = second.hardness.clamp(MIN_HARDNESS, 1.0);
	(2.0 * hard_a * hard_b) / (hard_a + hard_b)
}

fn build_body_modes(
	profile: &MaterialAcousticProfile,
	ctx: &ModeContext,
	detune: f32,
	body_weight: f32,
) -> [ModalVoice; MODES_PER_BODY] {
	let nyquist = ctx.sample_rate * NYQUIST_RATIO;
	let damp_scale = DAMP_SCALE_BASE - DAMP_SCALE_SLOPE * ctx.strength;
	let bright = BRIGHT_BASE + BRIGHT_SLOPE * ctx.strength;
	let hard_tilt = HARD_TILT_BASE + HARD_TILT_SLOPE * ctx.hardness;

	std::array::from_fn(|index| {
		let freq_hz = (profile.modes_hz[index] * detune).clamp(MIN_MODE_HZ, nyquist);
		let order = index as f32;
		let tilt =
			bright.powf(order * BRIGHT_ORDER_EXP) * hard_tilt.powf(order * HARD_TILT_ORDER_EXP);
		let damping = (profile.mode_dampings[index] * damp_scale).max(MIN_MODE_DAMPING);
		ModalVoice {
			freq_hz,
			gain: profile.mode_gains[index].max(0.0) * tilt * body_weight,
			decay_per_sample: (-damping / ctx.sample_rate).exp(),
			envelope: 1.0,
			glide: profile.pitch_glide,
			phase: 0.0,
		}
	})
}

fn build_pair_synthesis(
	first: &MaterialAcousticProfile,
	second: &MaterialAcousticProfile,
	strength: f32,
	sample_rate: u32,
	same_material: bool,
) -> PairSynthesis {
	let rate_f32 = sample_rate as f32;
	let hardness = effective_hardness(first, second);
	let ctx = ModeContext {
		strength,
		hardness,
		sample_rate: rate_f32,
	};
	let modes = build_combined_modes(first, second, &ctx, same_material);
	let sample_count = compute_sample_count(first, second, strength, rate_f32);

	let transient_hz = f32::midpoint(first.transient_hz, second.transient_hz)
		* (TRANSIENT_HZ_BASE + TRANSIENT_HZ_SLOPE * strength);
	let transient_gain = f32::midpoint(first.transient_gain, second.transient_gain)
		* hardness
		* strength.powf(TRANSIENT_GAIN_EXP);
	let transient_damp = (TRANSIENT_DAMP_BASE + TRANSIENT_DAMP_HARD_SLOPE * hardness)
		* (TRANSIENT_DAMP_STRENGTH_BASE + TRANSIENT_DAMP_STRENGTH_SLOPE * strength);

	let noise_gain = f32::midpoint(first.noise_gain, second.noise_gain)
		* (NOISE_GAIN_BASE + NOISE_GAIN_SLOPE * strength.powf(NOISE_GAIN_EXP));
	let noise_cutoff = (f32::midpoint(first.noise_cutoff_hz, second.noise_cutoff_hz)
		* (NOISE_CUTOFF_BASE + NOISE_CUTOFF_SLOPE * strength))
		.clamp(MIN_NOISE_CUTOFF_HZ, rate_f32 * NOISE_NYQUIST_RATIO);
	let noise_alpha = (TAU * noise_cutoff / (TAU * noise_cutoff + rate_f32))
		.clamp(NOISE_ALPHA_MIN, NOISE_ALPHA_MAX);
	let noise_damp = f32::midpoint(first.noise_damping, second.noise_damping)
		.max(MIN_NOISE_DAMPING)
		* (NOISE_DAMP_BASE - NOISE_DAMP_SLOPE * strength);

	let attack_secs = ((ATTACK_BASE_SECS - ATTACK_STRENGTH_SLOPE * strength)
		* (ATTACK_HARD_BASE - ATTACK_HARD_SLOPE * hardness))
		.clamp(ATTACK_MIN_SECS, ATTACK_MAX_SECS);
	let avg_loudness =
		f32::midpoint(first.loudness, second.loudness).clamp(MIN_LOUDNESS, MAX_LOUDNESS);
	let output_gain =
		avg_loudness * (OUTPUT_GAIN_BASE + OUTPUT_GAIN_SLOPE * strength.powf(OUTPUT_GAIN_EXP));

	PairSynthesis {
		modes,
		transient_gain,
		transient_hz: transient_hz.clamp(MIN_TRANSIENT_HZ, rate_f32 * NYQUIST_RATIO),
		transient_decay: (-transient_damp / rate_f32).exp(),
		noise_gain,
		noise_alpha,
		noise_decay: (-noise_damp / rate_f32).exp(),
		attack_samples: (attack_secs * rate_f32).max(1.0),
		output_gain,
		sample_count,
	}
}

fn build_combined_modes(
	first: &MaterialAcousticProfile,
	second: &MaterialAcousticProfile,
	ctx: &ModeContext,
	same_material: bool,
) -> [ModalVoice; MODES_PER_BODY * 2] {
	let loud_a = first.loudness.max(MIN_LOUDNESS);
	let loud_b = second.loudness.max(MIN_LOUDNESS);
	let total_loud = loud_a + loud_b;
	let detune_b = if same_material {
		SAME_MATERIAL_DETUNE
	} else {
		1.0
	};

	let modes_a = build_body_modes(first, ctx, 1.0, loud_a / total_loud);
	let modes_b = build_body_modes(second, ctx, detune_b, loud_b / total_loud);
	[
		modes_a[0], modes_a[1], modes_a[2], modes_a[3], modes_b[0], modes_b[1], modes_b[2],
		modes_b[3],
	]
}

fn compute_sample_count(
	first: &MaterialAcousticProfile,
	second: &MaterialAcousticProfile,
	strength: f32,
	sample_rate: f32,
) -> usize {
	let damp_scale = DAMP_SCALE_BASE - DAMP_SCALE_SLOPE * strength;
	let mut min_damping = first.noise_damping.min(second.noise_damping);

	for rate in first.mode_dampings.into_iter().chain(second.mode_dampings) {
		min_damping = min_damping.min(rate);
	}

	let slowest = (min_damping * damp_scale).max(MIN_SLOWEST_DAMPING);
	let duration_secs =
		(DECAY_TIME_CONSTANTS / slowest).clamp(MIN_DURATION_SECS, MAX_DURATION_SECS);
	((duration_secs * sample_rate).round() as usize).max(MIN_CLIP_SAMPLES)
}

fn render_impact_samples(synth: &mut PairSynthesis, sample_rate: u32, seed: u32) -> Vec<f32> {
	let inv_sample_rate = 1.0 / sample_rate as f32;
	let glide_decay = (-GLIDE_DECAY_HZ * inv_sample_rate).exp();
	let transient_step = TAU * synth.transient_hz * inv_sample_rate;

	let mut glide_env = 1.0_f32;
	let mut transient_env = 1.0_f32;
	let mut transient_phase = 0.0_f32;
	let mut noise_env = 1.0_f32;
	let mut noise_lp = 0.0_f32;
	let mut rng = seed.max(1);
	let mut samples = Vec::with_capacity(synth.sample_count);

	for index in 0..synth.sample_count {
		let modal: f32 = synth
			.modes
			.iter_mut()
			.map(|mode| mode.step(inv_sample_rate, glide_env))
			.sum();
		glide_env *= glide_decay;

		let click = transient_phase.sin() * transient_env * synth.transient_gain;
		transient_phase += transient_step;
		transient_env *= synth.transient_decay;

		let white = next_white_noise(&mut rng);
		noise_lp += synth.noise_alpha * (white - noise_lp);
		let noise = noise_lp * noise_env * synth.noise_gain;
		noise_env *= synth.noise_decay;

		let attack = ((index as f32 + 1.0) / synth.attack_samples).min(1.0);
		let raw =
			(modal * MODAL_MIX_WEIGHT + click * TRANSIENT_MIX_WEIGHT + noise * NOISE_MIX_WEIGHT)
				* attack;
		samples.push(raw);
	}

	normalize_and_fade(&mut samples, synth.output_gain, sample_rate);
	samples
}

#[inline]
fn next_white_noise(state: &mut u32) -> f32 {
	*state ^= *state << XORSHIFT_A;
	*state ^= *state >> XORSHIFT_B;
	*state ^= *state << XORSHIFT_C;
	(*state as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn normalize_and_fade(samples: &mut [f32], target_gain: f32, sample_rate: u32) {
	let peak = samples
		.iter()
		.fold(0.0_f32, |acc, &sample| acc.max(sample.abs()));

	if peak > MIN_PEAK_EPSILON {
		let scale = (target_gain / peak).min(target_gain * MAX_NORM_BOOST);

		for sample in samples.iter_mut() {
			*sample = (*sample * scale).tanh();
		}
	}

	let fade_len = ((sample_rate as f32 * TAIL_FADE_SECS).round() as usize)
		.min(samples.len() / 3)
		.max(1);
	let start = samples.len().saturating_sub(fade_len);

	for (offset, sample) in samples[start..].iter_mut().enumerate() {
		let frac = (offset + 1) as f32 / fade_len as f32;
		*sample *= f32::midpoint(1.0, (PI * frac).cos());
	}
}

/// Flat fixed-size cache mapping `(material pair, strength bucket)` to
/// [`AudioClipId`] plus customizable per-material acoustic profiles.
#[derive(Debug, Clone)]
pub(crate) struct ImpactBank {
	profiles: [MaterialAcousticProfile; MATERIAL_COUNT],
	cache: [Option<AudioClipId>; CACHE_SLOTS],
}

impl Default for ImpactBank {
	fn default() -> Self {
		Self {
			profiles: ImpactMaterial::ALL.map(ImpactMaterial::profile),
			cache: [None; CACHE_SLOTS],
		}
	}
}

impl ImpactBank {
	#[inline]
	pub(crate) const fn profile(&self, material: ImpactMaterial) -> MaterialAcousticProfile {
		self.profiles[material.index()]
	}

	/// Replaces `material`'s acoustic profile and invalidates only cached clips
	/// involving `material`.
	pub(crate) fn set_profile(
		&mut self,
		material: ImpactMaterial,
		profile: MaterialAcousticProfile,
	) {
		let target = material.index();
		self.profiles[target] = profile;

		for other in 0..MATERIAL_COUNT {
			let base = pair_index(target, other) * STRENGTH_BUCKETS;
			self.cache[base..base + STRENGTH_BUCKETS].fill(None);
		}
	}

	/// Resolves the closest timbral bucket and fine linear gain adjustment for
	/// continuous `strength`.
	#[inline]
	pub(crate) fn bucket_and_gain(strength: f32) -> (usize, f32) {
		let clamped = strength.clamp(0.0, 1.0);
		let mut best = 0;
		let mut best_dist = (clamped - BUCKET_LEVELS[0]).abs();

		for (idx, &center) in BUCKET_LEVELS.iter().enumerate().skip(1) {
			let dist = (clamped - center).abs();

			if dist < best_dist {
				best = idx;
				best_dist = dist;
			}
		}

		let center = BUCKET_LEVELS[best];
		let gain_ratio = if center > 0.0 {
			(clamped / center).clamp(MIN_BUCKET_GAIN_RATIO, MAX_BUCKET_GAIN_RATIO)
		} else {
			1.0
		};

		(best, gain_ratio)
	}

	/// Looks up or lazily synthesizes the cached clip for `(first, second, bucket)`.
	pub(crate) fn get_or_synthesize(
		&mut self,
		first: ImpactMaterial,
		second: ImpactMaterial,
		bucket: usize,
		sample_rate: u32,
		register_clip: impl FnOnce(AudioClip) -> AudioClipId,
	) -> AudioClipId {
		let slot = pair_index(first.index(), second.index()) * STRENGTH_BUCKETS + bucket;

		if let Some(id) = self.cache[slot] {
			return id;
		}

		let (lo, hi) = canonical_pair(first, second);
		let clip = synthesize_impact_profiles(
			&self.profiles[lo.index()],
			&self.profiles[hi.index()],
			BUCKET_LEVELS[bucket],
			sample_rate,
			pair_seed(lo.index(), hi.index()) ^ (bucket as u32 + 1),
		);
		let id = register_clip(clip);
		self.cache[slot] = Some(id);
		id
	}

	pub(crate) const fn strength_buckets() -> usize {
		STRENGTH_BUCKETS
	}
}
