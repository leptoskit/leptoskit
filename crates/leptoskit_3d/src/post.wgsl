// HDR Post-Processing Pipeline:
// - 64-bin log-luminance histogram + exponential auto-exposure (compute)
// - Dual-Kawase 13-tap downsample (with Karis firefly suppression) & 9-tap tent upsample bloom
// - Filmic tonemapping (Khronos PBR Neutral, AgX, ACES Fitted, Extended Reinhard, and
//   Blender's AgX with its Medium High Contrast look)

struct HistogramParams {
	// x: min_log_lum; y: inv_log_lum_range; z: width; w: height.
	bounds: vec4<f32>,
	// x: dt; y: speed_up; z: speed_down; w: key_value.
	adapt: vec4<f32>,
	// x: min_exposure; y: max_exposure; z: enabled (0 or 1); w: reset (0 or 1).
	limits: vec4<f32>,
}

struct ExposureState {
	// x: adapted_exposure; y: avg_luminance; z: pad; w: pad.
	value: vec4<f32>,
}

@group(0) @binding(0) var<uniform> hist_params: HistogramParams;
@group(0) @binding(1) var hdr_input: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> histogram: array<atomic<u32>, 64>;
@group(0) @binding(3) var<storage, read_write> exposure_state: ExposureState;

var<workgroup> local_hist: array<atomic<u32>, 64>;

fn luminance(rgb: vec3<f32>) -> f32 {
	return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@compute @workgroup_size(16, 16, 1)
fn cs_histogram_build(
	@builtin(global_invocation_id) gid: vec3<u32>,
	@builtin(local_invocation_index) lidx: u32,
) {
	if (lidx < 64u) {
		atomicStore(&local_hist[lidx], 0u);
	}
	workgroupBarrier();

	let width = u32(hist_params.bounds.z);
	let height = u32(hist_params.bounds.w);
	if (gid.x < width && gid.y < height) {
		let rgb = textureLoad(hdr_input, vec2<i32>(i32(gid.x), i32(gid.y)), 0).rgb;
		let lum = luminance(max(rgb, vec3<f32>(0.0)));
		var bin = 0u;
		if (lum > 1.0e-4) {
			let log_lum = clamp(
				(log2(lum) - hist_params.bounds.x) * hist_params.bounds.y,
				0.0,
				1.0,
			);
			bin = min(u32(log_lum * 62.0 + 1.0), 63u);
		}
		atomicAdd(&local_hist[bin], 1u);
	}

	workgroupBarrier();

	if (lidx < 64u) {
		let count = atomicLoad(&local_hist[lidx]);
		if (count > 0u) {
			atomicAdd(&histogram[lidx], count);
		}
	}
}

var<workgroup> shared_weighted: array<f32, 64>;
var<workgroup> shared_counts: array<f32, 64>;

@compute @workgroup_size(64, 1, 1)
fn cs_histogram_average(@builtin(local_invocation_index) idx: u32) {
	let count = f32(atomicExchange(&histogram[idx], 0u));
	// Ignore bin 0 (pure black / background) when estimating scene exposure.
	let bin_weight = select(count, 0.0, idx == 0u);
	shared_weighted[idx] = bin_weight * f32(idx);
	shared_counts[idx] = bin_weight;
	workgroupBarrier();

	for (var stride = 32u; stride > 0u; stride >>= 1u) {
		if (idx < stride) {
			shared_weighted[idx] += shared_weighted[idx + stride];
			shared_counts[idx] += shared_counts[idx + stride];
		}
		workgroupBarrier();
	}

	if (idx == 0u) {
		if (hist_params.limits.z < 0.5) {
			exposure_state.value = vec4<f32>(1.0, 0.18, 0.0, 0.0);
			return;
		}
		let total_non_black = shared_counts[0];
		let weighted_bin = select(0.0, shared_weighted[0] / max(total_non_black, 1.0), total_non_black > 0.5);
		let log_range = 1.0 / max(hist_params.bounds.y, 1.0e-5);
		let avg_log = hist_params.bounds.x + max(weighted_bin - 1.0, 0.0) / 62.0 * log_range;
		let avg_lum = select(hist_params.adapt.w, exp2(avg_log), total_non_black > 0.5);
		let target_exp = clamp(
			hist_params.adapt.w / max(avg_lum, 1.0e-4),
			hist_params.limits.x,
			hist_params.limits.y,
		);
		let prev = select(exposure_state.value.x, target_exp, hist_params.limits.w > 0.5 || exposure_state.value.x <= 0.0);
		let speed = select(hist_params.adapt.z, hist_params.adapt.y, target_exp < prev);
		let factor = 1.0 - exp(-max(hist_params.adapt.x, 0.0) * speed);
		let adapted = select(mix(prev, target_exp, clamp(factor, 0.0, 1.0)), target_exp, hist_params.adapt.x <= 0.0);
		exposure_state.value = vec4<f32>(adapted, avg_lum, 0.0, 0.0);
	}
}

// --- Full-screen bloom & composite render passes ---

struct PostParams {
	// x: 1/width; y: 1/height; z: threshold; w: soft_knee.
	texel_bloom: vec4<f32>,
	// x: bloom_intensity; y: manual_exposure; z: tonemap_mode (0..4); w: encode_srgb (0/1).
	composite: vec4<f32>,
	// x: auto_exposure_enabled (0/1); y: bloom_enabled (0/1); z: filter_radius; w: unused.
	flags: vec4<f32>,
}

@group(0) @binding(0) var<uniform> post: PostParams;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var aux_tex: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var<storage, read> read_exposure: ExposureState;
@group(0) @binding(5) var bloom_dst: texture_storage_2d<rgba16float, write>;

struct FullscreenOut {
	@builtin(position) clip: vec4<f32>,
	@location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) idx: u32) -> FullscreenOut {
	let x = f32((idx << 1u) & 2u);
	let y = f32(idx & 2u);
	var out: FullscreenOut;
	out.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
	out.uv = vec2<f32>(x, y);
	return out;
}

fn karis_weight(rgb: vec3<f32>) -> f32 {
	let l = max(max(rgb.r, rgb.g), rgb.b);
	return 1.0 / (1.0 + l);
}

fn soft_threshold(rgb: vec3<f32>, threshold: f32, knee_ratio: f32) -> vec3<f32> {
	let br = max(rgb.r, max(rgb.g, rgb.b));
	let knee = max(threshold * knee_ratio, 1.0e-5);
	let soft = clamp(br - threshold + knee, 0.0, 2.0 * knee);
	let contrib = max(soft * soft / (4.0 * knee), br - threshold);
	return rgb * (max(contrib, 0.0) / max(br, 1.0e-5));
}

fn downsample_13_tap(uv: vec2<f32>, dx: vec2<f32>, use_karis: bool) -> vec3<f32> {
	let a = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * dx.x,  2.0 * dx.y), 0.0).rgb;
	let b = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 0.0,         2.0 * dx.y), 0.0).rgb;
	let c = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 2.0 * dx.x,  2.0 * dx.y), 0.0).rgb;
	let d = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * dx.x,  0.0       ), 0.0).rgb;
	let e = textureSampleLevel(src_tex, linear_sampler, uv,                                        0.0).rgb;
	let f = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 2.0 * dx.x,  0.0       ), 0.0).rgb;
	let g = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-2.0 * dx.x, -2.0 * dx.y), 0.0).rgb;
	let h = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 0.0,        -2.0 * dx.y), 0.0).rgb;
	let i = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 2.0 * dx.x, -2.0 * dx.y), 0.0).rgb;
	let j = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-dx.x,        dx.y      ), 0.0).rgb;
	let k = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( dx.x,        dx.y      ), 0.0).rgb;
	let l = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-dx.x,       -dx.y      ), 0.0).rgb;
	let m = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( dx.x,       -dx.y      ), 0.0).rgb;

	if (use_karis) {
		let g0 = (j + k + l + m) * 0.25;
		let g1 = (a + b + d + e) * 0.25;
		let g2 = (b + c + e + f) * 0.25;
		let g3 = (d + e + g + h) * 0.25;
		let g4 = (e + f + h + i) * 0.25;
		let w0 = karis_weight(g0) * 0.5;
		let w1 = karis_weight(g1) * 0.125;
		let w2 = karis_weight(g2) * 0.125;
		let w3 = karis_weight(g3) * 0.125;
		let w4 = karis_weight(g4) * 0.125;
		return (g0 * w0 + g1 * w1 + g2 * w2 + g3 * w3 + g4 * w4) / max(w0 + w1 + w2 + w3 + w4, 1.0e-5);
	}

	return e * 0.125
		+ (a + c + g + i) * 0.03125
		+ (b + d + f + h) * 0.0625
		+ (j + k + l + m) * 0.125;
}

fn upsample_9_tap(uv: vec2<f32>, r: vec2<f32>) -> vec3<f32> {
	let a = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-r.x,  r.y), 0.0).rgb;
	let b = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 0.0,  r.y), 0.0).rgb;
	let c = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( r.x,  r.y), 0.0).rgb;
	let d = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-r.x,  0.0), 0.0).rgb;
	let e = textureSampleLevel(src_tex, linear_sampler, uv,                         0.0).rgb;
	let f = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( r.x,  0.0), 0.0).rgb;
	let g = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>(-r.x, -r.y), 0.0).rgb;
	let h = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( 0.0, -r.y), 0.0).rgb;
	let i = textureSampleLevel(src_tex, linear_sampler, uv + vec2<f32>( r.x, -r.y), 0.0).rgb;
	return (e * 4.0 + (b + d + f + h) * 2.0 + (a + c + g + i)) * (1.0 / 16.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_prefilter(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = textureDimensions(bloom_dst);
	if (gid.x >= dims.x || gid.y >= dims.y) {
		return;
	}
	let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims);
	let sampled = max(downsample_13_tap(uv, post.texel_bloom.xy, true), vec3<f32>(0.0));
	let bright = soft_threshold(sampled, post.texel_bloom.z, post.texel_bloom.w);
	textureStore(bloom_dst, vec2<i32>(gid.xy), vec4<f32>(bright, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = textureDimensions(bloom_dst);
	if (gid.x >= dims.x || gid.y >= dims.y) {
		return;
	}
	let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims);
	let sampled = max(downsample_13_tap(uv, post.texel_bloom.xy, false), vec3<f32>(0.0));
	textureStore(bloom_dst, vec2<i32>(gid.xy), vec4<f32>(sampled, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_bloom_upsample(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = textureDimensions(bloom_dst);
	if (gid.x >= dims.x || gid.y >= dims.y) {
		return;
	}
	let uv = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(dims);
	let tent = upsample_9_tap(uv, post.texel_bloom.xy * post.flags.z);
	let base = textureSampleLevel(aux_tex, linear_sampler, uv, 0.0).rgb;
	textureStore(bloom_dst, vec2<i32>(gid.xy), vec4<f32>(base + tent, 1.0));
}

// --- Filmic Tonemappers ---

fn tonemap_pbr_neutral(color: vec3<f32>) -> vec3<f32> {
	let start = 0.76;
	let desaturation = 0.15;
	let x = min(color.r, min(color.g, color.b));
	let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
	var mapped = max(color - offset, vec3<f32>(0.0));
	let peak = max(mapped.r, max(mapped.g, mapped.b));
	if (peak < start) {
		return mapped;
	}
	let d = 1.0 - start;
	let new_peak = 1.0 - d * d / (peak + d - start);
	mapped *= new_peak / peak;
	let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
	return mix(mapped, vec3<f32>(new_peak), g);
}

// AgX (Troy Sobotka / Blender 4.0): inset matrix -> log2 curve -> 6th-order polynomial -> outset.
fn agx_default_contrast(x: vec3<f32>) -> vec3<f32> {
	let x2 = x * x;
	let x4 = x2 * x2;
	return 15.5 * x4 * x2
		- 40.14 * x4 * x
		+ 31.96 * x4
		- 6.868 * x2 * x
		+ 0.4298 * x2
		+ 0.1191 * x
		- 0.00232;
}

fn tonemap_agx(color_in: vec3<f32>) -> vec3<f32> {
	let inset = mat3x3<f32>(
		vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
		vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
		vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
	);
	let outset = mat3x3<f32>(
		vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
		vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
		vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
	);
	let min_ev = -12.47393;
	let max_ev = 4.026069;
	var v = inset * max(color_in, vec3<f32>(1.0e-10));
	v = clamp(log2(v), vec3<f32>(min_ev), vec3<f32>(max_ev));
	v = (v - min_ev) / (max_ev - min_ev);
	v = agx_default_contrast(v);
	v = outset * v;
	return pow(clamp(v, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

// ACES Fitted (Stephen Hill / BakingLab sRGB -> AP1 -> RRT+ODT -> sRGB).
fn tonemap_aces(color_in: vec3<f32>) -> vec3<f32> {
	let aces_input = mat3x3<f32>(
		vec3<f32>(0.59719, 0.07600, 0.02840),
		vec3<f32>(0.35458, 0.90834, 0.13383),
		vec3<f32>(0.04823, 0.01566, 0.83777),
	);
	let aces_output = mat3x3<f32>(
		vec3<f32>(1.60475, -0.10208, -0.00327),
		vec3<f32>(-0.53108, 1.10813, -0.07276),
		vec3<f32>(-0.07367, -0.00605, 1.07602),
	);
	let v = aces_input * max(color_in, vec3<f32>(0.0));
	let a = v * (v + 0.0245786) - 0.000090537;
	let b = v * (0.983729 * v + 0.4329510) + 0.238081;
	return clamp(aces_output * (a / b), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_reinhard(color_in: vec3<f32>) -> vec3<f32> {
	let c = max(color_in, vec3<f32>(0.0));
	return c / (c + vec3<f32>(1.0));
}

// Blender's AgX view with its Medium High Contrast look, by formula, so that a
// scene can be compared with its Blender render. `tests/tone_curve.rs` holds
// what Blender itself makes of thirty colours, and works these constants out.
//
// The matrices are combined from Filament's AgX ones (filament/src/ToneMapper.cpp,
// Copyright (C) 2021 The Android Open Source Project, Apache License 2.0, see
// LICENSE-filament), which work on Rec. 2020, and changed to take and give Rec. 709.
// Filament's own comment says it took them from Blender's implementation of AgX,
// AgXBaseRec2020.py in https://github.com/EaryChow/AgX_LUT_Gen, which states no
// licence. They are taken from Filament here, and nothing from Blender's tables.

// Rec. 709 to Rec. 2020, then AgX's inset, which mixes the channels a little so
// that bright saturated light turns pale instead of sticking at one hue.
const AGX_BLENDER_INSET = mat3x3<f32>(
	vec3<f32>(0.544814746, 0.140416948, 0.088810420),
	vec3<f32>(0.373787398, 0.754137555, 0.178871756),
	vec3<f32>(0.081397855, 0.105445497, 0.732317824),
);
// AgX's outset, which gives most of that saturation back, then Rec. 2020 to 709.
const AGX_BLENDER_OUTSET = mat3x3<f32>(
	vec3<f32>(1.964887412, -0.299313365, -0.164352743),
	vec3<f32>(-0.855988496, 1.326397965, -0.238183969),
	vec3<f32>(-0.108898916, -0.027084600, 1.402536712),
);
// log2(0.18): mid-grey, which the curve leaves where it is.
const AGX_BLENDER_MID_GREY_LOG2 = -2.473931188;
// The Medium High Contrast look: it spreads the stops from mid-grey.
const AGX_BLENDER_CONTRAST = 1.2;
// The curve is black at the first of these stops and white at the second.
const AGX_BLENDER_STOPS = vec2<f32>(-10.0, 6.5);
// Slope at mid-grey: 2.4 across the whole range, so 2.4 / 16.5 for each stop.
const AGX_BLENDER_SLOPE = 0.145454545;
// Mid-grey on the display: 0.18 ^ (1 / 2.4).
const AGX_BLENDER_MID_GREY = 0.489437090;
// How far below and above mid-grey the two halves of the curve level off. With
// these, they pass through black and white at AGX_BLENDER_STOPS.
const AGX_BLENDER_TOE = 0.565675607;
const AGX_BLENDER_SHOULDER = 0.715198286;
// How much of the hue the curve shifted is put back. Measured, not derived: a sweep
// from 0 to 0.8 against Blender 5.1.1 on 5,865 colours (greys, 24 hues at 6
// saturations and 25 levels, and sunset, clay, skin, and leaf ranges). 0.6 to 0.7 are
// nearly as close. Checked on 6,465 other colours, which took no part in the choice:
// 0.7 in 255 off on average there, as on the first set.
const AGX_BLENDER_HUE_KEPT = 0.65;

// Where each channel lies between the lowest (0) and the highest (1).
fn channel_order(color: vec3<f32>) -> vec3<f32> {
	let low = min(color.r, min(color.g, color.b));
	let high = max(color.r, max(color.g, color.b));
	return (color - low) / max(high - low, 1.0e-10);
}

fn tonemap_agx_medium_high_contrast(color_in: vec3<f32>) -> vec3<f32> {
	// The brightest half float, so that an overflowed highlight is white.
	let scene = AGX_BLENDER_INSET * clamp(color_in, vec3<f32>(0.0), vec3<f32>(65504.0));
	let stops = clamp(
		(log2(max(scene, vec3<f32>(1.0e-10))) - AGX_BLENDER_MID_GREY_LOG2) * AGX_BLENDER_CONTRAST,
		vec3<f32>(AGX_BLENDER_STOPS.x),
		vec3<f32>(AGX_BLENDER_STOPS.y),
	);
	// An S-curve in stops, x / (1 + x^1.5)^(2/3) on each side of mid-grey.
	let limit = select(
		vec3<f32>(AGX_BLENDER_SHOULDER),
		vec3<f32>(AGX_BLENDER_TOE),
		stops < vec3<f32>(0.0),
	);
	let x = abs(stops) * AGX_BLENDER_SLOPE / limit;
	let s = x / pow(1.0 + x * sqrt(x), vec3<f32>(2.0 / 3.0));
	let encoded = AGX_BLENDER_MID_GREY + sign(stops) * limit * s;
	let formed = pow(max(encoded, vec3<f32>(0.0)), vec3<f32>(2.4));

	// A curve on each channel turns hues: orange goes yellow as it brightens.
	// Keep the highest and lowest channels, which are the brightness and the
	// saturation, and move the one between them back towards where it was.
	let order = channel_order(mix(
		channel_order(formed),
		channel_order(scene),
		AGX_BLENDER_HUE_KEPT,
	));
	let low = min(formed.r, min(formed.g, formed.b));
	let high = max(formed.r, max(formed.g, formed.b));
	let display = AGX_BLENDER_OUTSET * mix(vec3<f32>(low), vec3<f32>(high), order);
	return clamp(display, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
	let c = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
	let low = c * 12.92;
	let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
	return select(high, low, c <= vec3<f32>(0.0031308));
}

// What the camera's exposure and the automatic one multiply light by.
fn exposure() -> f32 {
	return post.composite.y * select(1.0, read_exposure.value.x, post.flags.x > 0.5);
}

// `lit` with bloom added to it, as the target shows it. `hdr_alpha` is the scene's.
fn finished(lit: vec3<f32>, hdr_alpha: f32, uv: vec2<f32>) -> vec4<f32> {
	var color = lit;
	var bloom_added = vec3<f32>(0.0);
	if (post.flags.y > 0.5) {
		let bloom = max(textureSampleLevel(aux_tex, linear_sampler, uv, 0.0).rgb, vec3<f32>(0.0));
		bloom_added = bloom * (post.composite.x * exposure());
		color += bloom_added;
	}
	let mode = u32(post.composite.z + 0.5);
	switch mode {
		case 1u: { color = tonemap_agx(color); }
		case 2u: { color = tonemap_aces(color); }
		case 3u: { color = tonemap_reinhard(color); }
		case 4u: { color = tonemap_agx_medium_high_contrast(color); }
		default: { color = tonemap_pbr_neutral(color); }
	}
	if (post.composite.w > 0.5) {
		color = linear_to_srgb(color);
	}
	let bloom_peak = max(bloom_added.r, max(bloom_added.g, bloom_added.b));
	// A picture mixed over time has no holes, and counts its frames here, from 1 or
	// from -1 down.
	let out_alpha = clamp(max(abs(hdr_alpha), min(bloom_peak, 1.0)), 0.0, 1.0);
	return vec4<f32>(color, out_alpha);
}

@fragment
fn fs_composite(in: FullscreenOut) -> @location(0) vec4<f32> {
	let hdr = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0);
	return finished(max(hdr.rgb, vec3<f32>(0.0)) * exposure(), hdr.a, in.uv);
}
