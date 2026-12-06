// HDR Post-Processing Pipeline:
// - 64-bin log-luminance histogram + exponential auto-exposure (compute)
// - Dual-Kawase 13-tap downsample (with Karis firefly suppression) & 9-tap tent upsample bloom
// - Filmic tonemapping (Khronos PBR Neutral, AgX, ACES Fitted, Extended Reinhard)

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
	// x: bloom_intensity; y: manual_exposure; z: tonemap_mode (0..3); w: encode_srgb (0/1).
	composite: vec4<f32>,
	// x: auto_exposure_enabled (0/1); y: bloom_enabled (0/1); z: filter_radius; w: unused.
	flags: vec4<f32>,
}

@group(0) @binding(0) var<uniform> post: PostParams;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var aux_tex: texture_2d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var<storage, read> read_exposure: ExposureState;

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

@fragment
fn fs_bloom_prefilter(in: FullscreenOut) -> @location(0) vec4<f32> {
	let dx = post.texel_bloom.xy;
	let sampled = max(downsample_13_tap(in.uv, dx, true), vec3<f32>(0.0));
	let bright = soft_threshold(sampled, post.texel_bloom.z, post.texel_bloom.w);
	return vec4<f32>(bright, 1.0);
}

@fragment
fn fs_bloom_downsample(in: FullscreenOut) -> @location(0) vec4<f32> {
	let sampled = max(downsample_13_tap(in.uv, post.texel_bloom.xy, false), vec3<f32>(0.0));
	return vec4<f32>(sampled, 1.0);
}

@fragment
fn fs_bloom_upsample(in: FullscreenOut) -> @location(0) vec4<f32> {
	let r = post.texel_bloom.xy * post.flags.z;
	let a = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-r.x,  r.y), 0.0).rgb;
	let b = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( 0.0,  r.y), 0.0).rgb;
	let c = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( r.x,  r.y), 0.0).rgb;
	let d = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-r.x,  0.0), 0.0).rgb;
	let e = textureSampleLevel(src_tex, linear_sampler, in.uv,                         0.0).rgb;
	let f = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( r.x,  0.0), 0.0).rgb;
	let g = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-r.x, -r.y), 0.0).rgb;
	let h = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( 0.0, -r.y), 0.0).rgb;
	let i = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( r.x, -r.y), 0.0).rgb;
	let tent = (e * 4.0 + (b + d + f + h) * 2.0 + (a + c + g + i)) * (1.0 / 16.0);
	let base = textureSampleLevel(aux_tex, linear_sampler, in.uv, 0.0).rgb;
	return vec4<f32>(base + tent, 1.0);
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

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
	let c = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
	let low = c * 12.92;
	let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
	return select(high, low, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_composite(in: FullscreenOut) -> @location(0) vec4<f32> {
	let hdr = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0);
	let auto_exp = select(1.0, read_exposure.value.x, post.flags.x > 0.5);
	let exposure = post.composite.y * auto_exp;
	var color = max(hdr.rgb, vec3<f32>(0.0)) * exposure;
	var bloom_added = vec3<f32>(0.0);
	if (post.flags.y > 0.5) {
		let bloom = max(textureSampleLevel(aux_tex, linear_sampler, in.uv, 0.0).rgb, vec3<f32>(0.0));
		bloom_added = bloom * (post.composite.x * exposure);
		color += bloom_added;
	}
	let mode = u32(post.composite.z + 0.5);
	switch mode {
		case 1u: { color = tonemap_agx(color); }
		case 2u: { color = tonemap_aces(color); }
		case 3u: { color = tonemap_reinhard(color); }
		default: { color = tonemap_pbr_neutral(color); }
	}
	if (post.composite.w > 0.5) {
		color = linear_to_srgb(color);
	}
	let bloom_peak = max(bloom_added.r, max(bloom_added.g, bloom_added.b));
	let out_alpha = clamp(max(hdr.a, min(bloom_peak, 1.0)), 0.0, 1.0);
	return vec4<f32>(color, out_alpha);
}
