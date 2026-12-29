// Light from the surroundings: the environment map for reflections, its
// spherical harmonics for diffuse light, and the air in front of a surface.
//
// These functions are the only way a shader reads the environment. Another
// shader can use them too, as water does with bindings of its own: it joins
// `sky.wgsl`, `globals.wgsl`, and this module, and binds `globals`,
// `environment`, `environment_sampler`, and `air_colors` in any group. The
// renderer's own group of globals has them at 0, 1, 2, and 5.
//
// Light from the environment is given before the scene's strength for it,
// `globals.light_color.w`. Haze is finished light.

// The light a surface facing `n` gathers from all around, over pi: what a white
// one sends back. Under an even sky it is the sky's own brightness.
fn irradiance(n: vec3<f32>) -> vec3<f32> {
	let sh = globals.sh;
	return max(vec3<f32>(0.0),
		sh[0].rgb
		+ sh[1].rgb * n.y + sh[2].rgb * n.z + sh[3].rgb * n.x
		+ sh[4].rgb * n.x * n.y + sh[5].rgb * n.y * n.z
		+ sh[6].rgb * (3.0 * n.z * n.z - 1.0)
		+ sh[7].rgb * n.x * n.z + sh[8].rgb * (n.x * n.x - n.y * n.y));
}

// The same light averaged over every direction, for flat ambient shading.
fn average_irradiance() -> vec3<f32> {
	return globals.sh[0].rgb;
}

// The light that comes from `direction`, blurred as a surface of `roughness`
// (0 to 1) reflects it.
fn sky_radiance(direction: vec3<f32>, roughness: f32) -> vec3<f32> {
	return textureSampleLevel(environment, environment_sampler, direction, roughness * globals.params.w).rgb;
}

// The size of the table `air_colors`, which `sky/air.rs` fills. Across: how far
// from the sun, to where its glow ends. Down: how high in the sky. rgb: the sky
// there, before the scene's strength for it; a: how bright the glow is.
const AIR_COLORS: vec2<f32> = vec2<f32>(512.0, 32.0);
// One minus the cosine of the widest angle the glow reaches.
const GLOW_ENDS: f32 = GLOW_REACH.x * GLOW_REACH.x * 0.5;

// The air between the viewer and `world_position`. rgb: the light it adds;
// a: how much of what is behind it gets through.
fn air_before(world_position: vec3<f32>) -> vec4<f32> {
	let density = globals.air.z;
	if (density <= 0.0) {
		return vec4<f32>(0.0, 0.0, 0.0, 1.0);
	}
	let offset = world_position - globals.camera.xyz;
	// Never quite nothing: at the camera there is no direction, and no air.
	let squared = max(dot(offset, offset), 1.0e-12);
	let nearness = inverseSqrt(squared);
	let through = exp(min(globals.clear_air - density * squared * nearness, 0.0));
	let air = 1.0 - through;

	// Air takes the colour of the sky behind it, and what is far away fades into
	// the sky next to it. Close by, what stands around shades the air: it gets
	// less of the sky's light, and next to none of the sun's glow, because
	// whatever hides a low sun also shades the air in front of it.
	let sun = globals.sky.toward_sun;
	let from_sun = (1.0 - dot(offset, sun.xyz) * nearness) / GLOW_ENDS;
	let height = offset.y * nearness * sun.w;
	let at = (vec2<f32>(from_sun, height) * (AIR_COLORS - 1.0) + 0.5) / AIR_COLORS;
	let colors = textureSampleLevel(air_colors, environment_sampler, at, 0.0);
	let behind = colors.rgb * globals.light_color.w + globals.sky.glow.rgb * (colors.a * air);
	return vec4<f32>(behind * (mix(globals.air.w, 1.0, air) * air), through);
}

// What that air does to `color`. Applied to linear light, before exposure and
// tone mapping.
fn haze(color: vec3<f32>, world_position: vec3<f32>) -> vec3<f32> {
	let air = air_before(world_position);
	return color * air.a + air.rgb;
}
