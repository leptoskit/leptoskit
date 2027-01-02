// Reads an ordinary material's textures.

@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(2) var surface_texture: texture_2d<f32>;
@group(1) @binding(3) var normal_texture: texture_2d<f32>;
@group(1) @binding(4) var occlusion_texture: texture_2d<f32>;
@group(1) @binding(5) var emissive_texture: texture_2d<f32>;
@group(1) @binding(6) var material_sampler: sampler;
// How much the normals in each mip of a two-channel normal map disagree, from
// half the map's size down.
@group(1) @binding(7) var spread_texture: texture_2d<f32>;

// Whether the tide wets the material. Only stationary banks opt in: a prop at
// the same height stays dry.
override TIDAL: bool = (PARTS & 4u) != 0u;

// What water makes of a surface that says nothing about it: what it
// multiplies the colour by, and how rough it is at most.
const WET: vec4<f32> = vec4<f32>(0.7, 0.7, 0.7, 0.25);

// Only ground's own shader has to know where it stands.
fn on_ground(vertex: Varyings, plot: u32) -> Varyings {
	return vertex;
}

// The alpha of the base texture, 1 where there is none.
fn base_alpha(uv: vec2<f32>) -> f32 {
	if ((material.flags.z & 1u) == 0u) {
		return 1.0;
	}
	return textureSample(base_texture, material_sampler, uv).a;
}

// Whether a masked material covers a share of a pixel's samples. Otherwise it
// covers all of the pixel or nothing.
override COVERS_SAMPLES: bool = (PARTS & 8u) != 0u;

// The share of a pixel that a masked material leaves of itself, where `alpha`
// passes `cutoff` somewhere in it. It goes from none to all across one pixel,
// however blurred the texture is, so leaves far away keep their size.
fn covered(alpha: f32, cutoff: f32) -> f32 {
	return clamp((alpha - cutoff) / max(fwidth(alpha), 1.0e-4) + 0.5, 0.0, 1.0);
}

// How far it is to the other side of skin, in metres.
fn thickness_of(in: Varyings) -> f32 {
	if ((material.flags.z & 2097152u) == 0u) {
		return material.body.w;
	}
	let uv = slot_uv(in.uv, material.flags.z, 4096u);
	return material.body.w * textureSample(emissive_texture, material_sampler, uv).g;
}

// Reads the material's textures, dropping fragments a masked material cuts
// out. Unlit materials have no use for the second half, so they skip it.
fn read_surface(in: Varyings, front: bool) -> Surface {
	var surface = bare_surface(in, front);
	let mask = material.flags.z;
	let uv_base = slot_uv(in.uv, mask, 256u);

	var base = material.base_color * in.color * in.tint;
	var texel = vec4<f32>(1.0);
	if ((mask & 1u) != 0u) {
		texel = textureSample(base_texture, material_sampler, uv_base);
		base *= texel;
	}
	if (material.flags.x == 1u) {
		let cutoff = bitcast<f32>(material.flags.w);
		if (COVERS_SAMPLES) {
			surface.coverage = covered(base.a, cutoff);
			// Lighting what isn't there would cost as much as the leaves do.
			if (surface.coverage <= 0.0) {
				discard;
			}
		} else if (base.a < cutoff) {
			discard;
		}
	}
	return finish_surface(in, surface, base, texel);
}

// Same as `read_surface`, without any alpha-mask `discard` so opaque and
// blended pipelines preserve hardware HSR and Early-Z on tile-based GPUs.
fn read_surface_solid(in: Varyings, front: bool) -> Surface {
	let surface = bare_surface(in, front);
	let mask = material.flags.z;
	let uv_base = slot_uv(in.uv, mask, 256u);

	var base = material.base_color * in.color * in.tint;
	var texel = vec4<f32>(1.0);
	if ((mask & 1u) != 0u) {
		texel = textureSample(base_texture, material_sampler, uv_base);
		base *= texel;
	}
	return finish_surface(in, surface, base, texel);
}

fn finish_surface(in: Varyings, surface_in: Surface, base_in: vec4<f32>, texel: vec4<f32>) -> Surface {
	var surface = surface_in;
	var base = base_in;
	let mask = material.flags.z;
	let uv_surface = slot_uv(in.uv, mask, 512u);
	let uv_normal = slot_uv(in.uv, mask, 1024u);
	let uv_occlusion = slot_uv(in.uv, mask, 2048u);
	let uv_emissive = slot_uv(in.uv, mask, 4096u);

	// Opaque and masked materials ignore their own alpha; an instance's
	// opacity still applies.
	if (material.flags.x != 2u) {
		base.a = in.tint.a;
	}
	var emissive = material.emissive.rgb * material.emissive.w;
	if ((mask & 16u) != 0u) {
		emissive *= textureSample(emissive_texture, material_sampler, uv_emissive).rgb;
	}
	if (in.emissive.w >= 0.0) {
		emissive = in.emissive.rgb * in.emissive.w;
	}
	surface.base = base;
	surface.emissive = emissive;
	if (THIN || SKIN) {
		var sheet = vec4<f32>(1.0);
		if ((mask & 1572864u) != 0u) {
			sheet = textureSample(emissive_texture, material_sampler, uv_emissive);
		}
		let color = select(select(vec3<f32>(1.0), sheet.rgb, (mask & 524288u) != 0u), texel.rgb, (mask & 131072u) != 0u);
		let share = select(select(1.0, sheet.a, (mask & 1048576u) != 0u), texel.a, (mask & 262144u) != 0u);
		surface.thin = material.thin * vec4<f32>(color * in.color.rgb * in.tint.rgb, share);
	}

	if (material.flags.y == 0u) {
		var metallic = material.surface.x;
		var roughness = material.surface.y;
		var occlusion = 1.0;
		if ((mask & 2u) != 0u) {
			let texel = textureSample(surface_texture, material_sampler, uv_surface);
			occlusion = texel.r;
			// Kept in the surface from the start: a variable of its own makes
			// every material 2% slower.
			surface.strength *= select(1.0, texel.a, (mask & 4194304u) != 0u);
			roughness *= texel.g;
			metallic *= texel.b;
		}
		if (!REFLECTION && (mask & 4u) != 0u) {
			let texel = textureSample(normal_texture, material_sampler, uv_normal).xyz;
			let ts_n = tangent_normal(texel.xy, material.surface.z);
			// Taken for every fragment: browsers refuse a shader that takes
			// derivatives where only some fragments of a triangle go.
			let dp1 = dpdx(in.world_depth.xyz);
			let dp2 = dpdy(in.world_depth.xyz);
			let duv1 = dpdx(uv_normal);
			let duv2 = dpdy(uv_normal);
			if (surface.has_tangent) {
				surface.n = bumped(surface, ts_n);
			} else {
				surface.n = perturb(surface.geo_n, dp1, dp2, duv1, duv2, ts_n);
			}
			var spread = 0.0;
			if ((mask & 32u) != 0u) {
				spread = texel.z;
			} else if ((mask & 64u) != 0u) {
				// The map's own size has no spread, so it fades in with the
				// first mip.
				let size = vec2<f32>(textureDimensions(normal_texture));
				let footprint = max(length(duv1 * size), length(duv2 * size));
				spread = textureSample(spread_texture, material_sampler, uv_normal).r
					* clamp(log2(max(footprint, 1.0)), 0.0, 1.0);
			}
			roughness = widened(roughness, spread * material.surface.z);
		}
		if ((mask & 8u) != 0u) {
			if ((mask & 128u) == 0u) {
				let texel = textureSample(occlusion_texture, material_sampler, uv_occlusion);
				occlusion = texel.r;
				surface.strength *= select(1.0, texel.a, (mask & 8388608u) != 0u);
			}
			surface.ao = 1.0 + material.surface.w * (occlusion - 1.0);
		}
		surface.metallic = metallic;
		surface.roughness = clamp(roughness, 0.045, 1.0);
		if ((mask & 65536u) != 0u) {
			surface.strength *= material.clearcoat_ior_spec.w;
		}
		var wetness = in.part.z;
		if (TIDAL) {
			wetness = max(wetness, shore_wetness(in.world_depth.y));
		}
		// Dry surfaces run this too: a branch around it costs more.
		surface = soaked(surface, wetness, WET, 1.0);
	}
	return surface;
}
