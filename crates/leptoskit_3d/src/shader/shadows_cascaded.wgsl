// Real shadow maps: the sun's cascades and the spot lights' shared atlas,
// both filtered. The maps themselves are drawn with `shadow_csm.wgsl`.

struct LightingHeader {
	cascade_vp: array<mat4x4<f32>, 4>,
	// View-space far distance of each cascade [0..3].
	cascade_splits: vec4<f32>,
	// x: shadows_enabled (0/1); y: depth_bias; z: normal_bias; w: pcf_radius.
	shadow_params: vec4<f32>,
	// x: cascade_count; y: inv_csm_resolution; z: pcss_light_size; w: light_count.
	shadow_extra: vec4<f32>,
	// x: near; y: far; z: inv_log_far_over_near; w: viewport_w.
	cluster_params: vec4<f32>,
	// x: viewport_h; y: local_shadow_count; z: viewport_x; w: viewport_y.
	cluster_params2: vec4<f32>,
	local_shadow_vp: array<mat4x4<f32>, 16>,
	// xy: atlas tile uv origin; zw: atlas tile uv size.
	local_shadow_rect: array<vec4<f32>, 16>,
}

@group(3) @binding(0) var<uniform> lighting: LightingHeader;
@group(3) @binding(4) var csm_shadow_map: texture_depth_2d_array;
@group(3) @binding(5) var shadow_cmp_sampler: sampler_comparison;
@group(3) @binding(6) var local_shadow_atlas: texture_depth_2d;

// 9-tap Vogel disk offsets for smooth PCF filtering without grid banding.
const VOGEL_OFFSETS: array<vec2<f32>, 9> = array<vec2<f32>, 9>(
	vec2<f32>(0.0, 0.0),
	vec2<f32>(0.333, 0.0),
	vec2<f32>(-0.348, 0.324),
	vec2<f32>(0.049, -0.575),
	vec2<f32>(0.453, 0.491),
	vec2<f32>(-0.742, -0.072),
	vec2<f32>(0.506, -0.642),
	vec2<f32>(0.135, 0.871),
	vec2<f32>(-0.785, -0.520),
);

fn sample_cascade_pcf(world_pos: vec3<f32>, normal: vec3<f32>, cascade: u32) -> f32 {
	let biased = world_pos + normal * lighting.shadow_params.z;
	let clip = lighting.cascade_vp[cascade] * vec4<f32>(biased, 1.0);
	let ndc = clip.xyz / max(clip.w, 1.0e-5);
	let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
	if (any(uv < vec2<f32>(0.001)) || any(uv > vec2<f32>(0.999)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
		return 1.0;
	}
	let ref_depth = clamp(ndc.z - lighting.shadow_params.y, 0.0, 1.0);
	let pcss_boost = 1.0 + lighting.shadow_extra.z * f32(cascade + 1u) * 0.35;
	let radius = lighting.shadow_params.w * lighting.shadow_extra.y * pcss_boost;
	var vis = 0.0;
	for (var i = 0u; i < 9u; i += 1u) {
		let offset = VOGEL_OFFSETS[i] * radius;
		vis += textureSampleCompareLevel(
			csm_shadow_map,
			shadow_cmp_sampler,
			uv + offset,
			i32(cascade),
			ref_depth,
		);
	}
	return vis * (1.0 / 9.0);
}

// How much of the sun reaches a point, from 0 to 1. Takes no material or
// varyings, so anything drawn in the scene can ask.
fn sun_visibility(world_pos: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	if (lighting.shadow_params.x < 0.5) {
		return 1.0;
	}
	let count = max(u32(lighting.shadow_extra.x + 0.5), 1u);
	var cascade = count - 1u;
	if (view_depth < lighting.cascade_splits.x) {
		cascade = 0u;
	} else if (count > 1u && view_depth < lighting.cascade_splits.y) {
		cascade = 1u;
	} else if (count > 2u && view_depth < lighting.cascade_splits.z) {
		cascade = 2u;
	}
	let primary = sample_cascade_pcf(world_pos, normal, cascade);
	if (cascade + 1u < count) {
		let split_end = lighting.cascade_splits[cascade];
		let blend_band = split_end * 0.1;
		let t = clamp((view_depth - (split_end - blend_band)) / max(blend_band, 1.0e-4), 0.0, 1.0);
		if (t > 0.0) {
			let next_vis = sample_cascade_pcf(world_pos, normal, cascade + 1u);
			return mix(primary, next_vis, t);
		}
	}
	return primary;
}

fn sample_local_shadow(world_pos: vec3<f32>, normal: vec3<f32>, slot: u32) -> f32 {
	let biased = world_pos + normal * lighting.shadow_params.z;
	let clip = lighting.local_shadow_vp[slot] * vec4<f32>(biased, 1.0);
	if (clip.w <= 1.0e-4) {
		return 1.0;
	}
	let ndc = clip.xyz / clip.w;
	let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
	if (any(local_uv < vec2<f32>(0.002)) || any(local_uv > vec2<f32>(0.998)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
		return 1.0;
	}
	let rect = lighting.local_shadow_rect[slot];
	let atlas_uv = rect.xy + local_uv * rect.zw;
	let ref_depth = clamp(ndc.z - lighting.shadow_params.y * 1.5, 0.0, 1.0);
	let radius = lighting.shadow_params.w * (1.0 / 2048.0);
	var vis = 0.0;
	for (var i = 0u; i < 9u; i += 1u) {
		let off = VOGEL_OFFSETS[i] * radius;
		vis += textureSampleCompareLevel(
			local_shadow_atlas,
			shadow_cmp_sampler,
			atlas_uv + off,
			ref_depth,
		);
	}
	return vis * (1.0 / 9.0);
}
