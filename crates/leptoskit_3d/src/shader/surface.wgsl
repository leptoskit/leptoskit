// What a mesh's surface is made of at a fragment: the material's factors and
// textures, the normal map, and the tangent frame.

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

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(2) var surface_texture: texture_2d<f32>;
@group(1) @binding(3) var normal_texture: texture_2d<f32>;
@group(1) @binding(4) var occlusion_texture: texture_2d<f32>;
@group(1) @binding(5) var emissive_texture: texture_2d<f32>;
@group(1) @binding(6) var material_sampler: sampler;

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
	let low = color / 12.92;
	let high = pow((color + 0.055) / 1.055, vec3<f32>(2.4));
	return select(high, low, color <= vec3<f32>(0.04045));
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
