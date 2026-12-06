// Compact 64-bit Visibility Buffer + Screen-Space Motion Vectors (`RenderTier::Modern`).
//
// Pass 1 (`vs_vis` / `fs_vis`): writes:
//   - `@location(0)` `vec2<u32>` (`Rg32Uint`): x = instance_id, y = primitive_id (triangle_id)
//   - `@location(1)` `vec2<f32>` (`Rg16Float`): screen-space UV motion vector (curr_uv - prev_uv)
//
// Pass 2 (`vs_vis_resolve` / `fs_vis_resolve`): reads the visibility buffer and
// global vertex/index mega-buffers to reconstruct exact perspective-correct
// surface attributes without G-buffer memory bandwidth overhead.

struct VisUniforms {
	curr_vp: mat4x4<f32>,
	prev_vp: mat4x4<f32>,
	inv_curr_vp: mat4x4<f32>,
	// xy = current jitter (NDC), zw = previous jitter (NDC).
	jitter: vec4<f32>,
	// x = viewport_width, y = viewport_height, z = index_count, w = instance_id.
	extra: vec4<f32>,
}

struct VisVertexIn {
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
}

struct VisVertexOut {
	@builtin(position) clip: vec4<f32>,
	@location(0) curr_clip: vec4<f32>,
	@location(1) prev_clip: vec4<f32>,
	@location(2) @interpolate(flat) instance_id: u32,
	@location(3) @interpolate(flat) tri_id: u32,
}

struct VisFragOut {
	// Rg32Uint visibility payload: x = instance_id + 1 (0 = sky), y = triangle_id.
	@location(0) vis_id: vec2<u32>,
	// Rg16Float screen-space motion vector in UV units (curr_uv - prev_uv).
	@location(1) velocity: vec2<f32>,
}

@group(0) @binding(0) var<uniform> vis: VisUniforms;

@vertex
fn vs_vis(
	@builtin(vertex_index) v_idx: u32,
	@builtin(instance_index) inst_idx: u32,
	v: VisVertexIn,
) -> VisVertexOut {
	var out: VisVertexOut;
	let world = vec4<f32>(v.position, 1.0);
	let curr = vis.curr_vp * world;
	let prev = vis.prev_vp * world;
	out.clip = vec4<f32>(curr.xy + vis.jitter.xy * curr.w, curr.z, curr.w);
	out.curr_clip = curr;
	out.prev_clip = prev;
	out.instance_id = inst_idx + u32(vis.extra.w) + 1u;
	out.tri_id = v_idx / 3u;
	return out;
}

@fragment
fn fs_vis(in: VisVertexOut) -> VisFragOut {
	let curr_ndc = in.curr_clip.xy / max(abs(in.curr_clip.w), 1.0e-5);
	let prev_ndc = in.prev_clip.xy / max(abs(in.prev_clip.w), 1.0e-5);
	let curr_uv = vec2<f32>(curr_ndc.x * 0.5 + 0.5, 0.5 - curr_ndc.y * 0.5);
	let prev_uv = vec2<f32>(prev_ndc.x * 0.5 + 0.5, 0.5 - prev_ndc.y * 0.5);
	var out: VisFragOut;
	out.vis_id = vec2<u32>(in.instance_id, in.tri_id);
	out.velocity = curr_uv - prev_uv;
	return out;
}

// =============================================================================
// Fullscreen Visibility-Buffer Material Resolve Pass
// =============================================================================

struct MegaVertex {
	position_x: f32,
	position_y: f32,
	position_z: f32,
	normal_x: f32,
	normal_y: f32,
	normal_z: f32,
	uv: vec4<f32>,
	color_packed: u32,
	tangent_packed: u32,
}

@group(1) @binding(0) var vis_buffer: texture_2d<u32>;
@group(1) @binding(1) var<storage, read> mega_vertices: array<MegaVertex>;
@group(1) @binding(2) var<storage, read> mega_indices: array<u32>;

struct ResolveOut {
	@builtin(position) clip: vec4<f32>,
	@location(0) uv: vec2<f32>,
}

@vertex
fn vs_vis_resolve(@builtin(vertex_index) idx: u32) -> ResolveOut {
	let x = f32((idx & 1u) * 4u) - 1.0;
	let y = f32((idx & 2u) * 2u) - 1.0;
	var out: ResolveOut;
	out.clip = vec4<f32>(x, y, 0.0, 1.0);
	out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
	return out;
}

fn edge_fn(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
	return (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x);
}

@fragment
fn fs_vis_resolve(in: ResolveOut) -> @location(0) vec4<f32> {
	let dims = vec2<i32>(textureDimensions(vis_buffer, 0));
	let coord = clamp(vec2<i32>(in.uv * vec2<f32>(dims)), vec2<i32>(0), max(dims - vec2<i32>(1), vec2<i32>(0)));
	let vis_id = textureLoad(vis_buffer, coord, 0).xy;
	if (vis_id.x == 0u) {
		return vec4<f32>(0.0, 0.0, 0.0, 0.0);
	}
	let tri_base = vis_id.y * 3u;
	let max_idx = u32(vis.extra.z);
	if (tri_base + 2u >= max_idx) {
		return vec4<f32>(0.0, 0.0, 0.0, 1.0);
	}
	let i0 = mega_indices[tri_base];
	let i1 = mega_indices[tri_base + 1u];
	let i2 = mega_indices[tri_base + 2u];
	let v0 = mega_vertices[i0];
	let v1 = mega_vertices[i1];
	let v2 = mega_vertices[i2];

	let p0 = vec3<f32>(v0.position_x, v0.position_y, v0.position_z);
	let p1 = vec3<f32>(v1.position_x, v1.position_y, v1.position_z);
	let p2 = vec3<f32>(v2.position_x, v2.position_y, v2.position_z);

	let c0 = vis.curr_vp * vec4<f32>(p0, 1.0);
	let c1 = vis.curr_vp * vec4<f32>(p1, 1.0);
	let c2 = vis.curr_vp * vec4<f32>(p2, 1.0);

	let inv_w0 = 1.0 / max(abs(c0.w), 1.0e-5);
	let inv_w1 = 1.0 / max(abs(c1.w), 1.0e-5);
	let inv_w2 = 1.0 / max(abs(c2.w), 1.0e-5);

	let s0 = c0.xy * inv_w0;
	let s1 = c1.xy * inv_w1;
	let s2 = c2.xy * inv_w2;
	let px_ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);

	let area = edge_fn(s0, s1, s2);
	let inv_area = select(0.0, 1.0 / area, abs(area) > 1.0e-7);
	let l0 = edge_fn(s1, s2, px_ndc) * inv_area * inv_w0;
	let l1 = edge_fn(s2, s0, px_ndc) * inv_area * inv_w1;
	let l2 = edge_fn(s0, s1, px_ndc) * inv_area * inv_w2;
	let sum_l = max(l0 + l1 + l2, 1.0e-6);
	let bary = vec3<f32>(l0, l1, l2) / sum_l;

	let n0 = vec3<f32>(v0.normal_x, v0.normal_y, v0.normal_z);
	let n1 = vec3<f32>(v1.normal_x, v1.normal_y, v1.normal_z);
	let n2 = vec3<f32>(v2.normal_x, v2.normal_y, v2.normal_z);
	let n = normalize(n0 * bary.x + n1 * bary.y + n2 * bary.z);

	// Encode world normal into smooth shading preview (consumers plug into PBR BRDF).
	let light_dir = normalize(vec3<f32>(0.4, 0.8, 0.5));
	let ndl = max(dot(n, light_dir), 0.0) * 0.8 + 0.2;
	return vec4<f32>(abs(n) * ndl, 1.0);
}
