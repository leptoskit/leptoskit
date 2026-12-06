// GPU compute IBL baker: projects an equirectangular HDR environment image
// into a GGX importance-sampled prefiltered specular cubemap (6-layer 2D array
// storage texture, mip by mip).

const PI: f32 = 3.14159265359;
const TWO_PI: f32 = 6.28318530718;

struct BakeParams {
	// x: target face width in texels; y: sample count; z: roughness; w: mip_level.
	params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> bake: BakeParams;
@group(0) @binding(1) var equirect: texture_2d<f32>;
@group(0) @binding(2) var equirect_sampler: sampler;
@group(0) @binding(3) var out_cube: texture_storage_2d_array<rgba16float, write>;

fn face_direction(face: u32, x: u32, y: u32, size: f32) -> vec3<f32> {
	let across = (f32(x) + 0.5) / size * 2.0 - 1.0;
	let down = (f32(y) + 0.5) / size * 2.0 - 1.0;
	var dir: vec3<f32>;
	switch face {
		case 0u: { dir = vec3<f32>(1.0, -down, -across); }
		case 1u: { dir = vec3<f32>(-1.0, -down, across); }
		case 2u: { dir = vec3<f32>(across, 1.0, down); }
		case 3u: { dir = vec3<f32>(across, -1.0, -down); }
		case 4u: { dir = vec3<f32>(across, -down, 1.0); }
		default: { dir = vec3<f32>(-across, -down, -1.0); }
	}
	return normalize(dir);
}

fn sample_equirect(dir: vec3<f32>) -> vec3<f32> {
	let u = fract(atan2(dir.z, dir.x) / TWO_PI + 0.5);
	let v = acos(clamp(dir.y, -1.0, 1.0)) / PI;
	return textureSampleLevel(equirect, equirect_sampler, vec2<f32>(u, v), 0.0).rgb;
}

fn radical_inverse_vdc(bits_in: u32) -> f32 {
	var bits = bits_in;
	bits = (bits << 16u) | (bits >> 16u);
	bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
	bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
	bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
	bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
	return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, n: u32) -> vec2<f32> {
	return vec2<f32>(f32(i) / f32(n), radical_inverse_vdc(i));
}

@compute @workgroup_size(8, 8, 1)
fn cs_prefilter_cubemap(@builtin(global_invocation_id) gid: vec3<u32>) {
	let size_u = u32(bake.params.x);
	if (gid.x >= size_u || gid.y >= size_u || gid.z >= 6u) {
		return;
	}
	let normal = face_direction(gid.z, gid.x, gid.y, bake.params.x);
	let roughness = bake.params.z;

	if (roughness <= 0.001) {
		let color = min(sample_equirect(normal), vec3<f32>(65000.0));
		textureStore(out_cube, vec2<u32>(gid.x, gid.y), gid.z, vec4<f32>(color, 1.0));
		return;
	}

	let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(normal.y) < 0.999);
	let tangent = normalize(cross(up, normal));
	let bitangent = cross(normal, tangent);
	let alpha = roughness * roughness;
	let a2 = alpha * alpha;
	let sample_count = max(u32(bake.params.y), 1u);

	var total_color = vec3<f32>(0.0);
	var total_weight = 0.0;

	for (var i = 0u; i < sample_count; i += 1u) {
		let xi = hammersley(i, sample_count);
		let phi = TWO_PI * xi.x;
		let cos_theta = sqrt((1.0 - xi.y) / max(1.0 + (a2 - 1.0) * xi.y, 1.0e-5));
		let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
		let half_vec = tangent * (sin_theta * cos(phi))
			+ bitangent * (sin_theta * sin(phi))
			+ normal * cos_theta;
		let light = normalize(2.0 * dot(normal, half_vec) * half_vec - normal);
		let n_dot_l = dot(normal, light);
		if (n_dot_l > 0.0) {
			total_color += min(sample_equirect(light), vec3<f32>(65000.0)) * n_dot_l;
			total_weight += n_dot_l;
		}
	}

	let out_rgb = select(sample_equirect(normal), total_color / total_weight, total_weight > 0.0);
	textureStore(out_cube, vec2<u32>(gid.x, gid.y), gid.z, vec4<f32>(out_rgb, 1.0));
}
