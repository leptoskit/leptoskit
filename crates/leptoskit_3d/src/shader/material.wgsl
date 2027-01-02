// What every kind of surface shares: the material's factors, the tangent frame,
// normal maps, and water soaking in. `surface.wgsl` or `ground.wgsl` reads the
// textures.

// The parts of the shader that this pipeline has, which `MeshClass` in `gpu.rs`
// chooses. Code that is compiled in slows a frame down even where it never runs,
// so what only some scenes or materials use goes behind a bit of this.
// 1: `LAYERS`, 2: `STYLES`, 4: `TIDAL`, 8: `COVERS_SAMPLES`, 16: `THIN`,
// 32: `SKIN`, 64: `PROBES`.
override PARTS: u32 = 3u;

struct Material {
	base_color: vec4<f32>,
	// rgb: emissive; w: strength.
	emissive: vec4<f32>,
	// metallic, roughness, normal scale, occlusion strength.
	surface: vec4<f32>,
	// x: alpha mode (0 opaque, 1 mask, 2 blend); y: unlit;
	// z: texture mask (bits 0..4 presence, bit 5 the normal map's blue is its
	// spread, bit 6 its spread is in spread_texture, bit 7 occlusion is in
	// surface_texture, bits 8..12 TEXCOORD_1 selector, bit 16 extended PBR, bits
	// 17 and 18 the colour of `thin` is also in base_texture, and its share in
	// that alpha, bits 19 and 20 they are in emissive_texture, bit 21 the green of
	// that is how thick skin is, bits 22 and 23 specular_factor is scaled by the
	// alpha of surface_texture or of occlusion_texture);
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
	// transmission, thickness, inv_attenuation_distance, pad.
	transmission_vol: vec4<f32>,
	// attenuation_color.rgb, pad.
	attenuation_color: vec4<f32>,
	// How far red, green, and blue light goes under skin before it turns, and how
	// thick the body is, in metres.
	body: vec4<f32>,
	// The colour of the light that comes through a thin surface, and how much
	// of what it scatters does. For skin, those of the light that gets under it.
	thin: vec4<f32>,
}

// Whether this pipeline draws thin surfaces, such as leaves, which let through
// some of the light that falls on them from behind.
override THIN: bool = (PARTS & 16u) != 0u;

// Whether this pipeline draws bodies that light gets into and leaves again close
// by, such as skin.
override SKIN: bool = (PARTS & 32u) != 0u;

@group(1) @binding(0) var<uniform> material: Material;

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
	// Down the screen is +y, and down the image is +v. Green points up it.
	let dp2perp = cross(normal, dp2);
	let dp1perp = cross(dp1, normal);
	let t = dp2perp * duv1.x + dp1perp * duv2.x;
	let b = -(dp2perp * duv1.y + dp1perp * duv2.y);
	let scale = inverseSqrt(max(max(dot(t, t), dot(b, b)), 1.0e-12));
	let frame = mat3x3<f32>(t * scale, b * scale, normal);
	return normalize(frame * sample_value);
}

// The normal in a normal map's red and green, with its bumps scaled. The
// third part is always worked out from the other two, so maps with two
// channels and with three read the same.
fn tangent_normal(texel: vec2<f32>, scale: f32) -> vec3<f32> {
	let slope = texel * 2.0 - 1.0;
	return vec3<f32>(slope * scale, sqrt(max(1.0 - dot(slope, slope), 0.0)));
}

// The roughness of a surface with bumps on it too small to see. `spread` is
// how rough they alone make it look, as GGX's alpha; the squares of alphas
// add up.
fn widened(roughness: f32, spread: f32) -> f32 {
	let alpha = roughness * roughness;
	return sqrt(sqrt(min(alpha * alpha + spread * spread, 1.0)));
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
	// Whether that frame follows the texture. Without tangents it is any.
	has_tangent: bool,
	metallic: f32,
	roughness: f32,
	// Ambient occlusion, 1 for none.
	ao: f32,
	// The same for what it mirrors, with contact shadows: see `mirrored_past`.
	mirrored: vec2<f32>,
	// How strongly it reflects, next to an ordinary surface.
	strength: f32,
	// The share of a pixel's samples that it covers.
	coverage: f32,
	// The light that comes through it from behind, as `Material.thin`.
	thin: vec4<f32>,
	// Of skin: how far it is to the other side, in metres, and how much the surface
	// turns along each metre, in radians.
	thickness: f32,
	bend: f32,
}

// The surface's own normal, before a normal map, on the side that is seen.
fn own_normal(in: Varyings, front: bool) -> vec3<f32> {
	return normalize(in.normal) * select(-1.0, 1.0, front);
}

// How far a surface turns for each metre that it comes nearer to `l`, in radians, where
// `l` grazes it. It takes derivatives, so all fragments have to call it.
//
// It counts turns to the side too. Where a nose bends in and then out again there is
// none towards `l`, though the surface there is not flat.
fn bend_toward(normal: vec3<f32>, position: vec3<f32>, l: vec3<f32>) -> f32 {
	let nearer = dot(position, l);
	let way = vec2<f32>(dpdx(nearer), dpdy(nearer));
	return length(dpdx(normal) * way.x + dpdy(normal) * way.y) / max(dot(way, way), 1.0e-20);
}

// The surface before any texture is read: smooth, and facing the viewer.
fn bare_surface(in: Varyings, front: bool) -> Surface {
	var surface: Surface;
	let geo_n = own_normal(in, front);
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
	surface.has_tangent = has_tangent;
	surface.n = geo_n;
	surface.ao = 1.0;
	surface.mirrored = vec2<f32>(1.0);
	surface.strength = 1.0;
	surface.coverage = 1.0;
	return surface;
}

// The surface's normal, tilted by one in its tangent frame.
fn bumped(surface: Surface, bump: vec3<f32>) -> vec3<f32> {
	return safe_normalize(
		surface.tangent * bump.x + surface.bitangent * bump.y + surface.geo_n * bump.z,
		surface.geo_n,
	);
}

// Soaks a surface, from dry at 0 to wet through at 1. Water fills the pores
// that scatter light, so colour gets darker and deeper, and the skin of water
// on top is smooth and brings back the shine that a dusty surface lacks.
//
// `wet` is what the soaked surface multiplies its colour by, and how rough it
// is at most. `strength` is how strongly it then reflects.
fn soaked(dry: Surface, wetness: f32, wet: vec4<f32>, strength: f32) -> Surface {
	var surface = dry;
	let porous = wetness * (1.0 - dry.metallic);
	surface.base = vec4<f32>(dry.base.rgb * mix(vec3<f32>(1.0), wet.rgb, porous), dry.base.a);
	surface.roughness = mix(dry.roughness, min(dry.roughness, wet.w), wetness);
	surface.strength = mix(dry.strength, strength, wetness * wetness);
	return surface;
}
