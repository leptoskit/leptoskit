// The view's globals, and small helpers. Nothing here is bound: the shader that
// joins this module binds `globals` where it has room for it.

const PI: f32 = 3.14159265;

// `GlobalsUniform` in renderer.rs, field for field.
struct Globals {
	view_projection: mat4x4<f32>,
	view: mat4x4<f32>,
	camera: vec4<f32>,
	// xyz: towards the light; w: illuminance.
	light_direction: vec4<f32>,
	// rgb: colour; w: environment strength.
	light_color: vec4<f32>,
	// Irradiance as nine spherical-harmonic coefficients.
	sh: array<vec4<f32>, 9>,
	// x: exposure; y: 1 to encode sRGB in the shader; z: 1 when occlusion
	// depth is bound; w: the environment's last mip.
	params: vec4<f32>,
	// The viewport, in target pixels: x, y, width, height.
	viewport: vec4<f32>,
	// Maps a viewport position (0 to 1, y down) to the occlusion texture.
	occlusion_x: vec4<f32>,
	occlusion_y: vec4<f32>,
	// x: metres per occlusion unit; y: tolerance in metres.
	occlusion_params: vec2<f32>,
	// Water level and drying line in metres. Inverted when there is no water.
	shore: vec2<f32>,
	// x: 0 PBR, 1 Toon, 2 Print.
	// Toon: [1, bands, softness, specular]; Print: [2, side_heavy, side_drop, side_from].
	style: vec4<f32>,
	// Toon: [shade.rgb, hatch]; Print: [side_to, hatch_gain, hatch_max, cross_duty].
	shade: vec4<f32>,
	// Toon/PBR: [line_px, facing, shade_weight, wobble].
	// Print: [line_px, fade_lo_px, fade_hi_px, wobble].
	ink: vec4<f32>,
	// xyz: where the wobble's noise is read, from the seed and the boil's
	// step; w: the world size of one of this view's pixels at a clip w of 1.
	ink_noise: vec4<f32>,
	// Print: [t_lit, t_deep, t_cross, rim]. Zero in PBR and Toon.
	print_bands: vec4<f32>,
	// Print: [paper.rgb, knockout_px]. Zero in PBR and Toon.
	print_paper: vec4<f32>,
	// The scene's sky, exposed. All zeroes without one, and so is `air`, but for
	// the exposure.
	sky: Sky,
	// x: half the sun's width in radians; y: what light in physical units is
	// multiplied by to be exposed, 1 without a sky; z: the haze's density per
	// metre, 0 for none; w: how much of the sky's light reaches it close by.
	air: vec4<f32>,
	// A pixel's direction in the world is [0] * x + [1] * y + [2], for x and y
	// from -1 to 1.
	sky_rays: array<vec4<f32>, 3>,
	// How far patterns move on in this frame, from 0 to 1. Zero unless frames
	// are mixed over time, which evens the patterns out.
	pattern: f32,
	// The haze that the clear air close by would have: its density times how far
	// from the viewer it starts.
	clear_air: f32,
	// Where `air_colors` has the light of the haze that the scene's probes light. A
	// haze of one is at `lit_air_layer`. A pixel's position times xy plus zw is where
	// it is across and down. All zeroes if there are no probes.
	lit_air_layer: f32,
	lit_air: vec4<f32>,
	probes: Probes,
}

// The scene's light probes, which `probes.wgsl` reads. All zeroes without any.
struct Probes {
	// xyz: what a place gets added to count from where the bricks do. In widths of
	// the largest brick.
	origin: vec4<f32>,
	// xyz: where the cell there is in their index, as shares of its size.
	first: vec4<f32>,
	// xyz: the size of a cell, as those.
	cell: vec4<f32>,
	// xyz: one over the size of the light's texture. w: how many times brighter
	// what bounces is than in there.
	texel: vec4<f32>,
	// The open sky's light, as `probed_at` gives it.
	open: vec4<f32>,
}

// Whether a height is under water: 0 above it and in a scene without any, 1
// from 7 mm down.
fn submerged(height: f32) -> f32 {
	let level = globals.shore.x;
	return select(smoothstep(0.0, 0.007, level - height), 0.0, level > globals.shore.y);
}

// Only the exposed bank needs a wet coat. The water shader handles the
// submerged bed.
fn shore_wetness(height: f32) -> f32 {
	let mark = globals.shore.y;
	if (globals.shore.x > mark) {
		return 0.0;
	}
	return (1.0 - submerged(height)) * (1.0 - smoothstep(0.0, 0.035, height - mark));
}

// Normalizes `v` without ever calling `inverseSqrt(0.0)` or `normalize(0.0)`,
// which are undefined on OpenGL ES 3.0 / WebGL2.
fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len2 = dot(v, v);
	if (len2 > 1.0e-12) {
		return v * inverseSqrt(len2);
	}
	return fallback;
}
