// The fragment stage of the lit meshes: reads the surface, shades it in the
// scene's style, adds the rim and the ink, and writes it out.

fn mesh_fragment(in: Varyings, front: bool) -> vec4<f32> {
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
			let sun = sun_visibility(in.world_depth.xyz, n, in.world_depth.w);
			let direct = (diffuse_color * (1.0 - fresnel) / PI + specular)
				* globals.light_color.rgb * globals.light_direction.w * n_dot_l * sun;
			let punctual = punctual_light(
				in.world_depth.xyz,
				in.clip.xy,
				in.world_depth.w,
				n,
				v,
				diffuse_color,
				specular_color,
				alpha,
				n_dot_v,
			);

			let strength = globals.light_color.w;
			let r = reflect(-v, n);
			let prefiltered = textureSampleLevel(environment, environment_sampler, r, roughness * globals.params.w).rgb;
			let ambient = (diffuse_color * irradiance(n) + prefiltered * environment_brdf(specular_color, roughness, n_dot_v))
				* strength * ao;
			color = direct + punctual + ambient + emissive;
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
					sun,
				) + punctual;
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
