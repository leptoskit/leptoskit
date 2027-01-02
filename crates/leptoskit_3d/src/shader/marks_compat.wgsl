// WebGL2 / OpenGL ES 3.0 compatible tangent-plane quad decal fallback
// (no fragment storage buffers, no depth textureLoad, no instance_index builtin).

@group(0) @binding(0) var<uniform> globals: Globals;

struct MarksUniform {
	items: array<GpuMark, 32>,
}

@group(1) @binding(0) var<uniform> compat_marks: MarksUniform;

struct CompatMarkVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) world_pos: vec3<f32>,
	@location(1) local_xy: vec2<f32>,
	@location(2) @interpolate(flat) mark_idx: u32,
}

@vertex
fn vs_mark_compat(
	@builtin(vertex_index) vertex_idx: u32,
	@location(0) instance: u32,
) -> CompatMarkVaryings {
	let m = compat_marks.items[instance];
	let corner = vec2<f32>(f32(vertex_idx & 1u), f32((vertex_idx >> 1u) & 1u)) * 2.0 - 1.0;
	let p = vec4<f32>(corner.x, corner.y, 0.0, 1.0);
	let base_world = vec3<f32>(dot(m.box_r0, p), dot(m.box_r1, p), dot(m.box_r2, p));
	let b4 = vec4<f32>(base_world, 1.0);
	let local_xy = vec2<f32>(dot(m.inv_r0, b4), dot(m.inv_r1, b4));
	let world = base_world + m.normal_fade.xyz * 0.0025;
	let clip = globals.view_projection * vec4<f32>(world, 1.0);
	return CompatMarkVaryings(clip, world, local_xy, instance);
}

@fragment
fn fs_mark_compat(in: CompatMarkVaryings) -> @location(0) vec4<f32> {
	let mark = compat_marks.items[in.mark_idx];
	return evaluate_mark(
		mark,
		in.world_pos,
		mark.normal_fade.xyz,
		vec3<f32>(in.local_xy, 0.0),
		in.clip.xy,
	);
}
