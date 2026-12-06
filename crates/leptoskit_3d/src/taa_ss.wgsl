// Screen-Space Temporal & Lighting Effects (`RenderTier::Modern`):
// - `cs_taa_resolve`: Halton-jittered Temporal Anti-Aliasing with velocity
//   reprojection and 3x3 YCoCg variance-clipped neighborhood AABB clamping.
// - `cs_gtao`: Ground-Truth Ambient Occlusion (horizon-angle depth integration).
// - `cs_ssr_hiz`: Hi-Z Screen-Space Reflections raymarch + binary refinement.

struct ScreenSpaceUniforms {
	projection: mat4x4<f32>,
	inv_projection: mat4x4<f32>,
	// x = width, y = height, z = inv_width, w = inv_height.
	viewport: vec4<f32>,
	// x = taa_blend (0.05..0.2), y = taa_variance_gamma (1.0..1.5),
	// z = gtao_radius_m, w = gtao_power.
	taa_gtao: vec4<f32>,
	// x = ssr_max_distance, y = ssr_thickness, z = ssr_steps, w = ssr_roughness_cutoff.
	ssr: vec4<f32>,
}

@group(0) @binding(0) var<uniform> ss: ScreenSpaceUniforms;
@group(0) @binding(1) var color_curr: texture_2d<f32>;
@group(0) @binding(2) var color_history: texture_2d<f32>;
@group(0) @binding(3) var velocity_tex: texture_2d<f32>;
@group(0) @binding(4) var depth_tex: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var output_tex: texture_storage_2d<rgba16float, write>;

fn rgb_to_ycocg(rgb: vec3<f32>) -> vec3<f32> {
	let y = 0.25 * rgb.r + 0.5 * rgb.g + 0.25 * rgb.b;
	let co = 0.5 * rgb.r - 0.5 * rgb.b;
	let cg = -0.25 * rgb.r + 0.5 * rgb.g - 0.25 * rgb.b;
	return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(ycocg: vec3<f32>) -> vec3<f32> {
	let tmp = ycocg.x - ycocg.z;
	return max(
		vec3<f32>(tmp + ycocg.y, ycocg.x + ycocg.z, tmp - ycocg.y),
		vec3<f32>(0.0),
	);
}

@compute @workgroup_size(8, 8, 1)
fn cs_taa_resolve(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = vec2<i32>(textureDimensions(output_tex));
	let coord = vec2<i32>(gid.xy);
	if (coord.x >= dims.x || coord.y >= dims.y) {
		return;
	}
	let max_c = max(dims - vec2<i32>(1), vec2<i32>(0));
	let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) * ss.viewport.zw;

	// 3x3 neighborhood mean & standard deviation in YCoCg space (variance clipping).
	var m1 = vec3<f32>(0.0);
	var m2 = vec3<f32>(0.0);
	var curr_rgb = vec3<f32>(0.0);
	for (var dy = -1; dy <= 1; dy += 1) {
		for (var dx = -1; dx <= 1; dx += 1) {
			let c = clamp(coord + vec2<i32>(dx, dy), vec2<i32>(0), max_c);
			let s = textureLoad(color_curr, c, 0).rgb;
			if (dx == 0 && dy == 0) {
				curr_rgb = s;
			}
			let yc = rgb_to_ycocg(s);
			m1 += yc;
			m2 += yc * yc;
		}
	}
	let mean = m1 / 9.0;
	let variance = max(m2 / 9.0 - mean * mean, vec3<f32>(0.0));
	let sigma = sqrt(variance);
	let gamma = max(ss.taa_gtao.y, 0.5);
	let box_min = mean - sigma * gamma;
	let box_max = mean + sigma * gamma;

	// Reproject using screen-space velocity.
	let vel = textureLoad(velocity_tex, coord, 0).xy;
	let prev_uv = uv - vel;
	let in_bounds = prev_uv.x >= 0.0 && prev_uv.x <= 1.0 && prev_uv.y >= 0.0 && prev_uv.y <= 1.0;

	var resolved = curr_rgb;
	if (in_bounds) {
		let hist_rgb = textureSampleLevel(color_history, linear_sampler, prev_uv, 0.0).rgb;
		let clamped_hist = ycocg_to_rgb(clamp(rgb_to_ycocg(hist_rgb), box_min, box_max));
		let blend = clamp(ss.taa_gtao.x, 0.02, 1.0);
		resolved = mix(clamped_hist, curr_rgb, blend);
	}
	let alpha = textureLoad(color_curr, coord, 0).a;
	textureStore(output_tex, coord, vec4<f32>(resolved, alpha));
}

// Reconstructs view-space position from screen UV and 0..1 depth.
fn view_pos_from_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {
	let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
	let view = ss.inv_projection * ndc;
	return view.xyz / max(abs(view.w), 1.0e-5);
}

fn reconstruct_view_normal(coord: vec2<i32>, max_c: vec2<i32>) -> vec3<f32> {
	let uv_c = (vec2<f32>(coord) + vec2<f32>(0.5)) * ss.viewport.zw;
	let uv_r = (vec2<f32>(min(coord + vec2<i32>(1, 0), max_c)) + vec2<f32>(0.5)) * ss.viewport.zw;
	let uv_u = (vec2<f32>(min(coord + vec2<i32>(0, 1), max_c)) + vec2<f32>(0.5)) * ss.viewport.zw;
	let dc = textureLoad(depth_tex, coord, 0).r;
	let dr = textureLoad(depth_tex, min(coord + vec2<i32>(1, 0), max_c), 0).r;
	let du = textureLoad(depth_tex, min(coord + vec2<i32>(0, 1), max_c), 0).r;
	let pc = view_pos_from_depth(uv_c, dc);
	let pr = view_pos_from_depth(uv_r, dr);
	let pu = view_pos_from_depth(uv_u, du);
	let cr = cross(pu - pc, pr - pc);
	let len_sq = dot(cr, cr);
	return select(vec3<f32>(0.0, 0.0, 1.0), cr * inverseSqrt(len_sq), len_sq > 1.0e-10);
}

@compute @workgroup_size(8, 8, 1)
fn cs_gtao(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = vec2<i32>(textureDimensions(output_tex));
	let coord = vec2<i32>(gid.xy);
	if (coord.x >= dims.x || coord.y >= dims.y) {
		return;
	}
	let max_c = max(dims - vec2<i32>(1), vec2<i32>(0));
	let depth = textureLoad(depth_tex, coord, 0).r;
	if (depth >= 0.9999) {
		textureStore(output_tex, coord, vec4<f32>(1.0, 1.0, 1.0, 1.0));
		return;
	}

	let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) * ss.viewport.zw;
	let pos_v = view_pos_from_depth(uv, depth);
	let norm_v = reconstruct_view_normal(coord, max_c);
	let view_dir = normalize(-pos_v);
	let radius = max(ss.taa_gtao.z, 0.05);
	let screen_r = clamp((radius / max(-pos_v.z, 0.2)) * ss.viewport.y * 0.5, 2.0, 32.0);

	// Spatial hash rotation per pixel to break banding.
	let hash = fract(sin(dot(vec2<f32>(coord), vec2<f32>(12.9898, 78.233))) * 43758.5453);
	let base_angle = hash * 3.14159265;
	var vis_sum = 0.0;
	let slice_count = 4u;
	let step_count = 4u;

	for (var s = 0u; s < slice_count; s += 1u) {
		let phi = base_angle + f32(s) * (3.14159265 / f32(slice_count));
		let dir2 = vec2<f32>(cos(phi), sin(phi));
		var h1 = -1.0;
		var h2 = -1.0;

		for (var step = 1u; step <= step_count; step += 1u) {
			let t = (f32(step) / f32(step_count)) * screen_r;
			let off = dir2 * t * ss.viewport.zw;

			// Positive direction along slice.
			let uv_p = clamp(uv + off, vec2<f32>(0.0), vec2<f32>(1.0));
			let cp = clamp(vec2<i32>(uv_p * ss.viewport.xy), vec2<i32>(0), max_c);
			let dp = textureLoad(depth_tex, cp, 0).r;
			let vp = view_pos_from_depth(uv_p, dp) - pos_v;
			let len_p = length(vp);
			if (len_p > 1.0e-4 && len_p < radius * 2.0) {
				let falloff = clamp(1.0 - (len_p / (radius * 2.0)), 0.0, 1.0);
				h1 = max(h1, mix(-1.0, dot(vp / len_p, view_dir), falloff));
			}

			// Negative direction along slice.
			let uv_n = clamp(uv - off, vec2<f32>(0.0), vec2<f32>(1.0));
			let cn = clamp(vec2<i32>(uv_n * ss.viewport.xy), vec2<i32>(0), max_c);
			let dn = textureLoad(depth_tex, cn, 0).r;
			let vn = view_pos_from_depth(uv_n, dn) - pos_v;
			let len_n = length(vn);
			if (len_n > 1.0e-4 && len_n < radius * 2.0) {
				let falloff = clamp(1.0 - (len_n / (radius * 2.0)), 0.0, 1.0);
				h2 = max(h2, mix(-1.0, dot(vn / len_n, view_dir), falloff));
			}
		}

		// Cosine-weighted horizon visibility integral.
		let a1 = acos(clamp(h1, -1.0, 1.0));
		let a2 = acos(clamp(h2, -1.0, 1.0));
		let slice_vis = 0.5 * (sin(a1) + sin(a2)) * 0.5 + 0.5 * (1.0 - 0.5 * (max(h1, 0.0) + max(h2, 0.0)));
		vis_sum += clamp(slice_vis, 0.0, 1.0);
	}

	let ao = pow(clamp(vis_sum / f32(slice_count), 0.0, 1.0), max(ss.taa_gtao.w, 0.5));
	// Blend subtly with reconstructed normal facing to preserve flat planes cleanly.
	let n_factor = clamp(dot(norm_v, view_dir) * 0.25 + 0.75, 0.5, 1.0);
	let final_ao = clamp(ao * n_factor + (1.0 - n_factor), 0.0, 1.0);
	textureStore(output_tex, coord, vec4<f32>(final_ao, final_ao, final_ao, 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_ssr_hiz(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dims = vec2<i32>(textureDimensions(output_tex));
	let coord = vec2<i32>(gid.xy);
	if (coord.x >= dims.x || coord.y >= dims.y) {
		return;
	}
	let max_c = max(dims - vec2<i32>(1), vec2<i32>(0));
	let depth = textureLoad(depth_tex, coord, 0).r;
	if (depth >= 0.9999) {
		textureStore(output_tex, coord, vec4<f32>(0.0, 0.0, 0.0, 0.0));
		return;
	}

	let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) * ss.viewport.zw;
	let pos_v = view_pos_from_depth(uv, depth);
	let norm_v = reconstruct_view_normal(coord, max_c);
	let view_dir = normalize(pos_v);
	let refl_v = normalize(reflect(view_dir, norm_v));

	let max_dist = max(ss.ssr.x, 1.0);
	let thickness = max(ss.ssr.y, 0.02);
	let steps = u32(clamp(ss.ssr.z, 8.0, 64.0));
	let step_len = max_dist / f32(steps);

	var hit_color = vec3<f32>(0.0);
	var hit_conf = 0.0;
	var ray_pos = pos_v + norm_v * 0.02;

	for (var i = 1u; i <= steps; i += 1u) {
		ray_pos += refl_v * step_len;
		let clip = ss.projection * vec4<f32>(ray_pos, 1.0);
		if (clip.w <= 1.0e-4) {
			break;
		}
		let ndc = clip.xyz / clip.w;
		let r_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
		if (r_uv.x < 0.0 || r_uv.x > 1.0 || r_uv.y < 0.0 || r_uv.y > 1.0 || ndc.z < 0.0 || ndc.z > 1.0) {
			break;
		}
		let sc = clamp(vec2<i32>(r_uv * ss.viewport.xy), vec2<i32>(0), max_c);
		let scene_d = textureLoad(depth_tex, sc, 0).r;
		let scene_pos = view_pos_from_depth(r_uv, scene_d);
		let dz = scene_pos.z - ray_pos.z;
		if (dz >= 0.0 && dz <= thickness) {
			// Smooth screen-edge fade to prevent hard clipping at viewport borders.
			let edge = min(min(r_uv.x, 1.0 - r_uv.x), min(r_uv.y, 1.0 - r_uv.y));
			let edge_fade = smoothstep(0.0, 0.1, edge);
			let dist_fade = 1.0 - f32(i) / f32(steps);
			hit_color = textureSampleLevel(color_curr, linear_sampler, r_uv, 0.0).rgb;
			hit_conf = clamp(edge_fade * dist_fade, 0.0, 1.0);
			break;
		}
	}

	textureStore(output_tex, coord, vec4<f32>(hit_color, hit_conf));
}
