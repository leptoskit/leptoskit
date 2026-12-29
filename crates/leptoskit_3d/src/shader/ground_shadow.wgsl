// The soft shadow under a model: a disc on the ground, darkest at its centre.
struct ShadowInstance {
	// xyz: the disc's centre; w: its opacity.
	@location(0) center: vec4<f32>,
	// x, y: its radii along x and z.
	@location(1) radii: vec4<f32>,
}

struct ShadowVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) local: vec2<f32>,
	@location(1) opacity: f32,
	@location(2) view_depth: f32,
}

fn ground_shadow_vertex(index: u32, instance: ShadowInstance) -> ShadowVaryings {
	let corner = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u)) * 2.0 - 1.0;
	// A hair above the ground so it does not fight the floor.
	let world = vec4<f32>(
		instance.center.x + corner.x * instance.radii.x,
		instance.center.y + 0.002,
		instance.center.z + corner.y * instance.radii.y,
		1.0,
	);
	var out: ShadowVaryings;
	out.clip = globals.view_projection * world;
	out.local = corner;
	out.opacity = instance.center.w;
	out.view_depth = -(globals.view * world).z;
	return out;
}

fn ground_shadow_fragment(in: ShadowVaryings) -> vec4<f32> {
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	// Solid under the model, fading out over the outer part of the disc.
	let falloff = 1.0 - smoothstep(0.2, 1.0, length(in.local));
	return vec4<f32>(0.0, 0.0, 0.0, in.opacity * falloff);
}
