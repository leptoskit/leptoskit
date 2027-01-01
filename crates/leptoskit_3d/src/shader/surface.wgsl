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

struct Surface {
	// Linear colour and alpha.
	base: vec4<f32>,
	emissive: vec3<f32>,
	// The normal, with the normal map applied.
	n: vec3<f32>,
	// The normal turned to the viewer, before the normal map, and the tangent
	// frame around it.
	geo_n: vec3<f32>,
	tangent: vec3<f32>,
	bitangent: vec3<f32>,
	metallic: f32,
	roughness: f32,
	// Ambient occlusion, 1 for none.
	ao: f32,
}

// Reads the material's textures, dropping fragments a masked material cuts
// out. Unlit materials have no use for the second half, so they skip it.
fn read_surface(in: Varyings, front: bool) -> Surface {
	var surface: Surface;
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
	surface.base = base;
	surface.emissive = emissive;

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
	surface.geo_n = geo_n;
	surface.tangent = t_world;
	surface.bitangent = b_world;

	surface.ao = 1.0;
	if (material.flags.y == 0u) {
		var metallic = material.surface.x;
		var roughness = material.surface.y;
		if ((mask & 2u) != 0u) {
			let texel = textureSample(surface_texture, material_sampler, uv_surface);
			roughness *= texel.g;
			metallic *= texel.b;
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
		if ((mask & 8u) != 0u) {
			surface.ao = 1.0 + material.surface.w * (textureSample(occlusion_texture, material_sampler, uv_occlusion).r - 1.0);
		}
		surface.metallic = metallic;
		surface.roughness = clamp(roughness, 0.045, 1.0);
	}
	surface.n = n;
	return surface;
}
