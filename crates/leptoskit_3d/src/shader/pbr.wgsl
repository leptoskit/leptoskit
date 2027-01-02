// Physically based shading: adds up the sun, the punctual lights, and the
// environment on a surface, for plain and extended glTF materials. Reads no
// textures but the environment's.

// Whether this pipeline can draw materials with layers, such as a clear coat.
// The rest of the extended ones are only a matter of what `surface_reflectance`
// finds.
override LAYERS: bool = (PARTS & 1u) != 0u;

// What the surface's colour and metal, and the material's strength of
// reflection, make of it.
fn surface_reflectance(surface: Surface) -> Reflectance {
	let base = surface.base.rgb;
	let metallic = surface.metallic;
	var transmission = 0.0;
	var specular = vec3<f32>(0.04) * surface.strength;
	if ((material.flags.z & 65536u) != 0u) {
		let ior = material.clearcoat_ior_spec.z;
		let r_ior = (ior - 1.0) / max(ior + 1.0, 1.0e-4);
		transmission = material.transmission_vol.x;
		specular = min(vec3<f32>(r_ior * r_ior) * material.specular_color_aniso.rgb, vec3<f32>(1.0)) * surface.strength;
	}
	var through = vec3<f32>(0.0);
	if (THIN || SKIN) {
		transmission += (1.0 - transmission) * surface.thin.w;
	}
	if (THIN) {
		through = surface.thin.rgb * surface.thin.w * (1.0 - metallic);
	}
	return Reflectance(
		base * (1.0 - metallic) * (1.0 - transmission),
		mix(specular, base, metallic),
		mix(surface.strength, 1.0, metallic),
		through,
	);
}

// How much of what the surface reflects from the direction `r` reaches it.
fn reflection_past(surface: Surface, r: vec3<f32>, v: vec3<f32>, n_dot_v: f32, roughness: f32) -> f32 {
	if (REFLECTION) {
		let above = clamp(dot(surface.geo_n, r), 0.0, 1.0);
		return above * above;
	}
	if (CONTACT_SHADOWS) {
		let past = surface.mirrored;
		return reflection_occlusion(r, v, surface.geo_n, n_dot_v, roughness, past.x) * past.y;
	}
	return reflection_occlusion(r, v, surface.geo_n, n_dot_v, roughness, surface.ao);
}

// `sun` is how much of the sun reaches the surface.
fn shade_pbr(in: Varyings, surface: Surface, v: vec3<f32>, sun: f32) -> vec3<f32> {
	let n = surface.n;
	let roughness = surface.roughness;
	let alpha = roughness * roughness;
	let reflectance = surface_reflectance(surface);
	let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);

	let l = globals.light_direction.xyz;
	let h = normalize(l + v);
	let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
	let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
	let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
	let fresnel = fresnel_schlick(reflectance.specular, reflectance.edge, v_dot_h);
	let specular = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
	let bump = select(1.0, bump_light(n, surface.geo_n, l), !REFLECTION && (material.flags.z & 4u) != 0u);
	let direct = (reflectance.diffuse * (1.0 - fresnel) / PI + specular)
		* globals.light_color.rgb * globals.light_direction.w * n_dot_l * bump * sun;
	if (SKIN) {
		sent.past = way_past(surface.thickness);
	}
	let punctual = punctual_light(
		in.world_depth.xyz,
		in.clip.xy,
		in.world_depth.w,
		n,
		surface.geo_n,
		v,
		reflectance,
		alpha,
		n_dot_v,
	);

	let strength = globals.light_color.w;
	let probed = probed_at(in.world_depth.xyz, surface.geo_n);
	let r = reflect(-v, n);
	let mirrored = environment_brdf(reflectance.specular, reflectance.edge, roughness, n_dot_v);
	let past = reflection_past(surface, r, v, n_dot_v, roughness);
	var around = Around();
	if (!SKIN) {
		around = scattered_around(probed, n, reflectance.diffuse, surface.ao);
	}
	let reflected = mirrored_around(probed, r, roughness, mirrored, past);
	around = Around(around.sky + reflected.sky, around.bounced + reflected.bounced);
	let ambient = in_place(probed, around) * strength;
	// Chosen last, not returned early: measured on an M4, an early return made
	// a busy frame with shadow maps about 2% slower.
	var color = direct + punctual + ambient + surface.emissive;
	if (SKIN) {
		color += light_from_skin(surface, reflectance.diffuse, fresnel, mirrored, sun, probed);
	}
	if (LAYERS && (material.flags.z & 65536u) != 0u) {
		color = shade_extended_pbr(surface, reflectance, v, sun, probed) + punctual;
	}
	if (THIN) {
		color += light_through(surface, reflectance.through, sun, probed);
	}
	return color;
}

// The light of the sun and the sky that falls on the back of a thin surface and
// leaves by the front. It is scattered on the way, so it looks the same from
// everywhere. `punctual_light` adds that of the lamps.
fn light_through(surface: Surface, color: vec3<f32>, sun: f32, probed: Probed) -> vec3<f32> {
	let n = -surface.n;
	let l = globals.light_direction.xyz;
	let direct = globals.light_color.rgb * globals.light_direction.w
		* clamp(dot(n, l), 0.0, 1.0) * bump_light(n, -surface.geo_n, l) * sun / PI;
	let indirect = in_place(probed, scattered_around(probed, n, vec3<f32>(1.0), surface.ao));
	return color * (direct + indirect * globals.light_color.w);
}

// Evaluates extended glTF 2.0 PBR materials: IOR/specular, iridescence,
// anisotropy, clearcoat, sheen, and transmission + Beer-Lambert volume.
fn shade_extended_pbr(
	surface: Surface,
	reflectance: Reflectance,
	v: vec3<f32>,
	sun: f32,
	probed: Probed,
) -> vec3<f32> {
	let base_rgb = surface.base.rgb;
	let roughness = surface.roughness;
	let n = surface.n;
	let geo_n = surface.geo_n;
	let t_dir = surface.tangent;
	let b_dir = surface.bitangent;
	let ao = surface.ao;

	let ior = material.clearcoat_ior_spec.z;
	let transmission = material.transmission_vol.x;
	let diffuse_color = reflectance.diffuse;
	let specular_color = reflectance.specular;

	let alpha = roughness * roughness;
	let n_dot_v = clamp(dot(n, v), 1.0e-4, 1.0);
	let l = globals.light_direction.xyz;
	let h = safe_normalize(l + v, n);
	let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
	let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
	let v_dot_h = clamp(dot(v, h), 0.0, 1.0);

	var fresnel = fresnel_schlick(specular_color, reflectance.edge, v_dot_h);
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

	let light_rad = globals.light_color.rgb * globals.light_direction.w * sun;
	let bump_rad = light_rad * n_dot_l * bump_light(n, geo_n, l);
	let direct = (diffuse_color * (vec3<f32>(1.0) - fresnel) / PI + specular) * bump_rad;

	let strength = globals.light_color.w;
	let r_vec = reflect(-v, n);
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
	let mirrored = environment_brdf(env_spec_f0, reflectance.edge, roughness, n_dot_v);
	let past = reflection_past(surface, r_vec, v, n_dot_v, roughness);
	var around = Around();
	if (!SKIN) {
		around = scattered_around(probed, n, diffuse_color, ao);
	}
	let reflected = mirrored_around(probed, r_vec, roughness, mirrored, past);
	around = Around(around.sky + reflected.sky, around.bounced + reflected.bounced);
	var ambient = in_place(probed, around) * strength;

	// Transmission + Beer-Lambert volume attenuation.
	if (transmission > 0.0) {
		let refr = refract(-v, n, 1.0 / max(ior, 1.001));
		let refr_dir = select(refr, -v, dot(refr, refr) < 1.0e-5);
		let trans_roughness = clamp(roughness * clamp(ior * 0.65 - 0.35, 0.0, 1.0), 0.0, 1.0);
		let env_trans = in_place(
			probed,
			mirrored_around(probed, refr_dir, trans_roughness, vec3<f32>(1.0), 1.0),
		) * strength;
		let thickness = material.transmission_vol.y;
		let inv_dist = material.transmission_vol.z;
		var atten = vec3<f32>(1.0);
		if (thickness > 0.0 && inv_dist > 0.0) {
			let sigma = -log(max(material.attenuation_color.rgb, vec3<f32>(1.0e-4))) * inv_dist;
			atten = exp(-sigma * thickness);
		}
		let fresnel_v = fresnel_schlick(specular_color, reflectance.edge, n_dot_v);
		ambient += env_trans * base_rgb * atten * (vec3<f32>(1.0) - fresnel_v) * transmission;
	}

	var result = direct + ambient;
	if (SKIN) {
		result += light_from_skin(surface, reflectance.diffuse, fresnel, mirrored, sun, probed);
	}

	// Sheen micro-fiber grazing lobe (KHR_materials_sheen).
	let sheen_rgb = material.sheen.rgb;
	let sheen_peak = max(sheen_rgb.r, max(sheen_rgb.g, sheen_rgb.b));
	if (sheen_peak > 0.0) {
		let sr = clamp(material.sheen.w, 0.07, 1.0);
		let sheen_direct = sheen_rgb * distribution_charlie(n_dot_h, sr) * visibility_charlie(n_dot_v, n_dot_l)
			* bump_rad;
		let sheen_view = 0.25 + 0.75 * pow(1.0 - n_dot_v, 3.0);
		let sheen_around = Around(
			sheen_rgb * irradiance(n) * strength * sky_past(probed, n, ao),
			sheen_rgb * strength * bounced_past(probed, n, ao),
		);
		let sheen_env = in_place(probed, sheen_around) * sheen_view;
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
		let cc_r_vec = reflect(-v, geo_n);
		let cc_past = reflection_past(surface, cc_r_vec, v, cc_ndv, cc_r);
		let cc_mirrored = environment_brdf(vec3<f32>(0.04), 1.0, cc_r, cc_ndv);
		let cc_around = mirrored_around(probed, cc_r_vec, cc_r, cc_mirrored, cc_past);
		let cc_env = in_place(probed, cc_around) * cc * strength;
		result = result * (1.0 - cc * cc_f_env) + cc_direct + cc_env;
	}

	return result + surface.emissive;
}
