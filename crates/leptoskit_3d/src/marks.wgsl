// Surface marks (decal projection): wet prints, growing cracks, torn plaster
// revealing bare wooden/bamboo lattice with a ragged lip, and general tint
// decals. Shared procedural evaluation and PBR lighting joined with either the
// modern depth-reconstructed OBB entry points or the WebGL2 compat quad pass.

const MARK_KIND_WET_PRINT: u32 = 0u;
const MARK_KIND_CRACK: u32 = 1u;
const MARK_KIND_BARE_LATTICE: u32 = 2u;
const MARK_KIND_TINT: u32 = 3u;

struct GpuMark {
	box_r0: vec4<f32>,
	box_r1: vec4<f32>,
	box_r2: vec4<f32>,
	inv_r0: vec4<f32>,
	inv_r1: vec4<f32>,
	inv_r2: vec4<f32>,
	normal_fade: vec4<f32>,
	tangent_opacity: vec4<f32>,
	params: vec4<f32>,
	color_a: vec4<f32>,
	color_b: vec4<f32>,
	kind_seed: vec4<u32>,
}

struct MarkView {
	inv_view_proj: mat4x4<f32>,
}

struct MarkEval {
	// Opaque/recessed replacement linear radiance and coverage [0, 1].
	replace_light: vec3<f32>,
	replace_alpha: f32,
	// Underlying lit surface darkening factor [0, 1] and additive linear radiance.
	keep_wall: f32,
	add_wall: vec3<f32>,
}

fn mark_safe_norm2(v: vec2<f32>, fallback: vec2<f32>) -> vec2<f32> {
	let len2 = dot(v, v);
	if (len2 > 1.0e-12) {
		return v * inverseSqrt(len2);
	}
	return fallback;
}

// Fast deterministic integer hash (identical across Metal, Vulkan, DX12, WebGPU, WebGL2).
fn mark_hash_u32(v: u32) -> u32 {
	var x = v * 747796405u + 2891336453u;
	x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
	return (x >> 22u) ^ x;
}

fn mark_hash_f32(v: u32) -> f32 {
	return f32(mark_hash_u32(v) & 0x00ffffffu) * (1.0 / 16777216.0);
}

fn mark_hash2_seed(seed: u32) -> vec2<f32> {
	return vec2<f32>(
		mark_hash_f32(seed ^ 0x68bc21ebu),
		mark_hash_f32(seed ^ 0x02e5be93u),
	);
}

fn mark_hash_grid(p: vec2<i32>, seed: u32) -> f32 {
	let h = bitcast<u32>(p.x) * 374761393u + bitcast<u32>(p.y) * 668265263u + seed * 1442695041u;
	return mark_hash_f32(h);
}

fn mark_noise2(p: vec2<f32>, seed: u32) -> f32 {
	let fl = floor(p);
	let i = vec2<i32>(i32(fl.x), i32(fl.y));
	let f = p - fl;
	let u = f * f * (3.0 - 2.0 * f);
	let a = mark_hash_grid(i, seed);
	let b = mark_hash_grid(i + vec2<i32>(1, 0), seed);
	let c = mark_hash_grid(i + vec2<i32>(0, 1), seed);
	let d = mark_hash_grid(i + vec2<i32>(1, 1), seed);
	return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Smooth 2D value noise returning `(value, d/dx, d/dy)` analytically in a single
// 4-corner evaluation (avoids finite-difference re-evaluations).
fn mark_noise2_grad(p: vec2<f32>, seed: u32) -> vec3<f32> {
	let fl = floor(p);
	let i = vec2<i32>(i32(fl.x), i32(fl.y));
	let f = p - fl;
	let u = f * f * (3.0 - 2.0 * f);
	let du = 6.0 * f * (1.0 - f);
	let a = mark_hash_grid(i, seed);
	let b = mark_hash_grid(i + vec2<i32>(1, 0), seed);
	let c = mark_hash_grid(i + vec2<i32>(0, 1), seed);
	let d = mark_hash_grid(i + vec2<i32>(1, 1), seed);
	let k0 = b - a;
	let k1 = c - a;
	let k2 = a - b - c + d;
	let val = a + k0 * u.x + k1 * u.y + k2 * u.x * u.y;
	let grad = du * vec2<f32>(k0 + k2 * u.y, k1 + k2 * u.x);
	return vec3<f32>(val, grad.x, grad.y);
}

// Fast dielectric PBR evaluation sharing the scene's directional light, SH
// irradiance, and environment cubemap (skips cubemap tap on matte roughness).
fn shade_mark_pbr(
	albedo: vec3<f32>,
	roughness_in: f32,
	n: vec3<f32>,
	geo_n: vec3<f32>,
	v: vec3<f32>,
	ao: f32,
	spec_strength: f32,
) -> vec3<f32> {
	let roughness = clamp(roughness_in, 0.045, 1.0);
	let alpha = roughness * roughness;
	let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);
	let l = globals.light_direction.xyz;
	let h = safe_normalize(l + v, n);
	let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
	let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
	let v_dot_h = clamp(dot(v, h), 0.0, 1.0);

	let f0 = vec3<f32>(0.04 * spec_strength);
	let fresnel = fresnel_schlick(f0, spec_strength, v_dot_h);
	let spec = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
	let direct = (albedo * (vec3<f32>(1.0) - fresnel) / PI + spec)
		* globals.light_color.rgb * globals.light_direction.w * n_dot_l * bump_light(n, geo_n, l);

	let env_strength = globals.light_color.w;
	let diffuse_env = albedo * irradiance(n) * ao;
	var spec_env = vec3<f32>(0.0);
	if (roughness < 0.84 && spec_strength > 0.05) {
		let r = reflect(-v, n);
		let env_brdf = environment_brdf(f0, spec_strength, roughness, n_dot_v);
		let above = clamp(1.0 + dot(r, geo_n) - min(dot(v, geo_n), 0.0), 0.0, 1.0);
		spec_env = sky_radiance(r, roughness) * env_brdf * (ao * above * above);
	}
	return direct + (diffuse_env + spec_env) * env_strength;
}

// Pure water-film specular reflection (sun GGX glint + sky Fresnel reflection).
fn shade_water_glint(
	roughness_in: f32,
	n: vec3<f32>,
	geo_n: vec3<f32>,
	v: vec3<f32>,
	f0_scalar: f32,
) -> vec3<f32> {
	let roughness = clamp(roughness_in, 0.045, 1.0);
	let alpha = roughness * roughness;
	let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);
	let l = globals.light_direction.xyz;
	let h = safe_normalize(l + v, n);
	let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
	let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
	let v_dot_h = clamp(dot(v, h), 0.0, 1.0);

	let f0 = vec3<f32>(f0_scalar);
	let fresnel = fresnel_schlick(f0, 1.0, v_dot_h);
	let sun_spec = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha)
		* fresnel * globals.light_color.rgb * globals.light_direction.w * n_dot_l * bump_light(n, geo_n, l);

	let r = reflect(-v, n);
	let env_brdf = environment_brdf(f0, 1.0, roughness, n_dot_v);
	let above = clamp(1.0 + dot(r, geo_n) - min(dot(v, geo_n), 0.0), 0.0, 1.0);
	let sky_spec = sky_radiance(r, roughness) * env_brdf * (above * above) * globals.light_color.w;
	return sun_spec + sky_spec;
}

// Encodes surface darkening `keep_linear` + additive linear light `add_light`
// into premultiplied `(rgb, a)` matching the active target encoding.
fn mark_modulate_and_add(keep_linear: f32, add_light: vec3<f32>) -> vec4<f32> {
	let keep = clamp(keep_linear, 0.0, 1.0);
	let safe_add = max(add_light, vec3<f32>(0.0));
	if (globals.params.y < -0.5) {
		return vec4<f32>(safe_add, 1.0 - keep);
	}
	let exposure = max(globals.params.x, 1.0e-4);
	if (globals.params.y <= 0.5) {
		return vec4<f32>(tonemap(safe_add * exposure), 1.0 - keep);
	}
	let keep_srgb = pow(keep, 1.0 / 2.2);
	let ref_base = vec3<f32>(0.18 * keep) / exposure;
	let add_srgb = max(to_target(ref_base + safe_add) - to_target(ref_base), vec3<f32>(0.0));
	return vec4<f32>(add_srgb, 1.0 - keep_srgb);
}

// Kind 0: WetPrint — pressed damp footprint / depression with inward rim
// normals, darkened porous albedo, lowered roughness, and pooled water glint.
fn eval_wet_print(
	mark: GpuMark,
	p: vec2<f32>,
	surf_n: vec3<f32>,
	t_dir: vec3<f32>,
	b_dir: vec3<f32>,
	v: vec3<f32>,
) -> MarkEval {
	let wetness = clamp(mark.params.x, 0.0, 1.0);
	let depth = clamp(mark.params.y, 0.0, 1.0);
	let seed = mark.kind_seed.y ^ mark.kind_seed.z;

	let wobble = (mark_noise2(p * 3.2 + mark_hash2_seed(seed) * 9.0, seed) - 0.5) * 0.12;
	let r = length(vec2<f32>(p.x * 1.12, p.y * 0.96)) + wobble;
	let inside = 1.0 - smoothstep(0.66, 0.84, r);
	let rim_ring = smoothstep(0.46, 0.70, r) * (1.0 - smoothstep(0.70, 0.95, r));

	if (inside + rim_ring <= 0.001) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}

	let rad = mark_safe_norm2(p, vec2<f32>(1.0, 0.0));
	let pool = inside * smoothstep(0.18, 0.85, wetness);
	let rim_slope = depth * 0.80 * rim_ring * (1.0 - 0.55 * pool);
	let meniscus = depth * 0.18 * smoothstep(0.35, 0.68, r) * inside;
	let n_bump = safe_normalize(
		surf_n - (t_dir * rad.x + b_dir * rad.y) * (rim_slope + meniscus),
		surf_n,
	);
	let n_water = safe_normalize(mix(n_bump, surf_n, pool * 0.78), surf_n);

	let soak = clamp(wetness * (inside * 0.95 + rim_ring * 0.45), 0.0, 1.0);
	var keep = mix(1.0, 0.42, soak);

	let l = globals.light_direction.xyz;
	let delta_ndl = dot(n_bump, l) - dot(surf_n, l);
	let rim_shade = clamp(1.0 + min(delta_ndl, 0.0) * 0.65 * rim_ring * depth, 0.35, 1.0);
	keep *= rim_shade;
	let rim_lit = max(delta_ndl, 0.0) * globals.light_color.rgb * globals.light_direction.w
		* 0.22 * rim_ring * depth;

	let wet_roughness = mix(0.28, 0.08, wetness * (0.55 + 0.45 * pool));
	let glint_weight = clamp(wetness * (inside * 0.88 + rim_ring * 0.25), 0.0, 1.0);
	let f0 = mix(0.025, 0.045, pool);
	let water_glint = shade_water_glint(wet_roughness, n_water, surf_n, v, f0) * glint_weight;

	return MarkEval(vec3<f32>(0.0), 0.0, keep, water_glint + rim_lit);
}

struct CrackHit {
	norm_dist: f32,
	dist: f32,
	half_width: f32,
	grad: vec2<f32>,
}

fn eval_crack_segment(
	q: vec2<f32>,
	a: vec2<f32>,
	b: vec2<f32>,
	s0: f32,
	s1: f32,
	growth: f32,
	base_w: f32,
) -> CrackHit {
	if (growth <= s0) {
		return CrackHit(100.0, 10.0, 0.002, vec2<f32>(1.0, 0.0));
	}
	let span = max(s1 - s0, 1.0e-4);
	let t_end = clamp((growth - s0) / span, 0.0, 1.0);
	let ab = (b - a) * t_end;
	let ab_len2 = dot(ab, ab);
	let t = clamp(dot(q - a, ab) / max(ab_len2, 1.0e-6), 0.0, 1.0);
	let diff = (q - a) - ab * t;
	let dist = length(diff);
	let s_at = s0 + (s1 - s0) * t_end * t;
	let tip = clamp((growth - s_at) / max(growth, 1.0e-3), 0.0, 1.0);
	let hw = max(base_w * (0.28 + 0.72 * sqrt(tip)) * (0.45 + 0.55 * growth), 0.002);
	let grad = select(vec2<f32>(1.0, 0.0), diff / dist, dist > 1.0e-5);
	return CrackHit(dist / hw, dist, hw, grad);
}

fn nearest_crack(a: CrackHit, b: CrackHit) -> CrackHit {
	if (b.norm_dist < a.norm_dist) {
		return b;
	}
	return a;
}

fn mark_rot2(v: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
	return vec2<f32>(v.x * cs.x - v.y * cs.y, v.x * cs.y + v.y * cs.x);
}

// Kind 1: Crack — procedural branching fissure extending smoothly from center
// as `growth` advances 0 -> 1 without popping, with dark cavity & crisp bevels.
fn eval_crack(
	mark: GpuMark,
	p: vec2<f32>,
	surf_n: vec3<f32>,
	t_dir: vec3<f32>,
	b_dir: vec3<f32>,
	v: vec3<f32>,
) -> MarkEval {
	let growth = clamp(mark.params.x, 0.0, 1.0);
	let max_r = growth * 0.92 + 0.16;
	if (growth <= 0.001 || dot(p, p) > max_r * max_r) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}
	let depth = clamp(mark.params.y, 0.0, 1.0);
	let seed = mark.kind_seed.y ^ (mark.kind_seed.z * 2654435761u);

	// Single analytical noise+gradient warp gives jagged natural kinks without popping.
	let s_off = mark_hash2_seed(seed) * 19.7;
	let ng = mark_noise2_grad(p * 5.2 + s_off, seed);
	let q = p + vec2<f32>(ng.x - 0.5, ng.y * 0.25) * 0.14;

	// Generate 3 radiating kinked stems + 3 secondary forks using 1 cos/sin + 2D rotations.
	let base_angle = mark_hash_f32(seed + 1u) * 6.2831853;
	var dir = vec2<f32>(cos(base_angle), sin(base_angle));
	let w_main = 0.036 + 0.014 * depth;
	var best = CrackHit(100.0, 10.0, 0.002, vec2<f32>(1.0, 0.0));

	// Stem 0, Stem 1 (+120°), Stem 2 (+240°) with deterministic per-stem kinks & forks.
	let rot120 = vec2<f32>(-0.5, 0.8660254);
	let bend_a = vec2<f32>(0.96, 0.28);
	let bend_b = vec2<f32>(0.95, -0.31);
	let fork_l = vec2<f32>(0.80, 0.60);
	let fork_r = vec2<f32>(0.82, -0.57);

	for (var i = 0u; i < 3u; i += 1u) {
		let odd = (i & 1u) != 0u;
		let mid = dir * select(0.42, 0.37, odd);
		let outer_dir = mark_rot2(dir, select(bend_a, bend_b, odd));
		let tip = mid + outer_dir * select(0.44, 0.40, odd);
		let fork_start = dir * 0.32;
		let fork_tip = fork_start + mark_rot2(dir, select(fork_l, fork_r, odd)) * 0.34;

		best = nearest_crack(best, eval_crack_segment(q, vec2<f32>(0.0), mid, 0.0, 0.46, growth, w_main));
		if (growth > 0.36) {
			best = nearest_crack(best, eval_crack_segment(q, mid, tip, 0.46, 1.0, growth, w_main * 0.78));
			best = nearest_crack(best, eval_crack_segment(q, fork_start, fork_tip, 0.36, 0.90, growth, w_main * 0.62));
		}
		dir = mark_rot2(dir, rot120);
	}

	let box_fade = 1.0 - smoothstep(0.86, 0.99, max(abs(p.x), abs(p.y)));
	let hw = best.half_width;
	let fissure = (1.0 - smoothstep(hw * 0.45, hw, best.dist)) * box_fade;
	let bevel = smoothstep(hw * 0.55, hw * 1.15, best.dist)
		* (1.0 - smoothstep(hw * 1.35, hw * 2.8, best.dist))
		* box_fade;

	if (fissure + bevel <= 0.001) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}

	// Deep shadowed cavity (matte, no cubemap fetch or full SH expansion).
	let fissure_light = vec3<f32>(0.026, 0.023, 0.020)
		* (average_irradiance() * globals.light_color.w * 0.14
			+ globals.light_color.rgb * globals.light_direction.w * 0.02);
	let replace_alpha = clamp(fissure * (0.86 + 0.14 * depth), 0.0, 1.0);

	// Crisp beveled shoulder normals catching raking directional light.
	let n_bevel = safe_normalize(
		surf_n - (t_dir * best.grad.x + b_dir * best.grad.y) * (depth * 0.95 * bevel),
		surf_n,
	);
	let l = globals.light_direction.xyz;
	let delta_ndl = dot(n_bevel, l) - dot(surf_n, l);
	let shadow_bevel = clamp(1.0 + min(delta_ndl, 0.0) * 0.80 * bevel, 0.22, 1.0);
	let keep_wall = shadow_bevel * (1.0 - 0.34 * depth * bevel);
	let add_wall = max(delta_ndl, 0.0) * globals.light_color.rgb * globals.light_direction.w
		* 0.42 * depth * bevel;

	return MarkEval(fissure_light, replace_alpha, keep_wall, add_wall);
}

// Kind 2: BareLattice — irregular torn ragged plaster opening exposing recessed
// crossed woven wooden/bamboo lattice slats over a dark cavity, bordered by a
// chipped raised lip with bevel normals and contact occlusion.
fn eval_bare_lattice(
	mark: GpuMark,
	p: vec2<f32>,
	surf_n: vec3<f32>,
	t_dir: vec3<f32>,
	b_dir: vec3<f32>,
	v: vec3<f32>,
) -> MarkEval {
	let growth = clamp(mark.params.x, 0.0, 1.0);
	let radius = growth * 0.66;
	let lip_w = 0.055 + 0.055 * growth;
	let p_len2 = dot(p, p);
	let outer_bound = radius + 0.20 + lip_w * 2.0;
	if (growth <= 0.001 || p_len2 > outer_bound * outer_bound) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}

	let seed = mark.kind_seed.y ^ (mark.kind_seed.z * 2246822519u);
	let s_off = mark_hash2_seed(seed) * 21.3;
	let n1 = mark_noise2_grad(p * 3.4 + s_off, seed);
	let n2 = mark_noise2_grad(p * 9.5 + s_off * 1.7 + vec2<f32>(13.7, 4.9), seed + 29u);
	let wobble_scale = smoothstep(0.0, 0.12, growth);
	let ragged = ((n1.x - 0.5) * 0.23 + (n2.x - 0.5) * 0.11) * wobble_scale;
	let p_len = sqrt(max(p_len2, 1.0e-12));
	let sd = p_len + ragged - radius;

	if (sd > lip_w * 2.0) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}

	let box_fade = 1.0 - smoothstep(0.88, 0.99, max(abs(p.x), abs(p.y)));
	let opening_mask = (1.0 - smoothstep(-0.014, 0.010, sd)) * box_fade;
	let lip_mask = smoothstep(-0.012, 0.012, sd) * (1.0 - smoothstep(lip_w * 0.55, lip_w, sd)) * box_fade;
	let outer_ao = smoothstep(lip_w * 0.25, lip_w * 0.85, sd)
		* (1.0 - smoothstep(lip_w * 0.95, lip_w * 1.95, sd))
		* box_fade;

	// Compute surface parameters for opening or chipped lip, then shade ONCE!
	var albedo = mark.color_b.rgb;
	var roughness = 0.88;
	var n_surface = surf_n;
	var ao = 1.0;
	var spec_strength = 0.30;

	if (opening_mask > 0.001) {
		let lat_off = mark_hash2_seed(seed + 97u) * 2.0;
		let lat = p * 7.2 + lat_off;
		let cell_i = vec2<i32>(i32(floor(lat.x)), i32(floor(lat.y)));
		let cx = fract(lat.x) - 0.5;
		let cy = fract(lat.y) - 0.5;
		let sw = 0.23;

		let h_mask = 1.0 - smoothstep(sw * 0.76, sw, abs(cy));
		let v_mask = 1.0 - smoothstep(sw * 0.76, sw, abs(cx));
		let slat_mask = max(h_mask, v_mask);

		let h_over = ((cell_i.x + cell_i.y) & 1) == 0;
		let use_h = (h_mask >= v_mask && (v_mask < 0.5 || h_over)) || (v_mask < 0.5 && h_mask > 0.0);

		let grain = 0.86 + 0.26 * sin(select(lat.y, lat.x, use_h) * 6.0 + n2.x * 4.0) * 0.5 + 0.13;
		let slat_slope = select(
			vec2<f32>(clamp(cx / sw, -1.0, 1.0) * 0.58, 0.0),
			vec2<f32>(0.0, clamp(cy / sw, -1.0, 1.0) * 0.58),
			use_h,
		);
		let n_slat = safe_normalize(surf_n + t_dir * slat_slope.x + b_dir * slat_slope.y, surf_n);

		let cross_ao = select(1.0, 0.64, h_mask > 0.2 && v_mask > 0.2 && ((use_h && !h_over) || (!use_h && h_over)));
		let lip_shadow = mix(0.26, 1.0, smoothstep(0.0, 0.14, max(-sd, 0.0)));

		let slat_albedo = mark.color_a.rgb * grain;
		let cavity_albedo = mark.color_a.rgb * 0.055;
		albedo = mix(cavity_albedo, slat_albedo, slat_mask);
		roughness = mix(0.96, 0.72, slat_mask);
		n_surface = safe_normalize(mix(surf_n, n_slat, slat_mask), surf_n);
		ao = mix(0.08, cross_ao, slat_mask) * lip_shadow;
		spec_strength = mix(0.10, 0.45, slat_mask);
	}

	// Analytical torn-edge gradient from value-noise derivatives (0 extra noise calls!).
	var keep_wall = 1.0 - 0.36 * outer_ao;
	var add_wall = vec3<f32>(0.0);
	if (lip_mask + outer_ao > 0.001) {
		let rad_dir = select(vec2<f32>(1.0, 0.0), p / p_len, p_len > 1.0e-5);
		let sd_grad = rad_dir + (n1.yz * (3.4 * 0.23) + n2.yz * (9.5 * 0.11)) * wobble_scale;
		let lip_grad = mark_safe_norm2(sd_grad, rad_dir);

		let crest = smoothstep(0.0, lip_w * 0.65, sd);
		let tilt = mix(-0.92, 0.32, crest) + (n2.x - 0.5) * 0.28;
		let n_lip = safe_normalize(surf_n + (t_dir * lip_grad.x + b_dir * lip_grad.y) * tilt, surf_n);
		let lip_albedo = mark.color_b.rgb * (0.86 + 0.26 * n2.x);
		let lip_ao = mix(0.62, 0.95, crest);

		let lip_blend = lip_mask / max(opening_mask + lip_mask, 1.0e-4);
		albedo = mix(albedo, lip_albedo, lip_blend);
		roughness = mix(roughness, 0.88, lip_blend);
		n_surface = safe_normalize(mix(n_surface, n_lip, lip_blend), surf_n);
		ao = mix(ao, lip_ao, lip_blend);
		spec_strength = mix(spec_strength, 0.30, lip_blend);

		let l = globals.light_direction.xyz;
		let outer_n = safe_normalize(surf_n + (t_dir * lip_grad.x + b_dir * lip_grad.y) * (0.55 * outer_ao), surf_n);
		let delta_ndl = dot(outer_n, l) - dot(surf_n, l);
		keep_wall *= clamp(1.0 + min(delta_ndl, 0.0) * 0.55 * outer_ao, 0.35, 1.0);
		add_wall = max(delta_ndl, 0.0) * globals.light_color.rgb * globals.light_direction.w * 0.28 * outer_ao;
	}

	let replace_alpha = clamp(opening_mask + lip_mask, 0.0, 1.0);
	var replace_light = vec3<f32>(0.0);
	if (replace_alpha > 0.001) {
		replace_light = shade_mark_pbr(albedo, roughness, n_surface, surf_n, v, ao, spec_strength);
	}
	return MarkEval(replace_light, replace_alpha, keep_wall, add_wall);
}

// Kind 3: Tint — general colour/roughness/normal/opacity decal projection.
fn eval_tint(
	mark: GpuMark,
	p: vec2<f32>,
	surf_n: vec3<f32>,
	t_dir: vec3<f32>,
	b_dir: vec3<f32>,
	v: vec3<f32>,
) -> MarkEval {
	let roughness = clamp(mark.params.x, 0.045, 1.0);
	let normal_str = clamp(mark.params.y, -1.0, 1.0);
	let softness = clamp(mark.params.z, 0.0, 1.0);
	let seed = mark.kind_seed.y ^ mark.kind_seed.z;

	let edge_noise = (mark_noise2(p * 4.5 + mark_hash2_seed(seed) * 13.0, seed) - 0.5) * 0.16 * softness;
	let r = length(p) + edge_noise;
	let inner = clamp(1.0 - max(softness, 0.02), 0.0, 0.94);
	let mask = 1.0 - smoothstep(inner, 0.98, r);
	if (mask <= 0.001) {
		return MarkEval(vec3<f32>(0.0), 0.0, 1.0, vec3<f32>(0.0));
	}

	let rad = mark_safe_norm2(p, vec2<f32>(1.0, 0.0));
	let edge_band = smoothstep(max(inner - 0.2, 0.0), 0.96, r) * mask;
	let n_bump = safe_normalize(
		surf_n + (t_dir * rad.x + b_dir * rad.y) * (normal_str * 0.75 * edge_band),
		surf_n,
	);
	let lit = shade_mark_pbr(mark.color_a.rgb, roughness, n_bump, surf_n, v, 1.0, 1.0);
	return MarkEval(lit, mask, 1.0, vec3<f32>(0.0));
}

fn evaluate_mark(
	mark: GpuMark,
	world_pos: vec3<f32>,
	surf_n: vec3<f32>,
	local_xyz: vec3<f32>,
	clip_xy: vec2<f32>,
) -> vec4<f32> {
	let mark_n = mark.normal_fade.xyz;
	let fade_lo = clamp(mark.normal_fade.w, 0.0, 0.96);
	let fade_hi = min(fade_lo + 0.18, 1.0);
	let angle_weight = smoothstep(fade_lo, fade_hi, dot(surf_n, mark_n));
	let depth_weight = 1.0 - smoothstep(0.75, 1.0, abs(local_xyz.z));
	let proj_mask = angle_weight * depth_weight * clamp(mark.tangent_opacity.w, 0.0, 1.0);
	if (proj_mask <= 0.001) {
		discard;
	}

	let raw_t = mark.tangent_opacity.xyz - surf_n * dot(surf_n, mark.tangent_opacity.xyz);
	let t_dir = safe_normalize(raw_t, mark.tangent_opacity.xyz);
	let b_dir = safe_normalize(cross(surf_n, t_dir) * mark.color_b.w, vec3<f32>(0.0, 0.0, 1.0));
	let v = safe_normalize(globals.camera.xyz - world_pos, surf_n);

	let kind = mark.kind_seed.x;
	var res: MarkEval;
	if (kind == MARK_KIND_WET_PRINT) {
		res = eval_wet_print(mark, local_xyz.xy, surf_n, t_dir, b_dir, v);
	} else if (kind == MARK_KIND_CRACK) {
		res = eval_crack(mark, local_xyz.xy, surf_n, t_dir, b_dir, v);
	} else if (kind == MARK_KIND_BARE_LATTICE) {
		res = eval_bare_lattice(mark, local_xyz.xy, surf_n, t_dir, b_dir, v);
	} else {
		res = eval_tint(mark, local_xyz.xy, surf_n, t_dir, b_dir, v);
	}

	let air = any_air_before(world_pos, clip_xy);
	let wall_blend = mark_modulate_and_add(res.keep_wall, res.add_wall * air.a);
	let rep_rgb = to_target(res.replace_light * air.a + air.rgb);
	let r = clamp(res.replace_alpha, 0.0, 1.0);
	let out_rgb = mix(wall_blend.rgb, rep_rgb, r) * proj_mask;
	let out_a = mix(wall_blend.a, 1.0, r) * proj_mask;
	if (out_a <= 0.001 && dot(out_rgb, out_rgb) <= 1.0e-7) {
		discard;
	}
	return vec4<f32>(out_rgb, out_a);
}
