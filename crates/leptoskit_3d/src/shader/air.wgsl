// The haze between the viewer and what is behind it.
//
// Another shader can use these functions too, as water does with bindings of its
// own: it joins `sky.wgsl`, `globals.wgsl`, and this module, and binds `globals`,
// `environment_sampler`, and `air_colors` in any group. The renderer's own group of
// globals has them at 0, 2, and 5.

// The size of the table that `sky/air.rs` puts into `air_colors`. Across: how far
// from the sun, to where its glow ends. Down: how high in the sky. rgb: the sky
// there, before the scene's strength for it; a: how bright the glow is.
const AIR_COLORS: vec2<f32> = vec2<f32>(512.0, 32.0);
// One minus the cosine of the widest angle the glow reaches.
const GLOW_ENDS: f32 = GLOW_REACH.x * GLOW_REACH.x * 0.5;

// What `air_colors` holds instead where the scene's probes light the haze: the
// colour of the haze in front of each view, which `lit_air.wgsl` finds. Across and
// down as in the picture, with the views side by side, and up to a distance for each
// layer. The last layer has the table, over all of its width and height, for what is
// drawn without the probes. `SIZE` in `probes/air.rs` has the same numbers.
const LIT_AIR: vec3<f32> = vec3<f32>(96.0, 56.0, 17.0);
// Layers until there is twice as much haze.
const LIT_AIR_LAYERS: f32 = 2.0;

// The haze's colour towards `offset`, which is one over `nearness` long, where it
// hides `air` of what is behind it.
fn air_color(offset: vec3<f32>, nearness: f32, air: f32) -> vec3<f32> {
	// Air takes the colour of the sky behind it, and what is far away fades into
	// the sky next to it. Close by, what stands around shades the air: it gets
	// less of the sky's light, and next to none of the sun's glow, because
	// whatever hides a low sun also shades the air in front of it.
	let sun = globals.sky.toward_sun;
	let from_sun = (1.0 - dot(offset, sun.xyz) * nearness) / GLOW_ENDS;
	let height = offset.y * nearness * sun.w;
	let at = (vec2<f32>(from_sun, height) * (AIR_COLORS - 1.0) + 0.5) / AIR_COLORS;
	// The last layer, however many there are.
	let colors = textureSampleLevel(air_colors, environment_sampler, vec3<f32>(at, 1.0), 0.0);
	return colors.rgb * globals.light_color.w + globals.sky.glow.rgb * (colors.a * air);
}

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

	let behind = air_color(offset, nearness, air);
	return vec4<f32>(behind * (mix(globals.air.w, 1.0, air) * air), through);
}

// As that, for the pixel at `position`, with the light that the scene's probes let
// into the air.
fn lit_air_before(world_position: vec3<f32>, position: vec2<f32>) -> vec4<f32> {
	let density = globals.air.z;
	if (density <= 0.0) {
		return vec4<f32>(0.0, 0.0, 0.0, 1.0);
	}
	let haze = max(density * distance(world_position, globals.camera.xyz) - globals.clear_air, 1.0e-9);
	let through = exp(-haze);
	// No further than the last but one.
	let layer = min(log2(haze) * (LIT_AIR_LAYERS / LIT_AIR.z) + globals.lit_air_layer, 1.0 - 1.5 / LIT_AIR.z);
	let at = vec3<f32>(position * globals.lit_air.xy + globals.lit_air.zw, layer);
	let color = textureSampleLevel(air_colors, environment_sampler, at, 0.0).rgb;
	return vec4<f32>(color * (1.0 - through), through);
}

// The one of the two that this scene has, for a shader that can't tell beforehand.
fn any_air_before(world_position: vec3<f32>, position: vec2<f32>) -> vec4<f32> {
	if (globals.lit_air.x > 0.0) {
		return lit_air_before(world_position, position);
	}
	return air_before(world_position);
}

// What that air does to `color`, for the pixel at `position`. Applied to linear
// light, before exposure and tone mapping. It is finished light.
fn haze(color: vec3<f32>, world_position: vec3<f32>, position: vec2<f32>) -> vec3<f32> {
	let air = any_air_before(world_position, position);
	return color * air.a + air.rgb;
}
