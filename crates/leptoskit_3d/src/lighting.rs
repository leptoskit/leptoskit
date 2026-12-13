//! 4-Cascade Cascaded Shadow Maps (CSM), local spotlight shadow atlas, and
//! 3D Clustered Forward+ GPU light culling (`RenderTier::Modern`).

use glam::Mat4;
use glam::Vec3;
use glam::Vec4;

use crate::gpu::Gpu;
use crate::graph::GpuTimestampProfiler;
use crate::protocol::PunctualLight;
use crate::protocol::PunctualLightKind;
use crate::protocol::ShadowConfig;
use crate::sanitize::MAX_PUNCTUAL_LIGHTS;
use crate::upload::DEPTH_FORMAT;

/// Horizontal frustum clusters (`16 × 9 × 24 = 3,456` clusters).
pub const CLUSTER_X: u32 = 16;
/// Vertical frustum clusters.
pub const CLUSTER_Y: u32 = 9;
/// Exponential depth slices.
pub const CLUSTER_Z: u32 = 24;
/// Total 3D frustum clusters.
pub const CLUSTER_COUNT: usize = (CLUSTER_X * CLUSTER_Y * CLUSTER_Z) as usize;
/// Maximum culled punctual light indices stored per cluster.
pub const MAX_LIGHTS_PER_CLUSTER: usize = 64;
/// Maximum shadow-casting spotlights rendered into the 4×4 local shadow atlas.
pub const MAX_LOCAL_SHADOWS: usize = 16;
/// Resolution of the 4×4 local shadow atlas (`4 × 512 = 2048`).
pub const LOCAL_SHADOW_ATLAS_SIZE: u32 = 2048;
/// Resolution of one tile inside the local shadow atlas.
pub const LOCAL_SHADOW_TILE_SIZE: u32 = LOCAL_SHADOW_ATLAS_SIZE / 4;

/// Depth-only CSM & local shadow atlas vertex shader WGSL source.
#[must_use]
pub const fn csm_shader_source() -> &'static str {
	include_str!("shadow_csm.wgsl")
}

/// 3D Clustered Forward+ light culling compute shader WGSL source.
#[must_use]
pub const fn clustered_shader_source() -> &'static str {
	include_str!("clustered.wgsl")
}

/// Returns the Forward+ PBR shader derived from `shader.wgsl` with `@group(3)`
/// bindings for 4-cascade CSM PCF/PCSS shadows and 3D Clustered Forward+
/// punctual lights (`Point`, `Spot`, `AreaRect`).
///
/// The base `shader.wgsl` stays free of storage buffers and depth comparison
/// arrays so `RenderTier::Compat` (WebGL2 / OpenGL ES 3.0) remains intact.
#[must_use]
pub fn forward_plus_shader_source() -> String {
	let base = include_str!("shader.wgsl");
	let after_morphs = "@group(2) @binding(0) var morphs: texture_2d<u32>;";
	let direct_anchor = "\t\t\tlet direct = (diffuse_color * (1.0 - fresnel) / PI + specular)\n\t\t\t\t* globals.light_color.rgb * globals.light_direction.w * n_dot_l;\n\n\t\t\tlet strength = globals.light_color.w;\n\t\t\tlet r = reflect(-v, n);\n\t\t\tlet prefiltered = textureSampleLevel(environment, environment_sampler, r, roughness * globals.params.w).rgb;\n\t\t\tlet ambient = (diffuse_color * irradiance(n) + prefiltered * environment_brdf(specular_color, roughness, n_dot_v))\n\t\t\t\t* strength * ao;\n\t\t\tcolor = direct + ambient + emissive;\n\t\t\tif ((mask & 65536u) != 0u) {\n\t\t\t\tcolor = shade_extended_pbr(\n\t\t\t\t\tbase.rgb,\n\t\t\t\t\tmetallic,\n\t\t\t\t\troughness,\n\t\t\t\t\tn,\n\t\t\t\t\tgeo_n,\n\t\t\t\t\tv,\n\t\t\t\t\tt_world,\n\t\t\t\t\tb_world,\n\t\t\t\t\tao,\n\t\t\t\t\temissive,\n\t\t\t\t\t1.0,\n\t\t\t\t);\n\t\t\t}";

	assert!(
		base.contains(after_morphs),
		"forward_plus_shader_source: missing morphs binding anchor"
	);
	assert!(
		base.contains(direct_anchor),
		"forward_plus_shader_source: missing PBR direct lighting anchor"
	);

	let injected_group3 = format!("{after_morphs}\n{FORWARD_PLUS_GROUP3_WGSL}");
	let injected_lighting = "\t\t\tlet csm_vis = sample_csm_shadow(in.world_depth.xyz, n, in.world_depth.w);\n\t\t\tlet direct = (diffuse_color * (1.0 - fresnel) / PI + specular)\n\t\t\t\t* globals.light_color.rgb * globals.light_direction.w * n_dot_l * csm_vis;\n\t\t\tlet punctual = evaluate_clustered_lights(\n\t\t\t\tin.world_depth.xyz,\n\t\t\t\tin.clip.xy,\n\t\t\t\tin.world_depth.w,\n\t\t\t\tn,\n\t\t\t\tv,\n\t\t\t\tdiffuse_color,\n\t\t\t\tspecular_color,\n\t\t\t\talpha,\n\t\t\t\tn_dot_v,\n\t\t\t);\n\n\t\t\tlet strength = globals.light_color.w;\n\t\t\tlet r = reflect(-v, n);\n\t\t\tlet prefiltered = textureSampleLevel(environment, environment_sampler, r, roughness * globals.params.w).rgb;\n\t\t\tlet ambient = (diffuse_color * irradiance(n) + prefiltered * environment_brdf(specular_color, roughness, n_dot_v))\n\t\t\t\t* strength * ao;\n\t\t\tcolor = direct + punctual + ambient + emissive;\n\t\t\tif ((mask & 65536u) != 0u) {\n\t\t\t\tcolor = shade_extended_pbr(\n\t\t\t\t\tbase.rgb,\n\t\t\t\t\tmetallic,\n\t\t\t\t\troughness,\n\t\t\t\t\tn,\n\t\t\t\t\tgeo_n,\n\t\t\t\t\tv,\n\t\t\t\t\tt_world,\n\t\t\t\t\tb_world,\n\t\t\t\t\tao,\n\t\t\t\t\temissive,\n\t\t\t\t\tcsm_vis,\n\t\t\t\t) + punctual;\n\t\t\t}";

	base.replacen(after_morphs, &injected_group3, 1)
		.replacen(direct_anchor, injected_lighting, 1)
}

const FORWARD_PLUS_GROUP3_WGSL: &str = r"
const FP_CLUSTER_X: u32 = 16u;
const FP_CLUSTER_Y: u32 = 9u;
const FP_CLUSTER_Z: u32 = 24u;
const FP_MAX_LIGHTS_PER_CLUSTER: u32 = 64u;

struct LightingHeader {
	cascade_vp: array<mat4x4<f32>, 4>,
	// View-space far distance of each cascade [0..3].
	cascade_splits: vec4<f32>,
	// x: shadows_enabled (0/1); y: depth_bias; z: normal_bias; w: pcf_radius.
	shadow_params: vec4<f32>,
	// x: cascade_count; y: inv_csm_resolution; z: pcss_light_size; w: light_count.
	shadow_extra: vec4<f32>,
	// x: near; y: far; z: inv_log_far_over_near; w: viewport_w.
	cluster_params: vec4<f32>,
	// x: viewport_h; y: local_shadow_count; z: viewport_x; w: viewport_y.
	cluster_params2: vec4<f32>,
	local_shadow_vp: array<mat4x4<f32>, 16>,
	// xy: atlas tile uv origin; zw: atlas tile uv size.
	local_shadow_rect: array<vec4<f32>, 16>,
}

struct GpuPunctualLight {
	position_range: vec4<f32>,
	direction_kind: vec4<f32>,
	color_intensity: vec4<f32>,
	extra: vec4<f32>,
}

@group(3) @binding(0) var<uniform> lighting: LightingHeader;
@group(3) @binding(1) var<storage, read> punctual_lights: array<GpuPunctualLight>;
@group(3) @binding(2) var<storage, read> cluster_counts: array<u32>;
@group(3) @binding(3) var<storage, read> light_indices: array<u32>;
@group(3) @binding(4) var csm_shadow_map: texture_depth_2d_array;
@group(3) @binding(5) var shadow_cmp_sampler: sampler_comparison;
@group(3) @binding(6) var local_shadow_atlas: texture_depth_2d;

// 9-tap Vogel disk offsets for smooth PCF filtering without grid banding.
const VOGEL_OFFSETS: array<vec2<f32>, 9> = array<vec2<f32>, 9>(
	vec2<f32>(0.0, 0.0),
	vec2<f32>(0.333, 0.0),
	vec2<f32>(-0.348, 0.324),
	vec2<f32>(0.049, -0.575),
	vec2<f32>(0.453, 0.491),
	vec2<f32>(-0.742, -0.072),
	vec2<f32>(0.506, -0.642),
	vec2<f32>(0.135, 0.871),
	vec2<f32>(-0.785, -0.520),
);

fn sample_cascade_pcf(world_pos: vec3<f32>, normal: vec3<f32>, cascade: u32) -> f32 {
	let biased = world_pos + normal * lighting.shadow_params.z;
	let clip = lighting.cascade_vp[cascade] * vec4<f32>(biased, 1.0);
	let ndc = clip.xyz / max(clip.w, 1.0e-5);
	let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
	if (any(uv < vec2<f32>(0.001)) || any(uv > vec2<f32>(0.999)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
		return 1.0;
	}
	let ref_depth = clamp(ndc.z - lighting.shadow_params.y, 0.0, 1.0);
	let pcss_boost = 1.0 + lighting.shadow_extra.z * f32(cascade + 1u) * 0.35;
	let radius = lighting.shadow_params.w * lighting.shadow_extra.y * pcss_boost;
	var vis = 0.0;
	for (var i = 0u; i < 9u; i += 1u) {
		let offset = VOGEL_OFFSETS[i] * radius;
		vis += textureSampleCompareLevel(
			csm_shadow_map,
			shadow_cmp_sampler,
			uv + offset,
			i32(cascade),
			ref_depth,
		);
	}
	return vis * (1.0 / 9.0);
}

fn sample_csm_shadow(world_pos: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	if (lighting.shadow_params.x < 0.5) {
		return 1.0;
	}
	let count = max(u32(lighting.shadow_extra.x + 0.5), 1u);
	var cascade = count - 1u;
	if (view_depth < lighting.cascade_splits.x) {
		cascade = 0u;
	} else if (count > 1u && view_depth < lighting.cascade_splits.y) {
		cascade = 1u;
	} else if (count > 2u && view_depth < lighting.cascade_splits.z) {
		cascade = 2u;
	}
	let primary = sample_cascade_pcf(world_pos, normal, cascade);
	if (cascade + 1u < count) {
		let split_end = lighting.cascade_splits[cascade];
		let blend_band = split_end * 0.1;
		let t = clamp((view_depth - (split_end - blend_band)) / max(blend_band, 1.0e-4), 0.0, 1.0);
		if (t > 0.0) {
			let next_vis = sample_cascade_pcf(world_pos, normal, cascade + 1u);
			return mix(primary, next_vis, t);
		}
	}
	return primary;
}

fn sample_local_shadow(world_pos: vec3<f32>, normal: vec3<f32>, slot: u32) -> f32 {
	let biased = world_pos + normal * lighting.shadow_params.z;
	let clip = lighting.local_shadow_vp[slot] * vec4<f32>(biased, 1.0);
	if (clip.w <= 1.0e-4) {
		return 1.0;
	}
	let ndc = clip.xyz / clip.w;
	let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
	if (any(local_uv < vec2<f32>(0.002)) || any(local_uv > vec2<f32>(0.998)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
		return 1.0;
	}
	let rect = lighting.local_shadow_rect[slot];
	let atlas_uv = rect.xy + local_uv * rect.zw;
	let ref_depth = clamp(ndc.z - lighting.shadow_params.y * 1.5, 0.0, 1.0);
	let radius = lighting.shadow_params.w * (1.0 / 2048.0);
	var vis = 0.0;
	for (var i = 0u; i < 9u; i += 1u) {
		let off = VOGEL_OFFSETS[i] * radius;
		vis += textureSampleCompareLevel(
			local_shadow_atlas,
			shadow_cmp_sampler,
			atlas_uv + off,
			ref_depth,
		);
	}
	return vis * (1.0 / 9.0);
}

fn punctual_attenuation(dist_sq: f32, range: f32) -> f32 {
	let inv_r2 = 1.0 / max(range * range, 1.0e-4);
	let factor = dist_sq * inv_r2;
	let smooth_f = max(1.0 - factor * factor, 0.0);
	return (smooth_f * smooth_f) / max(dist_sq, 0.01);
}

fn evaluate_clustered_lights(
	world_pos: vec3<f32>,
	frag_xy: vec2<f32>,
	view_depth: f32,
	n: vec3<f32>,
	v: vec3<f32>,
	diffuse_color: vec3<f32>,
	specular_color: vec3<f32>,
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
		let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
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
			shadow = sample_local_shadow(world_pos, n, u32(shadow_slot));
		}

		let h = safe_normalize(l + v, n);
		let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
		let v_dot_h = clamp(dot(v, h), 0.0, 1.0);
		let fresnel = specular_color + (1.0 - specular_color) * pow(1.0 - v_dot_h, 5.0);
		let spec = distribution(n_dot_h, alpha) * visibility(n_dot_v, n_dot_l, alpha) * fresnel;
		let radiance = light.color_intensity.rgb * (light.color_intensity.w * atten * shadow);
		total += (diffuse_color * (1.0 - fresnel) / PI + spec) * radiance * n_dot_l;
	}
	return total;
}
";

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GpuPunctualLight {
	pub position_range: [f32; 4],
	pub direction_kind: [f32; 4],
	pub color_intensity: [f32; 4],
	pub extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct LightingHeader {
	pub cascade_vp: [[[f32; 4]; 4]; 4],
	pub cascade_splits: [f32; 4],
	pub shadow_params: [f32; 4],
	pub shadow_extra: [f32; 4],
	pub cluster_params: [f32; 4],
	pub cluster_params2: [f32; 4],
	pub local_shadow_vp: [[[f32; 4]; 4]; MAX_LOCAL_SHADOWS],
	pub local_shadow_rect: [[f32; 4]; MAX_LOCAL_SHADOWS],
}

impl Default for LightingHeader {
	fn default() -> Self {
		let identity = Mat4::IDENTITY.to_cols_array_2d();
		Self {
			cascade_vp: [identity; 4],
			cascade_splits: [15.0, 30.0, 60.0, 120.0],
			shadow_params: [0.0; 4],
			shadow_extra: [4.0, 1.0 / 1024.0, 0.0, 0.0],
			cluster_params: [0.1, 100.0, 1.0, 1.0],
			cluster_params2: [1.0, 0.0, 0.0, 0.0],
			local_shadow_vp: [identity; MAX_LOCAL_SHADOWS],
			local_shadow_rect: [[0.0, 0.0, 0.25, 0.25]; MAX_LOCAL_SHADOWS],
		}
	}
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct CullUniforms {
	view: [[f32; 4]; 4],
	inv_projection: [[f32; 4]; 4],
	params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowPassUniform {
	light_view_projection: [[f32; 4]; 4],
}

/// Result of computing directional Cascaded Shadow Map splits & texel-snapped matrices.
#[derive(Clone, Copy, Debug)]
pub struct CsmCascades {
	/// Light-space view-projection matrix per cascade (`0..4`).
	pub matrices: [Mat4; 4],
	/// View-space far split distance per cascade (`0..4`).
	pub splits: [f32; 4],
	/// Active cascade count (`1..=4`).
	pub count: usize,
}

/// Computes Practical Split Scheme cascade depths and texel-snapped orthographic
/// light-space view-projection matrices for a right-handed `[0, 1]` Z projection.
#[must_use]
pub fn compute_csm_cascades(
	view: Mat4,
	projection: Mat4,
	near: f32,
	far: f32,
	light_toward: Vec3,
	config: &ShadowConfig,
) -> CsmCascades {
	let count = usize::from(config.cascades.clamp(1, 4));
	let near = near.max(0.01);
	let max_dist = config.max_distance.clamp(near * 2.0, far.max(near * 2.0));
	let lambda = config.split_lambda.clamp(0.0, 1.0);
	let res = config.resolution.max(64) as f32;

	let mut splits = [max_dist; 4];

	for (i, split) in splits.iter_mut().take(count).enumerate() {
		let p = (i + 1) as f32 / count as f32;
		let log_split = near * (max_dist / near).powf(p);
		let uniform_split = near + (max_dist - near) * p;
		*split = log_split * lambda + uniform_split * (1.0 - lambda);
	}

	let inv_view = view.inverse();
	let proj_x = projection.x_axis.x.abs().max(1.0e-4);
	let proj_y = projection.y_axis.y.abs().max(1.0e-4);
	let light_dir = (-light_toward).normalize_or(Vec3::NEG_Y);
	let up = if light_dir.y.abs() < 0.98 {
		Vec3::Y
	} else {
		Vec3::Z
	};

	let mut matrices = [Mat4::IDENTITY; 4];
	let mut prev_split = near;

	for i in 0..count {
		let split_far = splits[i];
		let mut corners = [Vec3::ZERO; 8];
		let mut center = Vec3::ZERO;

		for (z_idx, z_dist) in [prev_split, split_far].into_iter().enumerate() {
			let half_w = z_dist / proj_x;
			let half_h = z_dist / proj_y;

			for (c_idx, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
				.into_iter()
				.enumerate()
			{
				let view_pt = Vec3::new(sx * half_w, sy * half_h, -z_dist);
				let world_pt = inv_view.transform_point3(view_pt);
				corners[z_idx * 4 + c_idx] = world_pt;
				center += world_pt;
			}
		}

		center *= 0.125;

		// Bounding sphere radius gives rotationally invariant texel snapping.
		let mut radius = 0.0_f32;

		for c in &corners {
			radius = radius.max(center.distance(*c));
		}

		let radius = (radius * 16.0).ceil() / 16.0;
		let diameter = (radius * 2.0).max(1.0);
		let texel_size = diameter / res;

		let light_view = look_to_rh(center - light_dir * (radius * 4.0), light_dir, up);
		let origin_ls = light_view.transform_point3(center);
		let snapped_x = (origin_ls.x / texel_size).floor() * texel_size;
		let snapped_y = (origin_ls.y / texel_size).floor() * texel_size;
		let dx = snapped_x - origin_ls.x;
		let dy = snapped_y - origin_ls.y;

		let mut min_z = f32::INFINITY;
		let mut max_z = f32::NEG_INFINITY;

		for c in &corners {
			let ls = light_view.transform_point3(*c);
			min_z = min_z.min(ls.z);
			max_z = max_z.max(ls.z);
		}

		// Right-handed view space looks down -Z: near plane is -max_z, far plane is -min_z.
		let caster_pullback = (radius * 3.0).max(20.0);
		let z_near = (-max_z - caster_pullback).max(0.1);

		let z_far = (-min_z + radius).max(z_near + 1.0);

		let ortho = glam::camera::rh::proj::directx::orthographic(
			-radius + dx,
			radius + dx,
			-radius + dy,
			radius + dy,
			z_near,
			z_far,
		);
		matrices[i] = ortho * light_view;
		prev_split = split_far;
	}

	CsmCascades {
		matrices,
		splits,
		count,
	}
}

fn look_to_rh(eye: Vec3, dir: Vec3, up: Vec3) -> Mat4 {
	let f = dir.normalize_or(Vec3::NEG_Z);
	let s = f.cross(up).normalize_or(Vec3::X);
	let u = s.cross(f);
	Mat4::from_cols(
		Vec4::new(s.x, u.x, -f.x, 0.0),
		Vec4::new(s.y, u.y, -f.y, 0.0),
		Vec4::new(s.z, u.z, -f.z, 0.0),
		Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
	)
}

/// Computes a perspective light-space view-projection matrix for a shadow-casting spotlight.
#[must_use]
pub fn compute_spot_shadow_matrix(light: &PunctualLight) -> Mat4 {
	let pos = Vec3::from(light.position);
	let dir = Vec3::from(light.direction).normalize_or(Vec3::NEG_Y);
	let up = if dir.y.abs() < 0.98 { Vec3::Y } else { Vec3::Z };

	let fov = match light.kind {
		PunctualLightKind::Spot { outer_cone, .. } => (outer_cone * 2.0).clamp(0.1, 2.9),
		_ => std::f32::consts::FRAC_PI_2,
	};

	let far = light.range.max(0.2);
	let near = (far * 0.005).clamp(0.05, 0.5);
	let view = look_to_rh(pos, dir, up);
	let proj = glam::camera::rh::proj::directx::perspective(fov, 1.0, near, far);

	proj * view
}

/// Extracts `(near, far)` planes from a right-handed `[0, 1]` projection matrix.
#[must_use]
pub(crate) fn extract_near_far(projection: Mat4) -> (f32, f32) {
	let c = projection.z_axis.z;
	let d = projection.w_axis.z;

	if c.abs() > 1.0e-5 && (c + 1.0).abs() > 1.0e-5 && d.abs() > 1.0e-5 {
		let near = (-d / c).abs().clamp(0.01, 100.0);
		let far = (-d / (c + 1.0)).abs().clamp(near * 2.0, 10_000.0);
		(near, far)
	} else {
		(0.1, 100.0)
	}
}

/// Persistent GPU state for 4-cascade CSM, local spotlight shadow atlas, and
/// 3D Clustered Forward+ light culling.
pub(crate) struct ModernLightingState {
	pub group3_layout: wgpu::BindGroupLayout,
	cull_bgl: wgpu::BindGroupLayout,
	cull_pipeline: wgpu::ComputePipeline,
	shadow_pass_bgl: wgpu::BindGroupLayout,
	shadow_static_pipeline: wgpu::RenderPipeline,
	shadow_skinned_pipeline: wgpu::RenderPipeline,
	cull_uniforms_buf: wgpu::Buffer,
	header_buf: wgpu::Buffer,
	lights_buf: wgpu::Buffer,
	cluster_counts_buf: wgpu::Buffer,
	light_indices_buf: wgpu::Buffer,
	shadow_pass_buf: wgpu::Buffer,
	shadow_pass_stride: u64,
	csm_resolution: u32,
	csm_texture: wgpu::Texture,
	csm_array_view: wgpu::TextureView,
	csm_layer_views: [wgpu::TextureView; 4],
	_local_atlas_texture: wgpu::Texture,
	local_atlas_view: wgpu::TextureView,
	shadow_cmp_sampler: wgpu::Sampler,
	group3_bg: wgpu::BindGroup,
	cull_bg: wgpu::BindGroup,
	packed_lights: Vec<GpuPunctualLight>,
	local_shadow_matrices: Vec<(usize, Mat4)>,
}

impl ModernLightingState {
	/// Builds the Modern Forward+ lighting & shadow pipelines on `gpu`.
	#[must_use]
	#[allow(clippy::too_many_lines)]
	pub fn new(
		gpu: &Gpu,
		morph_layout: &wgpu::BindGroupLayout,
		vertex_layout: wgpu::VertexBufferLayout<'_>,
		skin_layout: wgpu::VertexBufferLayout<'_>,
		instance_layout: wgpu::VertexBufferLayout<'_>,
	) -> Option<Self> {
		let caps = gpu.capabilities();

		if !caps.is_modern() || !caps.supports_compute || !caps.supports_storage_in_fragment {
			return None;
		}

		let device = gpu.device();

		let group3_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d forward+ group3 bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::FRAGMENT, false),
				storage_entry(1, wgpu::ShaderStages::FRAGMENT, true),
				storage_entry(2, wgpu::ShaderStages::FRAGMENT, true),
				storage_entry(3, wgpu::ShaderStages::FRAGMENT, true),
				wgpu::BindGroupLayoutEntry {
					binding: 4,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Depth,
						view_dimension: wgpu::TextureViewDimension::D2Array,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 5,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 6,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Depth,
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
			],
		});

		let cull_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d cluster cull bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::COMPUTE, false),
				storage_entry(1, wgpu::ShaderStages::COMPUTE, true),
				storage_entry(2, wgpu::ShaderStages::COMPUTE, false),
				storage_entry(3, wgpu::ShaderStages::COMPUTE, false),
			],
		});
		let cull_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d clustered compute"),
			source: wgpu::ShaderSource::Wgsl(clustered_shader_source().into()),
		});
		let cull_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d cluster cull layout"),
			bind_group_layouts: &[Some(&cull_bgl)],
			immediate_size: 0,
		});
		let cull_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d cluster cull"),
			layout: Some(&cull_layout),
			module: &cull_shader,
			entry_point: Some("cs_cull_clusters"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});

		let shadow_pass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d csm pass bgl"),
			entries: &[
				uniform_entry(0, wgpu::ShaderStages::VERTEX, true),
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::VERTEX,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: false },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
			],
		});
		let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d csm shader"),
			source: wgpu::ShaderSource::Wgsl(csm_shader_source().into()),
		});
		let shadow_pipeline_layout =
			device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
				label: Some("leptoskit_3d csm pipeline layout"),
				bind_group_layouts: &[Some(&shadow_pass_bgl), Some(morph_layout)],
				immediate_size: 0,
			});

		let depth_stencil = Some(wgpu::DepthStencilState {
			format: DEPTH_FORMAT,
			depth_write_enabled: Some(true),
			depth_compare: Some(wgpu::CompareFunction::LessEqual),
			stencil: wgpu::StencilState::default(),
			bias: wgpu::DepthBiasState {
				constant: 2,
				slope_scale: 2.0,
				clamp: 0.0,
			},
		});
		let shadow_static_pipeline =
			device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
				label: Some("leptoskit_3d csm static"),
				layout: Some(&shadow_pipeline_layout),
				vertex: wgpu::VertexState {
					module: &shadow_shader,
					entry_point: Some("vs_shadow_static"),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					buffers: &[Some(vertex_layout.clone()), Some(instance_layout.clone())],
				},
				primitive: wgpu::PrimitiveState {
					cull_mode: None,
					..wgpu::PrimitiveState::default()
				},
				depth_stencil: depth_stencil.clone(),
				multisample: wgpu::MultisampleState::default(),
				fragment: None,
				multiview_mask: None,
				cache: None,
			});
		let shadow_skinned_pipeline =
			device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
				label: Some("leptoskit_3d csm skinned"),
				layout: Some(&shadow_pipeline_layout),
				vertex: wgpu::VertexState {
					module: &shadow_shader,
					entry_point: Some("vs_shadow_skinned"),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					buffers: &[
						Some(vertex_layout),
						Some(instance_layout),
						Some(skin_layout),
					],
				},
				primitive: wgpu::PrimitiveState {
					cull_mode: None,
					..wgpu::PrimitiveState::default()
				},
				depth_stencil,
				multisample: wgpu::MultisampleState::default(),
				fragment: None,
				multiview_mask: None,
				cache: None,
			});

		let align = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(256));
		let shadow_pass_stride = (size_of::<ShadowPassUniform>() as u64).next_multiple_of(align);
		let shadow_pass_slots = (4 + MAX_LOCAL_SHADOWS) as u64;

		let cull_uniforms_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cull uniforms"),
			size: size_of::<CullUniforms>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let header_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d lighting header"),
			size: size_of::<LightingHeader>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d punctual lights"),
			size: (MAX_PUNCTUAL_LIGHTS * size_of::<GpuPunctualLight>()) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let cluster_counts_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cluster counts"),
			size: (CLUSTER_COUNT * 4) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let light_indices_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d cluster light indices"),
			size: (CLUSTER_COUNT * MAX_LIGHTS_PER_CLUSTER * 4) as u64,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let shadow_pass_buf = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d shadow pass uniforms"),
			size: shadow_pass_stride * shadow_pass_slots,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});

		let csm_resolution = 1024;
		let (csm_texture, csm_array_view, csm_layer_views) =
			create_csm_texture(device, csm_resolution);
		let local_atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d local shadow atlas"),
			size: wgpu::Extent3d {
				width: LOCAL_SHADOW_ATLAS_SIZE,
				height: LOCAL_SHADOW_ATLAS_SIZE,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: DEPTH_FORMAT,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
			view_formats: &[],
		});
		let local_atlas_view =
			local_atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());

		let shadow_cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			label: Some("leptoskit_3d shadow cmp sampler"),
			address_mode_u: wgpu::AddressMode::ClampToEdge,
			address_mode_v: wgpu::AddressMode::ClampToEdge,
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			compare: Some(wgpu::CompareFunction::LessEqual),
			..wgpu::SamplerDescriptor::default()
		});

		let group3_bg = create_group3_bg(
			device,
			&group3_layout,
			&header_buf,
			&lights_buf,
			&cluster_counts_buf,
			&light_indices_buf,
			&csm_array_view,
			&shadow_cmp_sampler,
			&local_atlas_view,
		);
		let cull_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d cluster cull bg"),
			layout: &cull_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: cull_uniforms_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: lights_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 2,
					resource: cluster_counts_buf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 3,
					resource: light_indices_buf.as_entire_binding(),
				},
			],
		});

		Some(Self {
			group3_layout,
			cull_bgl,
			cull_pipeline,
			shadow_pass_bgl,
			shadow_static_pipeline,
			shadow_skinned_pipeline,
			cull_uniforms_buf,
			header_buf,
			lights_buf,
			cluster_counts_buf,
			light_indices_buf,
			shadow_pass_buf,
			shadow_pass_stride,
			csm_resolution,
			csm_texture,
			csm_array_view,
			csm_layer_views,
			_local_atlas_texture: local_atlas_texture,
			local_atlas_view,
			shadow_cmp_sampler,
			group3_bg,
			cull_bg,
			packed_lights: Vec::new(),
			local_shadow_matrices: Vec::new(),
		})
	}

	/// Resizes the CSM texture array if `config.resolution` changed.
	fn ensure_csm_resolution(&mut self, device: &wgpu::Device, resolution: u32) {
		if resolution == self.csm_resolution {
			return;
		}

		let (tex, array_view, layer_views) = create_csm_texture(device, resolution);
		self.csm_resolution = resolution;
		self.csm_texture = tex;
		self.csm_array_view = array_view;
		self.csm_layer_views = layer_views;
		self.group3_bg = create_group3_bg(
			device,
			&self.group3_layout,
			&self.header_buf,
			&self.lights_buf,
			&self.cluster_counts_buf,
			&self.light_indices_buf,
			&self.csm_array_view,
			&self.shadow_cmp_sampler,
			&self.local_atlas_view,
		);
	}

	/// Updates lighting uniforms, dispatches 3D Clustered Forward+ light culling,
	/// and records CSM + local spotlight shadow passes.
	#[allow(clippy::too_many_arguments)]
	pub fn prepare_and_record<'a>(
		&'a mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		view: Mat4,
		projection: Mat4,
		viewport: [f32; 4],
		light_toward: Vec3,
		punctual_lights: &[PunctualLight],
		shadow_config: &ShadowConfig,
		data_view: &wgpu::TextureView,
		draw_casters: impl FnMut(
			&mut wgpu::RenderPass<'_>,
			&wgpu::RenderPipeline,
			&wgpu::RenderPipeline,
		),
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) -> &'a wgpu::BindGroup {
		let device = gpu.device();
		let queue = gpu.queue();

		if shadow_config.enabled {
			self.ensure_csm_resolution(device, shadow_config.resolution);
		}

		let (near, far) = extract_near_far(projection);
		let cascades =
			compute_csm_cascades(view, projection, near, far, light_toward, shadow_config);
		let header = self.pack_lights_and_header(
			&cascades,
			near,
			far,
			viewport,
			punctual_lights,
			shadow_config,
		);

		queue.write_buffer(&self.header_buf, 0, bytemuck::bytes_of(&header));

		if !self.packed_lights.is_empty() {
			queue.write_buffer(
				&self.lights_buf,
				0,
				bytemuck::cast_slice(&self.packed_lights),
			);
			let cull_uniforms = CullUniforms {
				view: view.to_cols_array_2d(),
				inv_projection: projection.inverse().to_cols_array_2d(),
				params: [near, far, self.packed_lights.len() as f32, 0.0],
			};
			queue.write_buffer(
				&self.cull_uniforms_buf,
				0,
				bytemuck::bytes_of(&cull_uniforms),
			);
			let ts = profiler
				.as_deref_mut()
				.and_then(|p| p.compute_pass_timestamps("clustered_light_cull"));
			let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
				label: Some("leptoskit_3d clustered light cull"),
				timestamp_writes: ts,
			});
			cpass.set_pipeline(&self.cull_pipeline);
			cpass.set_bind_group(0, &self.cull_bg, &[]);
			cpass.dispatch_workgroups(
				CLUSTER_X.div_ceil(4),
				CLUSTER_Y.div_ceil(4),
				CLUSTER_Z.div_ceil(4),
			);
		}

		if shadow_config.enabled {
			self.record_shadow_passes(
				device,
				queue,
				encoder,
				&cascades,
				data_view,
				draw_casters,
				profiler,
			);
		}

		let _ = &self.csm_texture;
		let _ = &self.cull_bgl;
		&self.group3_bg
	}

	fn pack_lights_and_header(
		&mut self,
		cascades: &CsmCascades,
		near: f32,
		far: f32,
		viewport: [f32; 4],
		punctual_lights: &[PunctualLight],
		shadow_config: &ShadowConfig,
	) -> LightingHeader {
		self.packed_lights.clear();
		self.local_shadow_matrices.clear();
		let mut header = LightingHeader::default();

		for (dst, mat) in header.cascade_vp.iter_mut().zip(&cascades.matrices) {
			*dst = mat.to_cols_array_2d();
		}

		header.cascade_splits = cascades.splits;
		header.shadow_params = [
			if shadow_config.enabled { 1.0 } else { 0.0 },
			shadow_config.depth_bias,
			shadow_config.normal_bias,
			shadow_config.pcf_radius,
		];

		for light in punctual_lights.iter().take(MAX_PUNCTUAL_LIGHTS) {
			let shadow_slot = if shadow_config.enabled
				&& light.casts_shadow
				&& matches!(light.kind, PunctualLightKind::Spot { .. })
				&& self.local_shadow_matrices.len() < MAX_LOCAL_SHADOWS
			{
				let slot = self.local_shadow_matrices.len();
				let vp = compute_spot_shadow_matrix(light);
				header.local_shadow_vp[slot] = vp.to_cols_array_2d();
				let tx = (slot % 4) as f32 * 0.25;
				let ty = (slot / 4) as f32 * 0.25;
				header.local_shadow_rect[slot] = [tx, ty, 0.25, 0.25];

				self.local_shadow_matrices.push((slot, vp));
				slot as f32
			} else {
				-1.0
			};

			let (kind_id, extra0, extra1) = match light.kind {
				PunctualLightKind::Point => (0.0, 0.0, 0.0),
				PunctualLightKind::Spot {
					inner_cone,
					outer_cone,
				} => (1.0, inner_cone.cos(), outer_cone.cos()),
				PunctualLightKind::AreaRect { width, height } => (2.0, width * 0.5, height * 0.5),
			};

			let dir = Vec3::from(light.direction).normalize_or(Vec3::NEG_Y);
			self.packed_lights.push(GpuPunctualLight {
				position_range: [
					light.position[0],
					light.position[1],
					light.position[2],
					light.range,
				],
				direction_kind: [dir.x, dir.y, dir.z, kind_id],
				color_intensity: [
					light.color[0],
					light.color[1],
					light.color[2],
					light.intensity,
				],
				extra: [extra0, extra1, shadow_slot, 0.0],
			});
		}

		header.shadow_extra = [
			cascades.count as f32,
			1.0 / self.csm_resolution as f32,
			shadow_config.pcss_light_size,
			self.packed_lights.len() as f32,
		];
		header.cluster_params = [
			near,
			far,
			1.0 / (far / near).ln().max(1.0e-4),
			viewport[2].max(1.0),
		];
		header.cluster_params2 = [
			viewport[3].max(1.0),
			self.local_shadow_matrices.len() as f32,
			viewport[0],
			viewport[1],
		];
		header
	}

	#[allow(clippy::too_many_arguments)]
	fn record_shadow_passes(
		&self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		encoder: &mut wgpu::CommandEncoder,
		cascades: &CsmCascades,
		data_view: &wgpu::TextureView,
		mut draw_casters: impl FnMut(
			&mut wgpu::RenderPass<'_>,
			&wgpu::RenderPipeline,
			&wgpu::RenderPipeline,
		),
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		let stride = self.shadow_pass_stride as usize;
		let total_passes = cascades.count + self.local_shadow_matrices.len();
		let mut staging = vec![0_u8; total_passes * stride];

		for (i, mat) in cascades.matrices.iter().take(cascades.count).enumerate() {
			let u = ShadowPassUniform {
				light_view_projection: mat.to_cols_array_2d(),
			};
			let bytes = bytemuck::bytes_of(&u);
			staging[i * stride..i * stride + bytes.len()].copy_from_slice(bytes);
		}

		for (idx, (_, vp)) in self.local_shadow_matrices.iter().enumerate() {
			let u = ShadowPassUniform {
				light_view_projection: vp.to_cols_array_2d(),
			};
			let bytes = bytemuck::bytes_of(&u);
			let off = (cascades.count + idx) * stride;
			staging[off..off + bytes.len()].copy_from_slice(bytes);
		}

		queue.write_buffer(&self.shadow_pass_buf, 0, &staging);

		let shadow_pass_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d shadow pass bg"),
			layout: &self.shadow_pass_bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
						buffer: &self.shadow_pass_buf,
						offset: 0,
						size: std::num::NonZeroU64::new(size_of::<ShadowPassUniform>() as u64),
					}),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: wgpu::BindingResource::TextureView(data_view),
				},
			],
		});

		for (i, layer_view) in self.csm_layer_views.iter().take(cascades.count).enumerate() {
			let offset = (i as u32) * (self.shadow_pass_stride as u32);
			let ts = profiler
				.as_deref_mut()
				.and_then(|p| p.render_pass_timestamps(format!("csm_cascade_{i}")));
			let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
				label: Some("leptoskit_3d csm cascade"),
				color_attachments: &[],
				depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
					view: layer_view,
					depth_ops: Some(wgpu::Operations {
						load: wgpu::LoadOp::Clear(1.0),
						store: wgpu::StoreOp::Store,
					}),
					stencil_ops: None,
				}),
				timestamp_writes: ts,
				occlusion_query_set: None,
				multiview_mask: None,
			});
			pass.set_bind_group(0, &shadow_pass_bg, &[offset]);
			draw_casters(
				&mut pass,
				&self.shadow_static_pipeline,
				&self.shadow_skinned_pipeline,
			);
		}

		if !self.local_shadow_matrices.is_empty() {
			let ts = profiler.and_then(|p| p.render_pass_timestamps("local_shadow_atlas"));
			let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
				label: Some("leptoskit_3d local shadow atlas"),
				color_attachments: &[],
				depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
					view: &self.local_atlas_view,
					depth_ops: Some(wgpu::Operations {
						load: wgpu::LoadOp::Clear(1.0),
						store: wgpu::StoreOp::Store,
					}),
					stencil_ops: None,
				}),
				timestamp_writes: ts,
				occlusion_query_set: None,
				multiview_mask: None,
			});
			let tile = LOCAL_SHADOW_TILE_SIZE as f32;

			for (idx, &(slot, _)) in self.local_shadow_matrices.iter().enumerate() {
				let tx = (slot % 4) as f32 * tile;
				let ty = (slot / 4) as f32 * tile;
				let offset = ((cascades.count + idx) as u32) * (self.shadow_pass_stride as u32);

				pass.set_viewport(tx, ty, tile, tile, 0.0, 1.0);
				pass.set_scissor_rect(
					tx as u32,
					ty as u32,
					LOCAL_SHADOW_TILE_SIZE,
					LOCAL_SHADOW_TILE_SIZE,
				);
				pass.set_bind_group(0, &shadow_pass_bg, &[offset]);
				draw_casters(
					&mut pass,
					&self.shadow_static_pipeline,
					&self.shadow_skinned_pipeline,
				);
			}
		}
	}
}

fn create_csm_texture(
	device: &wgpu::Device,
	resolution: u32,
) -> (wgpu::Texture, wgpu::TextureView, [wgpu::TextureView; 4]) {
	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("leptoskit_3d csm array"),
		size: wgpu::Extent3d {
			width: resolution,
			height: resolution,
			depth_or_array_layers: 4,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: DEPTH_FORMAT,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
		view_formats: &[],
	});
	let array_view = texture.create_view(&wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::D2Array),
		base_array_layer: 0,
		array_layer_count: Some(4),
		..wgpu::TextureViewDescriptor::default()
	});
	let layer_views = std::array::from_fn(|layer| {
		texture.create_view(&wgpu::TextureViewDescriptor {
			dimension: Some(wgpu::TextureViewDimension::D2),
			base_array_layer: layer as u32,
			array_layer_count: Some(1),
			..wgpu::TextureViewDescriptor::default()
		})
	});
	(texture, array_view, layer_views)
}

#[allow(clippy::too_many_arguments)]
fn create_group3_bg(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	header_buf: &wgpu::Buffer,
	lights_buf: &wgpu::Buffer,
	cluster_counts_buf: &wgpu::Buffer,
	light_indices_buf: &wgpu::Buffer,
	csm_array_view: &wgpu::TextureView,
	shadow_cmp_sampler: &wgpu::Sampler,
	local_atlas_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
	device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: Some("leptoskit_3d forward+ group3 bg"),
		layout,
		entries: &[
			wgpu::BindGroupEntry {
				binding: 0,
				resource: header_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 1,
				resource: lights_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 2,
				resource: cluster_counts_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 3,
				resource: light_indices_buf.as_entire_binding(),
			},
			wgpu::BindGroupEntry {
				binding: 4,
				resource: wgpu::BindingResource::TextureView(csm_array_view),
			},
			wgpu::BindGroupEntry {
				binding: 5,
				resource: wgpu::BindingResource::Sampler(shadow_cmp_sampler),
			},
			wgpu::BindGroupEntry {
				binding: 6,
				resource: wgpu::BindingResource::TextureView(local_atlas_view),
			},
		],
	})
}

fn uniform_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	has_dynamic_offset: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Uniform,
			has_dynamic_offset,
			min_binding_size: None,
		},
		count: None,
	}
}

fn storage_entry(
	binding: u32,
	visibility: wgpu::ShaderStages,
	read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
	wgpu::BindGroupLayoutEntry {
		binding,
		visibility,
		ty: wgpu::BindingType::Buffer {
			ty: wgpu::BufferBindingType::Storage { read_only },
			has_dynamic_offset: false,
			min_binding_size: None,
		},
		count: None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn csm_practical_splits_are_strictly_increasing_and_contain_frustum() {
		let eye = Vec3::new(0.0, 2.0, 6.0);
		let view = look_to_rh(eye, -eye, Vec3::Y);
		let proj = glam::camera::rh::proj::directx::perspective(0.9, 16.0 / 9.0, 0.1, 100.0);
		let cfg = ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution: 1024,
			max_distance: 80.0,
			..ShadowConfig::default()
		};
		let csm = compute_csm_cascades(
			view,
			proj,
			0.1,
			100.0,
			Vec3::new(0.4, 1.0, 0.6).normalize(),
			&cfg,
		);
		assert_eq!(csm.count, 4);
		assert!(csm.splits[0] > 0.1);
		assert!(csm.splits[1] > csm.splits[0]);

		assert!(csm.splits[2] > csm.splits[1]);
		assert!((csm.splits[3] - 80.0).abs() < 1.0e-3);

		// A point at the world origin (distance ~6.3m from camera) must project inside cascade 0 or 1.
		let clip = csm.matrices[1] * Vec4::new(0.0, 0.0, 0.0, 1.0);
		let ndc = clip.truncate() / clip.w;
		assert!(
			ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0,
			"origin ndc = {ndc}"
		);
		assert!((0.0..=1.0).contains(&ndc.z), "origin z = {}", ndc.z);
	}
}
