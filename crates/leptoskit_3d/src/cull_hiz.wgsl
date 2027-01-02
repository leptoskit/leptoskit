// GPU 2-Phase Meshlet Frustum, Backface-Cone, LOD-DAG & Hi-Z Occlusion Culling
// + Hi-Z Depth Pyramid Downsampler (`RenderTier::Modern`).
//
// Emits standard `DrawIndexedIndirectArgs` (5 x u32) for `multi_draw_indirect`.

struct CullUniforms {
	view_projection: mat4x4<f32>,
	// 6 normalized frustum planes (xyz = inward normal, w = signed offset).
	frustum_planes: array<vec4<f32>, 6>,
	// xyz = camera world position; w = lod_error_threshold (in projected pixels).
	camera_lod: vec4<f32>,
	// x = viewport_height; y = cot_half_fov; z = hiz_width; w = hiz_height.
	viewport_hiz: vec4<f32>,
	// x = meshlet_count; y = enable_hiz (0 or 1); z = hiz_mip_count; w = instance_id.
	counts: vec4<u32>,
}

struct GpuMeshlet {
	// x = first_index (into mega/asset index buffer); y = index_count;
	// z = base_vertex; w = lod_level.
	draw_info: vec4<u32>,
	// xyz = local bounding sphere center; w = radius.
	bounds: vec4<f32>,
	// xyz = cone apex; w = cone_cutoff (dot threshold; >= 1.0 disables cone cull).
	cone_apex_cutoff: vec4<f32>,
	// xyz = cone axis; w = self_error.
	cone_axis_error: vec4<f32>,
	// x = parent_error (very large for coarsest root); yzw = reserved.
	lod_meta: vec4<f32>,
}

struct DrawIndexedIndirectArgs {
	index_count: u32,
	instance_count: u32,
	first_index: u32,
	base_vertex: i32,
	first_instance: u32,
}

struct CullStats {
	visible_count: atomic<u32>,
	frustum_culled: atomic<u32>,
	cone_culled: atomic<u32>,
	hiz_culled: atomic<u32>,
}

@group(0) @binding(0) var<uniform> cull: CullUniforms;
@group(0) @binding(1) var<storage, read> meshlets: array<GpuMeshlet>;
@group(0) @binding(2) var hiz_pyramid: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> indirect_draws: array<DrawIndexedIndirectArgs>;
@group(0) @binding(4) var<storage, read_write> stats: CullStats;

fn sphere_in_frustum(center: vec3<f32>, radius: f32) -> bool {
	for (var i = 0u; i < 6u; i += 1u) {
		let plane = cull.frustum_planes[i];
		if (dot(plane.xyz, center) + plane.w < -radius) {
			return false;
		}
	}
	return true;
}

fn hiz_occluded(center: vec3<f32>, radius: f32) -> bool {
	if (cull.counts.y == 0u || cull.counts.z == 0u) {
		return false;
	}
	// Project conservative AABB corners incrementally (1 mat4 mul + 3 basis offsets
	// instead of 8 full mat4 * vec4 multiplies).
	let base = cull.view_projection * vec4<f32>(center - vec3<f32>(radius), 1.0);
	let dx = cull.view_projection[0] * (2.0 * radius);
	let dy = cull.view_projection[1] * (2.0 * radius);
	let dz = cull.view_projection[2] * (2.0 * radius);
	var min_uv = vec2<f32>(1.0, 1.0);
	var max_uv = vec2<f32>(0.0, 0.0);
	var min_depth = 1.0;
	for (var corner = 0u; corner < 8u; corner += 1u) {
		let clip = base
			+ select(vec4<f32>(0.0), dx, (corner & 1u) != 0u)
			+ select(vec4<f32>(0.0), dy, (corner & 2u) != 0u)
			+ select(vec4<f32>(0.0), dz, (corner & 4u) != 0u);
		if (clip.w <= 1.0e-4) {
			// Straddles near plane -> conservatively visible.
			return false;
		}
		let inv_w = 1.0 / clip.w;
		let uv = vec2<f32>(clip.x * inv_w * 0.5 + 0.5, 0.5 - clip.y * inv_w * 0.5);
		min_uv = min(min_uv, uv);
		max_uv = max(max_uv, uv);
		min_depth = min(min_depth, clip.z * inv_w);
	}
	min_uv = clamp(min_uv, vec2<f32>(0.0), vec2<f32>(1.0));
	max_uv = clamp(max_uv, vec2<f32>(0.0), vec2<f32>(1.0));

	let rect_px = (max_uv - min_uv) * cull.viewport_hiz.zw;
	let max_dim = max(rect_px.x, rect_px.y);
	let mip = min(
		u32(max(ceil(log2(max(max_dim, 1.0))), 0.0)),
		cull.counts.z - 1u,
	);
	let mip_size = max(vec2<u32>(textureDimensions(hiz_pyramid, i32(mip))), vec2<u32>(1u));
	let max_coord = vec2<i32>(mip_size) - vec2<i32>(1);
	let c0 = clamp(vec2<i32>(min_uv * vec2<f32>(mip_size)), vec2<i32>(0), max_coord);
	let c1 = clamp(vec2<i32>(max_uv * vec2<f32>(mip_size)), vec2<i32>(0), max_coord);

	let d00 = textureLoad(hiz_pyramid, vec2<i32>(c0.x, c0.y), i32(mip)).r;
	let d10 = textureLoad(hiz_pyramid, vec2<i32>(c1.x, c0.y), i32(mip)).r;
	let d01 = textureLoad(hiz_pyramid, vec2<i32>(c0.x, c1.y), i32(mip)).r;
	let d11 = textureLoad(hiz_pyramid, vec2<i32>(c1.x, c1.y), i32(mip)).r;
	let furthest_occluder = max(max(d00, d10), max(d01, d11));
	// Standard 0..1 forward-Z: smaller Z is closer to camera.
	return min_depth > furthest_occluder + 1.0e-4;
}

@compute @workgroup_size(64, 1, 1)
fn cs_cull_meshlets(@builtin(global_invocation_id) gid: vec3<u32>) {
	let idx = gid.x;
	if (idx >= cull.counts.x) {
		return;
	}
	let m = meshlets[idx];
	let center = m.bounds.xyz;
	let radius = m.bounds.w;

	// 1. Nanite-style DAG LOD screen-space error cut:
	// draw cluster iff self_error_px <= threshold < parent_error_px.
	let cam_dist = max(length(center - cull.camera_lod.xyz) - radius, 0.05);
	let proj_scale = cull.viewport_hiz.x * cull.viewport_hiz.y / cam_dist;
	let self_px = m.cone_axis_error.w * proj_scale;
	let parent_px = m.lod_meta.x * proj_scale;
	let threshold = cull.camera_lod.w;
	if (threshold > 0.0 && (self_px > threshold || parent_px <= threshold)) {
		return;
	}

	// 2. Six-plane frustum cull.
	if (!sphere_in_frustum(center, radius)) {
		atomicAdd(&stats.frustum_culled, 1u);
		return;
	}

	// 3. Backface normal-cone cull (only when cone_cutoff < 0.99).
	if (m.cone_apex_cutoff.w < 0.99) {
		let to_apex = normalize(m.cone_apex_cutoff.xyz - cull.camera_lod.xyz);
		if (dot(to_apex, m.cone_axis_error.xyz) >= m.cone_apex_cutoff.w) {
			atomicAdd(&stats.cone_culled, 1u);
			return;
		}
	}

	// 4. Hierarchical-Z (Hi-Z) occlusion cull against depth pyramid.
	if (hiz_occluded(center, radius)) {
		atomicAdd(&stats.hiz_culled, 1u);
		return;
	}

	// 5. Append DrawIndexedIndirectArgs compactly.
	let slot = atomicAdd(&stats.visible_count, 1u);
	indirect_draws[slot] = DrawIndexedIndirectArgs(
		m.draw_info.y,
		1u,
		m.draw_info.x,
		i32(m.draw_info.z),
		cull.counts.w,
	);
}

// Conservative 2x2 max-depth Hi-Z pyramid downsampler (for standard 0..1 depth).
@group(1) @binding(0) var hiz_src: texture_2d<f32>;
@group(1) @binding(1) var hiz_dst: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_hiz_downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
	let dst_size = textureDimensions(hiz_dst);
	if (gid.x >= dst_size.x || gid.y >= dst_size.y) {
		return;
	}
	let src_size = vec2<i32>(textureDimensions(hiz_src, 0));
	let max_c = max(src_size - vec2<i32>(1), vec2<i32>(0));
	let base = vec2<i32>(gid.xy) * 2;
	let d00 = textureLoad(hiz_src, clamp(base, vec2<i32>(0), max_c), 0).r;
	let d10 = textureLoad(hiz_src, clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_c), 0).r;
	let d01 = textureLoad(hiz_src, clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_c), 0).r;
	let d11 = textureLoad(hiz_src, clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_c), 0).r;
	let max_z = max(max(d00, d10), max(d01, d11));
	textureStore(hiz_dst, vec2<i32>(gid.xy), vec4<f32>(max_z, 0.0, 0.0, 1.0));
}
