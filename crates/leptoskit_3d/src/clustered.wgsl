// 3D Clustered Forward+ GPU light culling compute shader.
// Divides the view frustum into 16 x 9 x 24 = 3,456 exponential-Z clusters and
// tests up to 1,024 punctual lights (Point, Spot, AreaRect) against each
// cluster's view-space AABB with zero cross-workgroup atomic contention.

const CLUSTER_X: u32 = 16u;
const CLUSTER_Y: u32 = 9u;
const CLUSTER_Z: u32 = 24u;
const MAX_LIGHTS_PER_CLUSTER: u32 = 64u;

struct CullUniforms {
	view: mat4x4<f32>,
	inv_projection: mat4x4<f32>,
	// x: near; y: far; z: light_count (as f32); w: unused.
	params: vec4<f32>,
}

struct GpuPunctualLight {
	// xyz: world position; w: range.
	position_range: vec4<f32>,
	// xyz: world direction (unit); w: kind (0 = point, 1 = spot, 2 = area_rect).
	direction_kind: vec4<f32>,
	// rgb: linear color; w: intensity.
	color_intensity: vec4<f32>,
	// Spot: (cos_inner, cos_outer, shadow_slot_f32, 0).
	// AreaRect: (half_width, half_height, shadow_slot_f32, 0).
	// Point: (0, 0, shadow_slot_f32, 0).
	extra: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cull: CullUniforms;
@group(0) @binding(1) var<storage, read> lights: array<GpuPunctualLight>;
@group(0) @binding(2) var<storage, read_write> cluster_counts: array<u32>;
@group(0) @binding(3) var<storage, read_write> light_indices: array<u32>;

fn ndc_to_view_ray(ndc_xy: vec2<f32>) -> vec3<f32> {
	let p = cull.inv_projection * vec4<f32>(ndc_xy, 1.0, 1.0);
	let v = p.xyz / max(abs(p.w), 1.0e-6) * sign(p.w);
	return v;
}

fn intersect_z_plane(ray: vec3<f32>, z_plane: f32) -> vec3<f32> {
	// Right-handed view space looks down -Z, so z_plane is negative.
	let t = z_plane / select(ray.z, -1.0e-5, abs(ray.z) < 1.0e-5);
	return ray * t;
}

fn sphere_intersects_aabb(center: vec3<f32>, radius: f32, bmin: vec3<f32>, bmax: vec3<f32>) -> bool {
	let closest = clamp(center, bmin, bmax);
	let diff = center - closest;
	return dot(diff, diff) <= radius * radius;
}

@compute @workgroup_size(4, 4, 4)
fn cs_cull_clusters(@builtin(global_invocation_id) gid: vec3<u32>) {
	if (gid.x >= CLUSTER_X || gid.y >= CLUSTER_Y || gid.z >= CLUSTER_Z) {
		return;
	}

	let near_z = max(cull.params.x, 1.0e-4);
	let far_z = max(cull.params.y, near_z * 2.0);
	let light_count = u32(cull.params.z + 0.5);

	// Screen-space UV in [0, 1] (top-left origin -> NDC y flipped).
	let u0 = f32(gid.x) / f32(CLUSTER_X);
	let u1 = f32(gid.x + 1u) / f32(CLUSTER_X);
	let v0 = f32(gid.y) / f32(CLUSTER_Y);
	let v1 = f32(gid.y + 1u) / f32(CLUSTER_Y);

	let ndc_min_x = u0 * 2.0 - 1.0;
	let ndc_max_x = u1 * 2.0 - 1.0;
	let ndc_max_y = 1.0 - v0 * 2.0;
	let ndc_min_y = 1.0 - v1 * 2.0;

	let z_near_slice = -near_z * pow(far_z / near_z, f32(gid.z) / f32(CLUSTER_Z));
	let z_far_slice = -near_z * pow(far_z / near_z, f32(gid.z + 1u) / f32(CLUSTER_Z));

	let r00 = ndc_to_view_ray(vec2<f32>(ndc_min_x, ndc_min_y));
	let r10 = ndc_to_view_ray(vec2<f32>(ndc_max_x, ndc_min_y));
	let r01 = ndc_to_view_ray(vec2<f32>(ndc_min_x, ndc_max_y));
	let r11 = ndc_to_view_ray(vec2<f32>(ndc_max_x, ndc_max_y));

	let p00n = intersect_z_plane(r00, z_near_slice);
	let p10n = intersect_z_plane(r10, z_near_slice);
	let p01n = intersect_z_plane(r01, z_near_slice);
	let p11n = intersect_z_plane(r11, z_near_slice);
	let p00f = intersect_z_plane(r00, z_far_slice);
	let p10f = intersect_z_plane(r10, z_far_slice);
	let p01f = intersect_z_plane(r01, z_far_slice);
	let p11f = intersect_z_plane(r11, z_far_slice);

	let bmin = min(
		min(min(p00n, p10n), min(p01n, p11n)),
		min(min(p00f, p10f), min(p01f, p11f)),
	);
	let bmax = max(
		max(max(p00n, p10n), max(p01n, p11n)),
		max(max(p00f, p10f), max(p01f, p11f)),
	);

	let cluster_idx = gid.z * (CLUSTER_X * CLUSTER_Y) + gid.y * CLUSTER_X + gid.x;
	let base_offset = cluster_idx * MAX_LIGHTS_PER_CLUSTER;
	var count = 0u;

	for (var i = 0u; i < light_count; i += 1u) {
		let light = lights[i];
		let pos_view = (cull.view * vec4<f32>(light.position_range.xyz, 1.0)).xyz;
		let range = light.position_range.w;
		if (sphere_intersects_aabb(pos_view, range, bmin, bmax)) {
			if (count < MAX_LIGHTS_PER_CLUSTER) {
				light_indices[base_offset + count] = i;
				count += 1u;
			}
		}
	}

	cluster_counts[cluster_idx] = count;
}
