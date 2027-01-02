// Modern MSAA depth screen-space OBB decal pass (reads MSAA depth sample 0
// while rendering into either 1x resolved color or MSAA color).

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var<uniform> mark_view: MarkView;
@group(1) @binding(1) var<storage, read> marks: array<GpuMark>;
@group(1) @binding(2) var scene_depth: texture_depth_multisampled_2d;

struct MarkVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) mark_idx: u32,
}

@vertex
fn vs_mark(@location(0) corner: vec3<f32>, @builtin(instance_index) instance: u32) -> MarkVaryings {
	let m = marks[instance];
	let p = vec4<f32>(corner, 1.0);
	let world = vec4<f32>(dot(m.box_r0, p), dot(m.box_r1, p), dot(m.box_r2, p), 1.0);
	return MarkVaryings(globals.view_projection * world, instance);
}

fn mark_h_to_world(h: vec4<f32>) -> vec3<f32> {
	let inv_w = select(-1.0, 1.0, h.w >= 0.0) / max(abs(h.w), 1.0e-6);
	return h.xyz * inv_w;
}

@fragment
fn fs_mark_msaa(in: MarkVaryings) -> @location(0) vec4<f32> {
	let coord = vec2<i32>(i32(in.clip.x), i32(in.clip.y));
	let depth = textureLoad(scene_depth, coord, 0);
	let uv = (in.clip.xy - globals.viewport.xy) / globals.viewport.zw;
	let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, min(depth, 0.999999), 1.0);
	let world_pos = mark_h_to_world(mark_view.inv_view_proj * ndc);
	// Reconstruct surface normal via hardware quad derivatives in uniform control flow
	// (1 MSAA depth fetch per pixel instead of 5 — avoids 26 MB MSAA cache thrash).
	let dpdx_w = dpdx(world_pos);
	let dpdy_w = dpdy(world_pos);

	if (depth >= 0.999999) {
		discard;
	}

	let mark = marks[in.mark_idx];
	let p4 = vec4<f32>(world_pos, 1.0);
	let local_xyz = vec3<f32>(
		dot(mark.inv_r0, p4),
		dot(mark.inv_r1, p4),
		dot(mark.inv_r2, p4),
	);
	if (any(abs(local_xyz) > vec3<f32>(1.0)) || dot(local_xyz.xy, local_xyz.xy) > 1.12) {
		discard;
	}

	let surf_n = safe_normalize(cross(dpdy_w, dpdx_w), mark.normal_fade.xyz);
	return evaluate_mark(mark, world_pos, surf_n, local_xyz, in.clip.xy);
}
