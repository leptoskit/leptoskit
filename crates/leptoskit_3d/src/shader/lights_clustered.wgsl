// Point, spot and area lights, from the clusters `clustered.wgsl` sorted them
// into. Reads `lighting` and the spot shadows from `shadows_cascaded.wgsl`.

const FP_CLUSTER_X: u32 = 16u;
const FP_CLUSTER_Y: u32 = 9u;
const FP_CLUSTER_Z: u32 = 24u;
const FP_MAX_LIGHTS_PER_CLUSTER: u32 = 64u;

struct GpuPunctualLight {
	position_range: vec4<f32>,
	direction_kind: vec4<f32>,
	color_intensity: vec4<f32>,
	extra: vec4<f32>,
}

@group(3) @binding(1) var<storage, read> punctual_lights: array<GpuPunctualLight>;
@group(3) @binding(2) var<storage, read> cluster_counts: array<u32>;
@group(3) @binding(3) var<storage, read> light_indices: array<u32>;

fn punctual_attenuation(dist_sq: f32, range: f32) -> f32 {
	let inv_r2 = 1.0 / max(range * range, 1.0e-4);
	let factor = dist_sq * inv_r2;
	let smooth_f = max(1.0 - factor * factor, 0.0);
	return (smooth_f * smooth_f) / max(dist_sq, 0.01);
}

// The light of every light in the fragment's cluster.
fn punctual_light(
	world_pos: vec3<f32>,
	frag_xy: vec2<f32>,
	view_depth: f32,
	n: vec3<f32>,
	geo_n: vec3<f32>,
	v: vec3<f32>,
	reflectance: Reflectance,
	alpha: f32,
	n_dot_v: f32,
) -> vec3<f32> {
	if (lighting.shadow_extra.w < 0.5) {
		return vec3<f32>(0.0);
	}
	let local_x = (frag_xy.x - lighting.cluster_params2.z) / max(lighting.cluster_params.w, 1.0);
	let local_y = (frag_xy.y - lighting.cluster_params2.w) / max(lighting.cluster_params2.x, 1.0);
	let cx = min(u32(clamp(local_x, 0.0, 0.9999) * f32(FP_CLUSTER_X)), FP_CLUSTER_X - 1u);
	let cy = min(u32(clamp(local_y, 0.0, 0.9999) * f32(FP_CLUSTER_Y)), FP_CLUSTER_Y - 1u);
	let depth_ratio = max(view_depth / max(lighting.cluster_params.x, 1.0e-4), 1.0);
	let cz = min(
		u32(clamp(log(depth_ratio) * lighting.cluster_params.z, 0.0, 0.9999) * f32(FP_CLUSTER_Z)),
		FP_CLUSTER_Z - 1u,
	);
	let cluster_idx = cz * (FP_CLUSTER_X * FP_CLUSTER_Y) + cy * FP_CLUSTER_X + cx;
	let count = min(cluster_counts[cluster_idx], FP_MAX_LIGHTS_PER_CLUSTER);
	let base = cluster_idx * FP_MAX_LIGHTS_PER_CLUSTER;

	var total = vec3<f32>(0.0);
	for (var i = 0u; i < count; i += 1u) {
		let light_idx = light_indices[base + i];
		let light = punctual_lights[light_idx];
		var to_light = light.position_range.xyz - world_pos;
		let kind = u32(light.direction_kind.w + 0.5);

		// AreaRect representative point for realistic glossy rectangular highlights.
		if (kind == 2u) {
			let ldir = light.direction_kind.xyz;
			let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(ldir.y) < 0.99);
			let right = normalize(cross(up, ldir));
			let ortho_up = cross(ldir, right);
			let r_vec = reflect(-v, n);
			let denom = dot(r_vec, ldir);
			if (abs(denom) > 1.0e-4) {
				let t_hit = dot(to_light, ldir) / denom;
				let hit = world_pos + r_vec * max(t_hit, 0.0) - light.position_range.xyz;
				let rx = clamp(dot(hit, right), -light.extra.x, light.extra.x);
				let ry = clamp(dot(hit, ortho_up), -light.extra.y, light.extra.y);
				to_light = (light.position_range.xyz + right * rx + ortho_up * ry) - world_pos;
			}
		}

		let dist_sq = dot(to_light, to_light);
		let range = light.position_range.w;
		if (dist_sq >= range * range) {
			continue;
		}
		let inv_dist = inverseSqrt(max(dist_sq, 1.0e-6));
		let l = to_light * inv_dist;
		// It shines on one side of a thin surface or the other.
		let behind = (THIN || SKIN) && dot(n, l) < 0.0;
		let lit_n = select(n, -n, behind);
		let lit_geo_n = select(geo_n, -geo_n, behind);
		let n_dot_l = clamp(dot(lit_n, l), 0.0, 1.0);
		if (n_dot_l <= 0.0) {
			continue;
		}

		var atten = punctual_attenuation(dist_sq, range);
		if (kind == 1u) {
			let spot_cos = dot(-l, light.direction_kind.xyz);
			let cone = clamp(
				(spot_cos - light.extra.y) / max(light.extra.x - light.extra.y, 1.0e-4),
				0.0,
				1.0,
			);
			atten *= cone * cone;
		} else if (kind == 2u) {
			let area_facing = max(dot(-l, light.direction_kind.xyz), 0.0);
			atten *= area_facing;
		}
		if (atten <= 1.0e-5) {
			continue;
		}

		var shadow = 1.0;
		let shadow_slot = i32(light.extra.z);
		if (shadow_slot >= 0 && lighting.shadow_params.x > 0.5) {
			var place = world_pos;
			if (SKIN && behind) {
				place += l * sent.past;
			}
			shadow = sample_local_shadow(place, lit_geo_n, u32(shadow_slot));
		}

		let h = safe_normalize(l + v, n);
		let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
		let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
		let fresnel = fresnel_schlick(reflectance.specular, reflectance.edge, v_dot_h);
		let spec = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
		let radiance = light.color_intensity.rgb * (light.color_intensity.w * atten * shadow);
		let color = select(reflectance.diffuse * (1.0 - fresnel) / PI + spec, reflectance.through / PI, behind);
		let bumpy = n_dot_l * bump_light(lit_n, lit_geo_n, l);
		total += color * radiance * bumpy;
		if (SKIN) {
			send(radiance, fresnel, dot(geo_n, l) * dot(geo_n, n), bumpy);
		}
	}
	return total;
}
