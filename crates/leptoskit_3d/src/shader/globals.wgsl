// What every module reads: the view's globals, the per-frame data texture,
// real-world occlusion, and small helpers. `globals` itself is bound by the
// view module, because a stereo pass has two of them.
//
// Per-frame data that varies per draw (joint matrices and morph weights)
// lives in a float texture read with textureLoad, never a storage buffer,
// so the same shader runs on WebGL2 and on OpenGL ES drivers without vertex
// storage buffers.

const PI: f32 = 3.14159265;
const DATA_WIDTH: u32 = 1024u;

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
	occlusion_params: vec4<f32>,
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
}

@group(0) @binding(1) var environment: texture_cube<f32>;
@group(0) @binding(2) var environment_sampler: sampler;
@group(0) @binding(3) var data: texture_2d<f32>;
@group(0) @binding(4) var occlusion: texture_2d<f32>;

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

fn occluded(position: vec4<f32>, view_depth: f32) -> bool {
	if (globals.params.z < 0.5) {
		return false;
	}
	let viewport = (position.xy - globals.viewport.xy) / globals.viewport.zw;
	let point = vec3<f32>(viewport, 1.0);
	let uv = vec2<f32>(dot(globals.occlusion_x.xyz, point), dot(globals.occlusion_y.xyz, point));
	if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
		return false;
	}
	let size = vec2<f32>(textureDimensions(occlusion));
	let texel = vec2<u32>(min(uv * size, size - vec2<f32>(1.0)));
	let real = textureLoad(occlusion, texel, 0).r * globals.occlusion_params.x;
	return real > 0.0 && view_depth > real + globals.occlusion_params.y;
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
