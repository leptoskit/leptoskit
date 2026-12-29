// The forward renderer's shaders: lit and unlit meshes (static or
// skinned, with morph targets), physically based or banded "toon" light,
// the ink outline around them, and the soft shadow under each model. The
// background (a clear colour or a camera image) is in background.wgsl.
//
// Per-frame data that varies per draw (joint matrices and morph weights)
// lives in a float texture read with textureLoad, never a storage buffer,
// so the same shader runs on WebGL2 and on OpenGL ES drivers without vertex
// storage buffers.

const PI: f32 = 3.14159265;
const NONE: u32 = 0xffffffffu;
const DATA_WIDTH: u32 = 1024u;
const MORPH_WIDTH: u32 = 2048u;
// Cells of the line's wobble per unit of the model's own space.
const WOBBLE_FREQUENCY: f32 = 10.0;
// Hatching lines per unit of the model's own space (Toon mode).
const HATCH_DENSITY: f32 = 60.0;
// Relief-print hatch directions in glTF Y-up rest-pose space:
// normalize(vec3(0.70, -0.70, -0.30)) and normalize(vec3(0.55, 0.80, 0.20)).
const PRINT_HATCH_DIR: vec3<f32> = vec3<f32>(0.67671553, -0.67671553, -0.29002094);
const PRINT_CROSS_DIR: vec3<f32> = vec3<f32>(0.55487660, 0.80709323, 0.20177331);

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
}

struct Material {
	base_color: vec4<f32>,
	// rgb: emissive; w: strength.
	emissive: vec4<f32>,
	// metallic, roughness, normal scale, occlusion strength.
	surface: vec4<f32>,
	// x: alpha mode (0 opaque, 1 mask, 2 blend); y: unlit;
	// z: texture mask (bits 0..4 presence, bits 8..12 TEXCOORD_1 selector, bit 16 extended PBR);
	// w: alpha cutoff as bits.
	flags: vec4<u32>,
	// clearcoat, clearcoat_roughness, ior, specular_factor.
	clearcoat_ior_spec: vec4<f32>,
	// specular_color.rgb, anisotropy_strength.
	specular_color_aniso: vec4<f32>,
	// sheen_color.rgb, sheen_roughness.
	sheen: vec4<f32>,
	// iridescence, iridescence_ior, iridescence_thickness_nm, anisotropy_rotation.
	iridescence_aniso: vec4<f32>,
	// transmission, thickness, inv_attenuation_distance, subsurface.
	transmission_vol: vec4<f32>,
	// attenuation_color.rgb, pad.
	attenuation_color: vec4<f32>,
	// subsurface_color.rgb, pad.
	subsurface_color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var environment: texture_cube<f32>;
@group(0) @binding(2) var environment_sampler: sampler;
@group(0) @binding(3) var data: texture_2d<f32>;
@group(0) @binding(4) var occlusion: texture_2d<f32>;

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(2) var surface_texture: texture_2d<f32>;
@group(1) @binding(3) var normal_texture: texture_2d<f32>;
@group(1) @binding(4) var occlusion_texture: texture_2d<f32>;
@group(1) @binding(5) var emissive_texture: texture_2d<f32>;
@group(1) @binding(6) var material_sampler: sampler;

@group(2) @binding(0) var morphs: texture_2d<u32>;

struct Instance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	// Multiplies base colour; a carries opacity.
	@location(8) tint: vec4<f32>,
	// rgb: emissive override; w: its strength, or below 0 for none.
	@location(9) emissive: vec4<f32>,
	// rgb: rim colour; w: rim strength.
	@location(10) rim: vec4<f32>,
	// x: joints' first texel; y: morph header's texel; z: rim power bits;
	// w: bit 0 set when the part adds its light to what is behind it, and
	// in its high half log2 of the length of a unit of the mesh's space in
	// metres as a half float (0 for 1 m).
	@location(11) params: vec4<u32>,
	// rgb: the part's ink; w: its line's weight, 0 for none.
	@location(14) ink: vec4<f32>,
}

struct Vertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	// xy: TEXCOORD_0, zw: TEXCOORD_1.
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
	// xyz: MikkTSpace tangent; w: bitangent handedness (+1 or -1).
	@location(15) tangent: vec4<f32>,
}

struct Skin {
	@location(12) joints: vec4<u32>,
	@location(13) weights: vec4<f32>,
}

struct Varyings {
	@builtin(position) clip: vec4<f32>,
	// xyz: world position; w: view-space depth for occlusion and CSM.
	@location(0) world_depth: vec4<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
	@location(4) tint: vec4<f32>,
	@location(5) emissive: vec4<f32>,
	@location(6) rim: vec4<f32>,
	// x: rim power; y: additive flag (0.0 or 1.0).
	@location(7) @interpolate(flat) power_additive: vec2<f32>,
	@location(8) @interpolate(flat) ink: vec4<f32>,
	// The position in the model's own space before morphs and skinning, so
	// ink drawn on the surface stays fixed to it.
	@location(9) local: vec3<f32>,
	// Print mode: high 8 bits are flags (bit 0 flat, bit 1 cross-hatch,
	// bit 2 rim, bit 3 knockout); low 24 bits index the per-part data texel.
	@location(10) @interpolate(flat) print_meta: u32,
	// World-space MikkTSpace tangent xyz and handedness w.
	@location(11) tangent: vec4<f32>,
}

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

// A joint matrix, stored as the three rows of its affine part.
fn joint(first: u32, index: u32) -> mat4x4<f32> {
	let at = first + index * 3u;
	let r0 = data_texel(at);
	let r1 = data_texel(at + 1u);
	let r2 = data_texel(at + 2u);
	return transpose(mat4x4<f32>(r0, r1, r2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
}

fn morph_delta(texel: u32) -> vec4<u32> {
	return textureLoad(morphs, vec2<u32>(texel % MORPH_WIDTH, texel / MORPH_WIDTH), 0);
}

// Adds the active morph targets' deltas. The header texel holds the
// primitive's first morph texel, its vertex count, and how many
// (target, weight) pairs follow, two to a texel.
fn morph(header_at: u32, vertex: u32, position: ptr<function, vec3<f32>>, normal: ptr<function, vec3<f32>>) {
	if (header_at == NONE) {
		return;
	}
	let header = data_texel(header_at);
	let base = u32(header.x);
	let count = u32(header.y);
	let pairs = u32(header.z);
	for (var index = 0u; index < pairs; index += 1u) {
		let pair = data_texel(header_at + 1u + index / 2u);
		let target_index = select(u32(pair.x), u32(pair.z), index % 2u == 1u);
		let weight = select(pair.y, pair.w, index % 2u == 1u);
		let packed = morph_delta(base + target_index * count + vertex);
		let position_xy = unpack2x16float(packed.x);
		let position_z_normal_x = unpack2x16float(packed.y);
		let normal_yz = unpack2x16float(packed.z);
		*position += vec3<f32>(position_xy, position_z_normal_x.x) * weight;
		*normal += vec3<f32>(position_z_normal_x.y, normal_yz) * weight;
	}
}

// A position in the mesh's own space, measured in metres of the model's
// rest pose, which ink on the surface reads. `params`' high half carries
// `log2(units)` as a half float so quantized and large scales stay normal.
fn local_position(position: vec3<f32>, params: u32) -> vec3<f32> {
	return position * exp2(unpack2x16float(params).y);
}

fn finish(
	world: vec4<f32>,
	normal: vec3<f32>,
	tangent: vec4<f32>,
	vertex: Vertex,
	instance: Instance,
) -> Varyings {
	var out: Varyings;
	out.clip = globals.view_projection * world;
	out.world_depth = vec4<f32>(world.xyz, -(globals.view * world).z);
	out.normal = normal;
	out.uv = vertex.uv;
	out.color = vertex.color;
	out.tint = instance.tint;
	out.emissive = instance.emissive;
	out.rim = instance.rim;
	let is_print = globals.style.x > 1.5;
	out.power_additive = vec2<f32>(
		select(bitcast<f32>(instance.params.z), 0.0, is_print),
		f32(instance.params.w & 1u),
	);
	out.ink = instance.ink;
	out.local = local_position(vertex.position, instance.params.w);
	out.print_meta = select(0u, instance.params.z, is_print);
	out.tangent = tangent;
	return out;
}

// The inverse transpose of `m`, up to positive scale, by cofactors;
// negated for mirrored transforms (negative determinant) so outward
// normals stay outward.
fn cofactor_matrix(m: mat3x3<f32>) -> mat3x3<f32> {
	let c0 = cross(m[1], m[2]);
	let sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	return mat3x3<f32>(c0 * sign, cross(m[2], m[0]) * sign, cross(m[0], m[1]) * sign);
}

// Normalizes vectors even at gltfpack-quantized scales (e.g. 5e-5 -> cofactor^2 ~ 1e-18)
// where a fixed 1e-12 threshold would zero out valid normals/tangents.
fn normalize_nonzero(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len_sq = dot(v, v);
	return select(fallback, v * inverseSqrt(len_sq), len_sq > 0.0);
}

@vertex
fn vs_static(vertex: Vertex, instance: Instance) -> Varyings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let world = model * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let cofactor = cofactor_matrix(m);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let det_sign = select(1.0, -1.0, dot(m[0], cross(m[1], m[2])) < 0.0);
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}

@vertex
fn vs_skinned(vertex: Vertex, skin: Skin, instance: Instance) -> Varyings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let world = skinning * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(skinning[0].xyz, skinning[1].xyz, skinning[2].xyz);
	let cofactor = cofactor_matrix(m);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let det_sign = select(1.0, -1.0, dot(m[0], cross(m[1], m[2])) < 0.0);
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
	let low = color / 12.92;
	let high = pow((color + 0.055) / 1.055, vec3<f32>(2.4));
	return select(high, low, color <= vec3<f32>(0.04045));
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
	let low = color * 12.92;
	let high = 1.055 * pow(color, vec3<f32>(1.0 / 2.4)) - 0.055;
	return select(high, low, color <= vec3<f32>(0.0031308));
}

// Khronos PBR Neutral: keeps base colours true up to bright highlights,
// which it compresses smoothly.
fn tonemap(color: vec3<f32>) -> vec3<f32> {
	let start = 0.76;
	let desaturation = 0.15;
	let x = min(color.r, min(color.g, color.b));
	let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
	var mapped = color - offset;
	let peak = max(mapped.r, max(mapped.g, mapped.b));
	if (peak < start) {
		return mapped;
	}
	let d = 1.0 - start;
	let new_peak = 1.0 - d * d / (peak + d - start);
	mapped *= new_peak / peak;
	let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
	return mix(mapped, vec3<f32>(new_peak), g);
}

fn irradiance(n: vec3<f32>) -> vec3<f32> {
	let sh = globals.sh;
	return max(vec3<f32>(0.0),
		sh[0].rgb
		+ sh[1].rgb * n.y + sh[2].rgb * n.z + sh[3].rgb * n.x
		+ sh[4].rgb * n.x * n.y + sh[5].rgb * n.y * n.z
		+ sh[6].rgb * (3.0 * n.z * n.z - 1.0)
		+ sh[7].rgb * n.x * n.z + sh[8].rgb * (n.x * n.x - n.y * n.y));
}

// Karis's fit of the split-sum environment BRDF, for mobile.
fn environment_brdf(specular: vec3<f32>, roughness: f32, n_dot_v: f32) -> vec3<f32> {
	let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
	let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
	let r = roughness * c0 + c1;
	let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
	let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
	return specular * ab.x + ab.y;
}

fn distribution(n_dot_h: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
	return a2 / (PI * d * d);
}

fn visibility(n_dot_v: f32, n_dot_l: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let v = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
	let l = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
	return 0.5 / max(v + l, 1.0e-5);
}

// Anisotropic GGX NDF & correlated Smith visibility (KHR_materials_anisotropy).
fn distribution_anisotropic(
	n_dot_h: f32,
	t_dot_h: f32,
	b_dot_h: f32,
	at: f32,
	ab: f32,
) -> f32 {
	let a2 = at * ab;
	let v = vec3<f32>(ab * t_dot_h, at * b_dot_h, a2 * n_dot_h);
	let v2 = dot(v, v);
	let w2 = a2 / max(v2, 1.0e-6);
	return a2 * w2 * w2 / PI;
}

fn visibility_anisotropic(
	n_dot_v: f32,
	n_dot_l: f32,
	t_dot_v: f32,
	b_dot_v: f32,
	t_dot_l: f32,
	b_dot_l: f32,
	at: f32,
	ab: f32,
) -> f32 {
	let gv = n_dot_l * length(vec3<f32>(at * t_dot_v, ab * b_dot_v, n_dot_v));
	let gl = n_dot_v * length(vec3<f32>(at * t_dot_l, ab * b_dot_l, n_dot_l));
	return 0.5 / max(gv + gl, 1.0e-5);
}

// Charlie NDF & Ashikhmin visibility for cloth/velvet sheen (KHR_materials_sheen).
fn distribution_charlie(n_dot_h: f32, roughness: f32) -> f32 {
	let alpha = max(roughness * roughness, 0.0049);
	let inv_a = 1.0 / alpha;
	let sin2 = max(1.0 - n_dot_h * n_dot_h, 0.0078125);
	return (2.0 + inv_a) * pow(sin2, inv_a * 0.5) / (2.0 * PI);
}

fn visibility_charlie(n_dot_v: f32, n_dot_l: f32) -> f32 {
	return 1.0 / max(4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v), 1.0e-4);
}

// Thin-film Airy interference reflectance (KHR_materials_iridescence, Belcour & Barla).
fn eval_iridescence(
	outside_ior: f32,
	eta2: f32,
	cos_theta1: f32,
	thickness_nm: f32,
	base_f0: vec3<f32>,
) -> vec3<f32> {
	let ior = mix(outside_ior, eta2, smoothstep(0.0, 0.03, thickness_nm));
	let sin_theta2_sq = (outside_ior / max(ior, 1.0e-4)) * (outside_ior / max(ior, 1.0e-4))
		* (1.0 - cos_theta1 * cos_theta1);
	let cos_theta2_sq = 1.0 - sin_theta2_sq;
	if (cos_theta2_sq < 0.0) {
		return vec3<f32>(1.0);
	}
	let cos_theta2 = sqrt(cos_theta2_sq);
	let r0 = (ior - outside_ior) / max(ior + outside_ior, 1.0e-4);
	let r12_0 = r0 * r0;
	let f12 = r12_0 + (1.0 - r12_0) * pow(1.0 - cos_theta1, 5.0);
	let phi12 = select(0.0, PI, ior < outside_ior);
	let opd = 2.0 * ior * thickness_nm * cos_theta2;
	// Evaluate interference across RGB reference wavelengths (650nm, 550nm, 450nm).
	let phase = (2.0 * PI * opd) / vec3<f32>(650.0, 550.0, 450.0) + vec3<f32>(phi12);
	let r23 = clamp(base_f0, vec3<f32>(0.02), vec3<f32>(0.98));
	let num = vec3<f32>(f12) + r23 + 2.0 * sqrt(vec3<f32>(f12) * r23) * cos(phase);
	let den = vec3<f32>(1.0) + vec3<f32>(f12) * r23 + 2.0 * sqrt(vec3<f32>(f12) * r23) * cos(phase);
	return clamp(num / max(den, vec3<f32>(1.0e-4)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Selects TEXCOORD_0 (`uv.xy`) or TEXCOORD_1 (`uv.zw`) for a texture slot bit.
fn slot_uv(uv: vec4<f32>, mask: u32, tex1_bit: u32) -> vec2<f32> {
	return select(uv.xy, uv.zw, (mask & tex1_bit) != 0u);
}

// A tangent frame from the screen-space derivatives of the position and the
// texture coordinate (Schüler), fallback when a mesh supplies degenerate
// tangents.
fn perturb(
	normal: vec3<f32>,
	dp1: vec3<f32>,
	dp2: vec3<f32>,
	duv1: vec2<f32>,
	duv2: vec2<f32>,
	sample_value: vec3<f32>,
) -> vec3<f32> {
	let dp2perp = cross(dp2, normal);
	let dp1perp = cross(normal, dp1);
	let t = dp2perp * duv1.x + dp1perp * duv2.x;
	let b = dp2perp * duv1.y + dp1perp * duv2.y;
	let scale = inverseSqrt(max(max(dot(t, t), dot(b, b)), 1.0e-12));
	let frame = mat3x3<f32>(t * scale, b * scale, normal);
	return normalize(frame * sample_value);
}

// A hash of a point, from 0 to 1, without sines (Hoskins).
fn hash(point: vec3<f32>) -> f32 {
	var q = fract(point * 0.1031);
	q += dot(q, q.zyx + 31.32);
	return fract((q.x + q.y) * q.z);
}

// Smooth value noise, from 0 to 1.
fn noise(point: vec3<f32>) -> f32 {
	let i = floor(point);
	let f = fract(point);
	let u = f * f * (3.0 - 2.0 * f);
	let a = mix(hash(i), hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
	let b = mix(hash(i + vec3<f32>(0.0, 1.0, 0.0)), hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
	let c = mix(hash(i + vec3<f32>(0.0, 0.0, 1.0)), hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
	let d = mix(hash(i + vec3<f32>(0.0, 1.0, 1.0)), hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
	return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

// How much the line's width wanders at a point of the model's own space:
// a factor around 1, fixed to the surface, drawn afresh at each boil step.
fn wobble(local: vec3<f32>) -> f32 {
	return 1.0 + globals.ink.w * (noise(local * WOBBLE_FREQUENCY + globals.ink_noise.xyz) * 2.0 - 1.0);
}

// Banded light: the colour, and in w how much of the darkest band the
// point is in. The bands' edges are antialiased over about a pixel, more
// with softness, and the darkest band takes the shade's tint, not black.
// The ambient light is flat (the irradiance's constant term), so it never
// smears the bands, and the highlight is a hard-edged spot.
fn toon_light(base: vec3<f32>, metallic: f32, roughness: f32, n: vec3<f32>, v: vec3<f32>, ao: f32) -> vec4<f32> {
	let l = globals.light_direction.xyz;
	let bands = globals.style.y;
	let n_dot_l = dot(n, l);
	// Steps at whole values of y, so each band is centred on a half.
	let y = (n_dot_l * 0.5 + 0.5) * bands + 0.5;
	let edge = clamp(0.5 * fwidth(y) + 0.5 * globals.style.z, 1.0e-5, 0.5);
	let level = clamp(floor(y) - 1.0 + smoothstep(0.5 - edge, 0.5 + edge, fract(y)), 0.0, bands - 1.0);
	let tone = mix(globals.shade.rgb, vec3<f32>(1.0), level / (bands - 1.0)) * ao;
	let light = globals.light_color.rgb * globals.light_direction.w / PI + globals.sh[0].rgb * globals.light_color.w;
	var color = base * tone * light;
	// Guard on uniform specular strength (keeping fwidth in uniform control
	// flow) and avoid normalize(vec3(0.0)) when directly backlit (l == -v).
	if (globals.style.w > 0.0) {
		let half_vec = l + v;
		let h_len2 = dot(half_vec, half_vec);
		let h = select(vec3<f32>(0.0), half_vec * inverseSqrt(max(h_len2, 1.0e-8)), h_len2 > 1.0e-8);
		let n_dot_h = dot(n, h);
		let spot = 1.0 - 0.15 * roughness * roughness;
		let spot_edge = max(fwidth(n_dot_h), 1.0e-5);
		let highlight = smoothstep(spot - spot_edge, spot + spot_edge, n_dot_h)
			* select(0.0, 1.0, n_dot_l > 0.0 && h_len2 > 1.0e-8);
		color += highlight * globals.style.w * (1.0 - 0.5 * roughness) * mix(vec3<f32>(0.08), base, metallic)
			* globals.light_color.rgb * globals.light_direction.w;
	}
	return vec4<f32>(color, 1.0 - clamp(level, 0.0, 1.0));
}

// Hatching fixed to the model's own space: lines from 0 to 1, fading where
// they would be finer than the pixels can show.
fn hatching(local: vec3<f32>) -> f32 {
	let s = dot(local, vec3<f32>(0.53, 0.75, 0.40)) * HATCH_DENSITY;
	let width = max(fwidth(s), 1.0e-5);
	let distance = abs(fract(s + 0.5) - 0.5);
	let line = 1.0 - smoothstep(0.15 - width, 0.15 + width, distance);
	return line * (1.0 - smoothstep(0.2, 0.45, width));
}

// The inner line where a surface turns away from the viewer, from 0 to 1.
// n·v changes fastest there, so holding the line to a number of pixels of
// its gradient keeps it about half the outline's width, and flat faces seen
// edge on, where it hardly changes, stay clear.
fn inner_line(n_dot_v: f32, local: vec3<f32>, weight: f32) -> f32 {
	let gradient = fwidth(n_dot_v);
	let reach = 0.5 * globals.ink.x * weight * wobble(local) * gradient;
	return globals.ink.y * min(weight, 1.0) * (1.0 - smoothstep(reach, reach + max(gradient, 1.0e-5), n_dot_v));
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

// Relief-print hatching: symmetric two-edge antialiasing that fades smoothly
// to its exact mean tone as its device-pixel pitch shrinks below fade_px.
fn print_hatch(under: vec3<f32>, ink: vec3<f32>, u: f32, fw: f32, duty: f32) -> vec3<f32> {
	if (duty <= 0.0) {
		return under;
	}
	let centered = fract(u - 0.5 * duty + 0.5) - 0.5;
	let inside = 0.5 * duty - abs(centered);
	let cover = clamp(inside / fw + 0.5, 0.0, 1.0);
	let drawn = mix(under, ink, cover);
	let mean = mix(under, ink, duty);
	let fade_lo = globals.ink.y;
	let fade_span = max(globals.ink.z - fade_lo, 1.0e-4);
	let fade_hi = fade_lo + fade_span;
	let fade = smoothstep(fade_lo, fade_hi, 1.0 / fw);
	return mix(mean, drawn, fade);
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

// Relief-print shading: three un-tonemapped bands whose edges blend over
// about a pixel, object-space hatching and cross-hatching, turning-edge
// paper specular, and backlit spot rim. Skips all PBR textures (except the
// alpha of a Mask cutout or a Blend), lighting intensity, and tonemapping.
fn print_shade(in: Varyings, front: bool) -> vec4<f32> {
	let extra = data_texel(in.print_meta & 0x00ffffffu);
	let hatch_per_m = extra.w;
	// Every derivative is taken here, in uniform control flow, before any
	// branch on the part's flags and before any alpha discard.
	let u1 = dot(in.local, PRINT_HATCH_DIR) * hatch_per_m;
	let fw1 = max(fwidth(u1), 1.0e-5);
	let u2 = dot(in.local, PRINT_CROSS_DIR) * hatch_per_m * 1.1;
	let fw2 = max(fwidth(u2), 1.0e-5);
	let n = select(-1.0, 1.0, front) * safe_normalize(in.normal, vec3<f32>(0.0, 1.0, 0.0));
	let l = globals.light_direction.xyz;
	let n_dot_l = dot(n, l);
	// Half a pixel's change in N·L on either side of a band edge.
	let band_edge = 0.5 * max(fwidth(n_dot_l), 1.0e-5);
	let base_uv = slot_uv(in.uv, material.flags.z, 256u);

	var alpha = in.tint.a;
	if (material.flags.x == 1u) {
		var mask_alpha = material.base_color.a * in.color.a * in.tint.a;
		if ((material.flags.z & 1u) != 0u) {
			mask_alpha *= textureSample(base_texture, material_sampler, base_uv).a;
		}
		if (mask_alpha < bitcast<f32>(material.flags.w)) {
			discard;
		}
	} else if (material.flags.x == 2u) {
		alpha *= material.base_color.a * in.color.a;
		// The texture's alpha too, as PBR takes it, so the clear texels of
		// glass, hair cards and decals stay clear.
		if ((material.flags.z & 1u) != 0u) {
			alpha *= textureSample(base_texture, material_sampler, base_uv).a;
		}
	}

	let flags = in.print_meta >> 24u;
	let flat_mode = (flags & 1u) != 0u;
	let cross_enabled = (flags & 2u) != 0u;
	let rim_enabled = (flags & 4u) != 0u;

	var color = in.tint.rgb;
	if (!flat_mode) {
		let v = safe_normalize(globals.camera.xyz - in.world_depth.xyz, vec3<f32>(0.0, 0.0, 1.0));
		let n_dot_v = max(dot(n, v), 0.0);

		// How far into the lit band and into the deep band, from 0 to 1,
		// each rising over about a pixel at its edge.
		let t_lit = globals.print_bands.x;
		let t_deep = globals.print_bands.y;
		let lit_w = smoothstep(t_lit - band_edge, t_lit + band_edge, n_dot_l);
		let deep_w = 1.0 - smoothstep(t_deep - band_edge, t_deep + band_edge, n_dot_l);
		color = mix(mix(in.emissive.rgb, in.tint.rgb, lit_w), in.rim.rgb, deep_w);

		if (deep_w > 0.0 && in.rim.w > 0.0 && hatch_per_m > 0.0) {
			let duty = min(globals.shade.z, in.rim.w + globals.shade.y * max(t_deep - n_dot_l, 0.0));
			var hatched = print_hatch(color, in.ink.rgb, u1, fw1, duty);
			if (cross_enabled && n_dot_l < globals.print_bands.z && globals.shade.w > 0.0) {
				hatched = print_hatch(hatched, in.ink.rgb, u2, fw2, globals.shade.w);
			}
			color = mix(color, hatched, deep_w);
		}

		let half_vec = l + v;
		let half_len_sq = dot(half_vec, half_vec);
		if (in.emissive.w > 0.0 && n_dot_v < 0.5 && half_len_sq > 1.0e-8) {
			let n_dot_h = dot(n, half_vec * inverseSqrt(half_len_sq));
			if (n_dot_h > in.emissive.w) {
				color = globals.print_paper.rgb;
			}
		}

		if (rim_enabled && globals.print_bands.w > 0.0 && n_dot_v < globals.print_bands.w && n_dot_l < 0.05) {
			color = extra.rgb;
		}
	}

	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	let opacity = clamp(alpha, 0.0, 1.0);
	return vec4<f32>(color * opacity, opacity * (1.0 - in.power_additive.y));
}

// Evaluates extended glTF 2.0 PBR materials: IOR/specular, iridescence,
// anisotropy, clearcoat, sheen, transmission + Beer-Lambert volume, and
// subsurface scattering.
fn shade_extended_pbr(
	base_rgb: vec3<f32>,
	metallic: f32,
	roughness: f32,
	n: vec3<f32>,
	geo_n: vec3<f32>,
	v: vec3<f32>,
	t_dir: vec3<f32>,
	b_dir: vec3<f32>,
	ao: f32,
	emissive: vec3<f32>,
	csm_vis: f32,
) -> vec3<f32> {
	let ior = material.clearcoat_ior_spec.z;
	let spec_factor = material.clearcoat_ior_spec.w;
	let spec_tint = material.specular_color_aniso.rgb;
	let r_ior = (ior - 1.0) / max(ior + 1.0, 1.0e-4);
	let dielectric_f0 = min(vec3<f32>(r_ior * r_ior) * spec_tint, vec3<f32>(1.0)) * spec_factor;
	let specular_color = mix(dielectric_f0, base_rgb, metallic);
	let transmission = material.transmission_vol.x;
	let diffuse_color = base_rgb * (1.0 - metallic) * (1.0 - transmission);

	let alpha = roughness * roughness;
	let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);
	let l = globals.light_direction.xyz;
	let h = safe_normalize(l + v, n);
	let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
	let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
	let v_dot_h = clamp(dot(v, h), 0.0, 1.0);

	var fresnel = specular_color + (vec3<f32>(1.0) - specular_color) * pow(1.0 - v_dot_h, 5.0);
	let irid_factor = material.iridescence_aniso.x;
	if (irid_factor > 0.0) {
		let irid_fresnel = eval_iridescence(
			1.0,
			material.iridescence_aniso.y,
			v_dot_h,
			material.iridescence_aniso.z,
			specular_color,
		);
		fresnel = mix(fresnel, irid_fresnel, irid_factor);
	}

	let aniso = material.specular_color_aniso.w;
	var specular: vec3<f32>;
	if (abs(aniso) > 1.0e-3) {
		let rot = material.iridescence_aniso.w;
		let cs = cos(rot);
		let sn = sin(rot);
		let t_rot = safe_normalize(t_dir * cs + b_dir * sn, t_dir);
		let b_rot = safe_normalize(cross(n, t_rot), b_dir);
		let at = max(mix(alpha, 1.0, aniso * aniso), 0.002);
		let ab = max(alpha, 0.002);
		let d_aniso = distribution_anisotropic(n_dot_h, dot(t_rot, h), dot(b_rot, h), at, ab);
		let v_aniso = visibility_anisotropic(
			n_dot_v,
			n_dot_l,
			dot(t_rot, v),
			dot(b_rot, v),
			dot(t_rot, l),
			dot(b_rot, l),
			at,
			ab,
		);
		specular = d_aniso * v_aniso * fresnel;
	} else {
		specular = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
	}

	let light_rad = globals.light_color.rgb * globals.light_direction.w * csm_vis;
	var direct = (diffuse_color * (vec3<f32>(1.0) - fresnel) / PI + specular) * light_rad * n_dot_l;

	// Subsurface scattering wrap-diffuse + backlit translucency.
	let sss = material.transmission_vol.w;
	if (sss > 0.0) {
		let wrap = clamp((dot(n, l) + 0.5) / 1.5, 0.0, 1.0);
		let back_dir = safe_normalize(l + n * 0.4, l);
		let trans_lobe = pow(clamp(dot(v, -back_dir), 0.0, 1.0), 3.0);
		let sss_tint = material.subsurface_color.rgb * base_rgb;
		direct += sss_tint * (wrap * 0.45 + trans_lobe * 0.85) * sss * light_rad / PI;
	}

	let strength = globals.light_color.w;
	let r_vec = reflect(-v, n);
	let prefiltered = textureSampleLevel(
		environment,
		environment_sampler,
		r_vec,
		roughness * globals.params.w,
	).rgb;
	var env_spec_f0 = specular_color;
	if (irid_factor > 0.0) {
		let env_irid = eval_iridescence(
			1.0,
			material.iridescence_aniso.y,
			n_dot_v,
			material.iridescence_aniso.z,
			specular_color,
		);
		env_spec_f0 = mix(specular_color, env_irid, irid_factor);
	}
	var ambient = (diffuse_color * irradiance(n) + prefiltered * environment_brdf(env_spec_f0, roughness, n_dot_v))
		* strength * ao;

	// Transmission + Beer-Lambert volume attenuation.
	if (transmission > 0.0) {
		let refr = refract(-v, n, 1.0 / max(ior, 1.001));
		let refr_dir = select(refr, -v, dot(refr, refr) < 1.0e-5);
		let trans_mip = clamp(roughness * clamp(ior * 0.65 - 0.35, 0.0, 1.0), 0.0, 1.0) * globals.params.w;
		let env_trans = textureSampleLevel(environment, environment_sampler, refr_dir, trans_mip).rgb * strength;
		let thickness = material.transmission_vol.y;
		let inv_dist = material.transmission_vol.z;
		var atten = vec3<f32>(1.0);
		if (thickness > 0.0 && inv_dist > 0.0) {
			let sigma = -log(max(material.attenuation_color.rgb, vec3<f32>(1.0e-4))) * inv_dist;
			atten = exp(-sigma * thickness);
		}
		let fresnel_v = specular_color + (vec3<f32>(1.0) - specular_color) * pow(1.0 - n_dot_v, 5.0);
		ambient += env_trans * base_rgb * atten * (vec3<f32>(1.0) - fresnel_v) * transmission;
	}

	var result = direct + ambient;

	// Sheen micro-fiber grazing lobe (KHR_materials_sheen).
	let sheen_rgb = material.sheen.rgb;
	let sheen_peak = max(sheen_rgb.r, max(sheen_rgb.g, sheen_rgb.b));
	if (sheen_peak > 0.0) {
		let sr = clamp(material.sheen.w, 0.07, 1.0);
		let sheen_direct = sheen_rgb * distribution_charlie(n_dot_h, sr) * visibility_charlie(n_dot_v, n_dot_l)
			* light_rad * n_dot_l;
		let sheen_env = sheen_rgb * irradiance(n) * strength * ao * (0.25 + 0.75 * pow(1.0 - n_dot_v, 3.0));
		let sheen_scale = clamp(1.0 - 0.5 * sheen_peak * (1.0 - n_dot_v), 0.15, 1.0);
		result = result * sheen_scale + sheen_direct + sheen_env;
	}

	// Clearcoat dual-lobe lacquer layer (KHR_materials_clearcoat).
	let cc = material.clearcoat_ior_spec.x;
	if (cc > 0.0) {
		let cc_r = clamp(material.clearcoat_ior_spec.y, 0.045, 1.0);
		let cc_a = cc_r * cc_r;
		let cc_ndv = clamp(dot(geo_n, v), 1.0e-4, 1.0);
		let cc_ndl = clamp(dot(geo_n, l), 0.0, 1.0);
		let cc_ndh = clamp(dot(geo_n, h), 0.0, 1.0);
		let cc_f = 0.04 + 0.96 * pow(1.0 - v_dot_h, 5.0);
		let cc_f_env = 0.04 + 0.96 * pow(1.0 - cc_ndv, 5.0);
		let cc_direct = distribution(cc_ndh, cc_a) * visibility(cc_ndv, cc_ndl, cc_a)
			* cc_f * cc * light_rad * cc_ndl;
		let cc_pref = textureSampleLevel(
			environment,
			environment_sampler,
			reflect(-v, geo_n),
			cc_r * globals.params.w,
		).rgb;
		let cc_env = cc_pref * environment_brdf(vec3<f32>(0.04), cc_r, cc_ndv) * cc * strength * ao;
		result = result * (1.0 - cc * cc_f_env) + cc_direct + cc_env;
	}

	return result + emissive;
}

@fragment
fn fs_mesh(in: Varyings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
	let hidden = occluded(in.clip, in.world_depth.w);
	if (globals.style.x > 1.5) {
		// Shaded first and dropped after: on GLSL ES a discarded fragment
		// leaves its quad's derivatives undefined, and print_shade takes
		// fwidth and samples a texture.
		let printed = print_shade(in, front);
		if (hidden) {
			discard;
		}
		return printed;
	}
	if (hidden) {
		discard;
	}
	let mask = material.flags.z;
	let uv_base = slot_uv(in.uv, mask, 256u);
	let uv_surface = slot_uv(in.uv, mask, 512u);
	let uv_normal = slot_uv(in.uv, mask, 1024u);
	let uv_occlusion = slot_uv(in.uv, mask, 2048u);
	let uv_emissive = slot_uv(in.uv, mask, 4096u);

	var base = material.base_color * in.color * in.tint;
	if ((mask & 1u) != 0u) {
		let texel = textureSample(base_texture, material_sampler, uv_base);
		base *= vec4<f32>(srgb_to_linear(texel.rgb), texel.a);
	}
	if (material.flags.x == 1u && base.a < bitcast<f32>(material.flags.w)) {
		discard;
	}
	// Opaque and masked materials ignore their own alpha; an instance's
	// opacity still applies.
	if (material.flags.x != 2u) {
		base.a = in.tint.a;
	}
	var emissive = material.emissive.rgb * material.emissive.w;
	if ((mask & 16u) != 0u) {
		emissive *= srgb_to_linear(textureSample(emissive_texture, material_sampler, uv_emissive).rgb);
	}
	if (in.emissive.w >= 0.0) {
		emissive = in.emissive.rgb * in.emissive.w;
	}

	var color: vec3<f32>;
	let v = normalize(globals.camera.xyz - in.world_depth.xyz);
	var n = normalize(in.normal);
	if (!front) {
		n = -n;
	}
	let geo_n = n;
	// Orthogonalize MikkTSpace vertex tangent against shading normal.
	let raw_t = in.tangent.xyz - geo_n * dot(geo_n, in.tangent.xyz);
	let has_tangent = dot(raw_t, raw_t) > 1.0e-6;
	let t_world = select(
		safe_normalize(cross(geo_n, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(geo_n.z) < 0.999)), vec3<f32>(1.0, 0.0, 0.0)),
		raw_t * inverseSqrt(max(dot(raw_t, raw_t), 1.0e-12)),
		has_tangent,
	);
	let t_sign = select(1.0, -1.0, in.tangent.w < 0.0) * select(-1.0, 1.0, front);
	let b_world = cross(geo_n, t_world) * t_sign;

	// The surface's own facing, before a normal map, for the inner line:
	// from the file's normal, whichever way the triangle is wound, since
	// quantizing a mesh turns some of its tiniest triangles over.
	let surface_n_dot_v = abs(dot(n, v));
	let toon = globals.style.x > 0.5;
	var hatch = 0.0;
	if (material.flags.y != 0u) {
		color = base.rgb + emissive;
	} else {
		var metallic = material.surface.x;
		var roughness = material.surface.y;
		if ((mask & 2u) != 0u) {
			let surface = textureSample(surface_texture, material_sampler, uv_surface);
			roughness *= surface.g;
			metallic *= surface.b;
		}
		if ((mask & 4u) != 0u) {
			let sampled = textureSample(normal_texture, material_sampler, uv_normal).xyz * 2.0 - 1.0;
			let ts_n = vec3<f32>(sampled.xy * material.surface.z, sampled.z);
			// Taken for every fragment: browsers refuse a shader that takes
			// derivatives where only some fragments of a triangle go.
			let dp1 = dpdx(in.world_depth.xyz);
			let dp2 = dpdy(in.world_depth.xyz);
			let duv1 = dpdx(uv_normal);
			let duv2 = dpdy(uv_normal);
			if (has_tangent) {
				n = safe_normalize(t_world * ts_n.x + b_world * ts_n.y + geo_n * ts_n.z, geo_n);
			} else {
				n = perturb(n, dp1, dp2, duv1, duv2, ts_n);
			}
		}
		var ao = 1.0;
		if ((mask & 8u) != 0u) {
			ao = 1.0 + material.surface.w * (textureSample(occlusion_texture, material_sampler, uv_occlusion).r - 1.0);
		}
		roughness = clamp(roughness, 0.045, 1.0);
		if (toon) {
			let lit = toon_light(base.rgb, metallic, roughness, n, v, ao);
			color = lit.rgb + emissive;
			if (globals.shade.w > 0.0) {
				hatch = globals.shade.w * lit.w * hatching(in.local) * min(in.ink.w, 1.0);
			}
		} else {
			let alpha = roughness * roughness;
			let diffuse_color = base.rgb * (1.0 - metallic);
			let specular_color = mix(vec3<f32>(0.04), base.rgb, metallic);
			let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);

			let l = globals.light_direction.xyz;
			let h = normalize(l + v);
			let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
			let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
			let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
			let fresnel = specular_color + (1.0 - specular_color) * pow(1.0 - v_dot_h, 5.0);
			let specular = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
			let direct = (diffuse_color * (1.0 - fresnel) / PI + specular)
				* globals.light_color.rgb * globals.light_direction.w * n_dot_l;

			let strength = globals.light_color.w;
			let r = reflect(-v, n);
			let prefiltered = textureSampleLevel(environment, environment_sampler, r, roughness * globals.params.w).rgb;
			let ambient = (diffuse_color * irradiance(n) + prefiltered * environment_brdf(specular_color, roughness, n_dot_v))
				* strength * ao;
			color = direct + ambient + emissive;
			if ((mask & 65536u) != 0u) {
				color = shade_extended_pbr(
					base.rgb,
					metallic,
					roughness,
					n,
					geo_n,
					v,
					t_world,
					b_world,
					ao,
					emissive,
					1.0,
				);
			}
		}
	}

	// The rim: a glow along the silhouette, over everything else. Toon
	// shading draws it hard-edged, where the soft rim would reach half its
	// strength.
	let facing = 1.0 - clamp(dot(n, v), 0.0, 1.0);
	let facing_edge = max(fwidth(facing), 1.0e-5);
	if (in.rim.w > 0.0) {
		var rim = pow(facing, max(in.power_additive.x, 0.01));
		if (toon) {
			let start = pow(0.5, 1.0 / max(in.power_additive.x, 0.01));
			rim = smoothstep(start - facing_edge, start + facing_edge, facing);
		}
		color += in.rim.rgb * in.rim.w * rim;
	}

	// Skip inline tonemapping when rendering into an Rgba16Float HDR target
	// (`globals.params.y < -0.5`) so downstream bloom, auto-exposure, and
	// filmic tonemapping operate on linear scene radiance.
	if (globals.params.y >= -0.5) {
		color = tonemap(color * globals.params.x);
	}
	// Ink drawn on the surface, in the part's ink colour exactly: hatching in
	// the darkest band and the inner line. Both conditions are uniform, so
	// the inner line's derivatives are too.
	if (globals.ink.y > 0.0 || globals.shade.w > 0.0) {
		var inner = 0.0;
		if (globals.ink.y > 0.0) {
			inner = inner_line(surface_n_dot_v, in.local, in.ink.w);
		}
		color = mix(color, in.ink.rgb, max(hatch, inner));
	}
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	let opacity = clamp(base.a, 0.0, 1.0);
	// Premultiplied blending adds the colour and keeps what is behind it by
	// one minus alpha, so an additive part writes no alpha at all.
	return vec4<f32>(color * opacity, opacity * (1.0 - in.power_additive.y));
}

// The ink outline: the mesh again with its front faces culled, each vertex
// pushed out along its outline normal (welded at load, so hard edges stay
// closed) by the line's width in pixels, scaled by its depth so the width
// holds on screen. Pushing along the normal rather than across the screen
// also moves the hull behind the surface it outlines, so it never fights it
// for depth.
struct OutlineVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
}

struct OutlineInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(11) params: vec4<u32>,
	@location(14) ink: vec4<f32>,
}

struct OutlineVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) color: vec3<f32>,
	@location(1) view_depth: f32,
}

// The outline normal with the morph targets' change of normal added, in
// the space `transform`'s cofactors map to.
fn outline_normal(transform: mat3x3<f32>, welded: vec3<f32>, normal: vec3<f32>, rest: vec3<f32>) -> vec3<f32> {
	let cofactor = cofactor_matrix(transform);
	let turned = cofactor * (welded + normal - rest);
	let length_squared = dot(turned, turned);
	// A quantized mesh's tiny scale makes the cofactors tiny too, so only an
	// exact zero has no direction.
	return select(vec3<f32>(0.0), turned * inverseSqrt(length_squared), length_squared > 0.0);
}

// Relief-print wobble: reads per-part noise offset and frequency from the
// frame's data texture so each part has its own seed and boil slot.
fn print_wobble(local: vec3<f32>, extra_idx: u32) -> f32 {
	let noise_freq = data_texel(extra_idx + 1u);
	return 1.0 + globals.ink.w * (noise(local * noise_freq.w + noise_freq.xyz) * 2.0 - 1.0);
}

// `ink.w` is the instance's line weight and `vertex_weight` the model's own,
// from 0 to 2. An instance without a line collapses outside the view.
fn outline(world: vec4<f32>, normal: vec3<f32>, local: vec3<f32>, ink: vec4<f32>, vertex_weight: f32, params_z: u32) -> OutlineVaryings {
	var out: OutlineVaryings;
	out.color = ink.rgb;
	if (ink.w <= 0.0) {
		out.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
		out.view_depth = 0.0;
		return out;
	}
	var width: f32;
	if (globals.style.x > 1.5) {
		let extra_idx = params_z & 0x00ffffffu;
		let side_span = max(globals.shade.x - globals.style.w, 1.0e-4);
		let side_to = globals.style.w + side_span;
		let side = globals.style.y - globals.style.z * smoothstep(globals.style.w, side_to, dot(normal, globals.light_direction.xyz));
		let base_width = globals.ink.x * max(side, 0.0) * print_wobble(local, extra_idx);
		// Floor only the base width so part/vertex weights taper smoothly to 0.
		if (base_width > 0.0) {
			width = max(base_width, 1.0) * ink.w * vertex_weight;
		} else {
			width = 0.0;
		}
	} else {
		let shade = 0.5 - 0.5 * dot(normal, globals.light_direction.xyz);
		width = globals.ink.x * ink.w * (1.0 + globals.ink.z * shade) * wobble(local);
		// Hold a 1-pixel floor at full weight (>= 1), tapering the floor down to 0
		// as `ink.w` fades below 1 so fading a part's line out vanishes smoothly;
		// the model's own per-vertex weight may also taper it away.
		width = max(width, min(ink.w, 1.0)) * vertex_weight;
	}
	let depth = (globals.view_projection * world).w;
	let pushed = vec4<f32>(world.xyz + normal * (width * max(depth, 0.0) * globals.ink_noise.w), 1.0);
	out.clip = globals.view_projection * pushed;
	out.view_depth = -(globals.view * pushed).z;
	return out;
}

@vertex
fn vs_outline_static(vertex: OutlineVertex, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>) -> OutlineVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let world_normal = outline_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return outline(model * vec4<f32>(position, 1.0), world_normal, local, instance.ink, ink_vertex.w + 1.0, instance.params.z);
}

@vertex
fn vs_outline_skinned(vertex: OutlineVertex, skin: Skin, instance: OutlineInstance, @location(15) ink_vertex: vec4<f32>) -> OutlineVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let m = mat3x3<f32>(skinning[0].xyz, skinning[1].xyz, skinning[2].xyz);
	let world_normal = outline_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return outline(skinning * vec4<f32>(position, 1.0), world_normal, local, instance.ink, ink_vertex.w + 1.0, instance.params.z);
}

// The line's colour, exactly as the style or the part set it: no exposure
// or tonemapping, like a clear colour.
@fragment
fn fs_outline(in: OutlineVaryings) -> @location(0) vec4<f32> {
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// Same as `fs_outline` without `discard`, enabling hardware Early-Z and
// Early-Stencil rejection when real-world occlusion is inactive.
@fragment
fn fs_outline_solid(in: OutlineVaryings) -> @location(0) vec4<f32> {
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// Relief-print paper knockout: expands each figure past its key ink line in
// the same render pass, masked outside the figure by per-figure stencil refs.
struct KnockoutVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
}

struct KnockoutInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(8) tint: vec4<f32>,
	@location(11) params: vec4<u32>,
	@location(14) ink: vec4<f32>,
}

struct KnockoutVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) color: vec3<f32>,
	@location(1) view_depth: f32,
	@location(2) uv: vec2<f32>,
	@location(3) alpha: f32,
}

// Like `outline_normal`, flipping the cofactor for mirrored
// (negative-determinant) transforms and avoiding `inverseSqrt(0.0)`.
fn knockout_normal(transform: mat3x3<f32>, welded: vec3<f32>, normal: vec3<f32>, rest: vec3<f32>) -> vec3<f32> {
	let cofactor = cofactor_matrix(transform);
	let turned = cofactor * (welded + normal - rest);
	let length_squared = dot(turned, turned);
	if (length_squared > 0.0) {
		return turned * inverseSqrt(length_squared);
	}
	return vec3<f32>(0.0);
}

fn knockout(
	world: vec4<f32>,
	normal: vec3<f32>,
	local: vec3<f32>,
	uv: vec2<f32>,
	alpha: f32,
	ink: vec4<f32>,
	vertex_weight: f32,
	params_z: u32,
) -> KnockoutVaryings {
	var out: KnockoutVaryings;
	out.color = globals.print_paper.rgb;
	out.uv = uv;
	out.alpha = alpha;
	let enabled = ((params_z >> 24u) & 8u) != 0u;
	if (!enabled || globals.print_paper.w <= 0.0) {
		out.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
		out.view_depth = 0.0;
		return out;
	}
	var key_width = 0.0;
	if (ink.w > 0.0 && globals.ink.x > 0.0) {
		let extra_idx = params_z & 0x00ffffffu;
		let side_span = max(globals.shade.x - globals.style.w, 1.0e-4);
		let side_to = globals.style.w + side_span;
		let side = globals.style.y - globals.style.z * smoothstep(globals.style.w, side_to, dot(normal, globals.light_direction.xyz));
		let base_width = globals.ink.x * max(side, 0.0) * print_wobble(local, extra_idx);
		if (base_width > 0.0) {
			key_width = max(base_width, 1.0) * ink.w * vertex_weight;
		}
	}
	let total_width = key_width + globals.print_paper.w;
	// Remove any component toward the camera plane (`+z` in view space) so
	// double-sided open sheets expand purely laterally with zero forward depth
	// poke, while closed back faces (`dot <= 0`) keep their exact outward push.
	let cam_back = safe_normalize(
		vec3<f32>(globals.view[0].z, globals.view[1].z, globals.view[2].z),
		vec3<f32>(0.0, 0.0, 1.0),
	);
	var push_dir = normal - cam_back * max(dot(normal, cam_back), 0.0);
	let push_len2 = dot(push_dir, push_dir);
	if (push_len2 > 0.01) {
		push_dir *= inverseSqrt(push_len2);
	} else {
		push_dir = vec3<f32>(0.0);
	}
	let depth = (globals.view_projection * world).w;
	let pushed = world + vec4<f32>(push_dir * (total_width * max(depth, 0.0) * globals.ink_noise.w), 0.0);
	out.clip = globals.view_projection * pushed;
	// Unpushed surface depth keeps AR real-world occlusion aligned with the
	// figure's true distance.
	out.view_depth = -(globals.view * world).z;
	return out;
}

@vertex
fn vs_knockout_static(vertex: KnockoutVertex, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>) -> KnockoutVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let world_normal = knockout_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return knockout(
		model * vec4<f32>(position, 1.0),
		world_normal,
		local,
		vertex.uv.xy,
		vertex.color.a * instance.tint.a,
		instance.ink,
		ink_vertex.w + 1.0,
		instance.params.z,
	);
}

@vertex
fn vs_knockout_skinned(vertex: KnockoutVertex, skin: Skin, instance: KnockoutInstance, @location(15) ink_vertex: vec4<f32>) -> KnockoutVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let m = mat3x3<f32>(skinning[0].xyz, skinning[1].xyz, skinning[2].xyz);
	let world_normal = knockout_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return knockout(
		skinning * vec4<f32>(position, 1.0),
		world_normal,
		local,
		vertex.uv.xy,
		vertex.color.a * instance.tint.a,
		instance.ink,
		ink_vertex.w + 1.0,
		instance.params.z,
	);
}

@fragment
fn fs_knockout(in: KnockoutVaryings) -> @location(0) vec4<f32> {
	if (material.flags.x == 1u) {
		var mask_alpha = material.base_color.a * in.alpha;
		if ((material.flags.z & 1u) != 0u) {
			mask_alpha *= textureSample(base_texture, material_sampler, in.uv).a;
		}
		if (mask_alpha < bitcast<f32>(material.flags.w)) {
			discard;
		}
	}
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// Same as `fs_knockout` without `discard` or texture fetches, keeping hardware
// Early-Z and Early-Stencil active on opaque unoccluded knockout draws.
@fragment
fn fs_knockout_solid(in: KnockoutVaryings) -> @location(0) vec4<f32> {
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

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

@vertex
fn vs_shadow(@builtin(vertex_index) index: u32, instance: ShadowInstance) -> ShadowVaryings {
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

@fragment
fn fs_shadow(in: ShadowVaryings) -> @location(0) vec4<f32> {
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	// Solid under the model, fading out over the outer part of the disc.
	let falloff = 1.0 - smoothstep(0.2, 1.0, length(in.local));
	return vec4<f32>(0.0, 0.0, 0.0, in.opacity * falloff);
}
