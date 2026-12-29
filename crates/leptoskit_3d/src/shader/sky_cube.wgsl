// Fills a scene's environment map from its sky: `cs_fill` draws the sky into
// the sharpest level of a cube, `cs_halve` averages that into smaller ones, and
// `cs_blur` blurs it as rougher and rougher surfaces reflect it.

const PI: f32 = 3.14159265;
const SAMPLES: u32 = 64u;
// The roughest level, `environment::MIPS` less one.
const LAST_LEVEL: f32 = 5.0;

@group(0) @binding(0) var<uniform> sky: Sky;
@group(0) @binding(1) var cloud_map: texture_2d<f32>;
@group(0) @binding(2) var source: texture_cube<f32>;
@group(0) @binding(3) var linear: sampler;
@group(0) @binding(4) var level: texture_storage_2d_array<rgba16float, write>;

// The direction through a texel of the level being written: faces are +x, -x,
// +y, -y, +z, -z. `offset` moves it, in texels.
fn texel_direction(texel: vec3<u32>, offset: vec2<f32>) -> vec3<f32> {
	let at = (vec2<f32>(texel.xy) + 0.5 + offset) / vec2<f32>(textureDimensions(level)) * 2.0 - 1.0;
	switch texel.z {
		case 0u: { return normalize(vec3<f32>(1.0, -at.y, -at.x)); }
		case 1u: { return normalize(vec3<f32>(-1.0, -at.y, at.x)); }
		case 2u: { return normalize(vec3<f32>(at.x, 1.0, at.y)); }
		case 3u: { return normalize(vec3<f32>(at.x, -1.0, -at.y)); }
		case 4u: { return normalize(vec3<f32>(at.x, -at.y, 1.0)); }
		default: { return normalize(vec3<f32>(-at.x, -at.y, -1.0)); }
	}
}

fn inside(texel: vec3<u32>) -> bool {
	return all(texel.xy < textureDimensions(level));
}

fn sky_or_ground(direction: vec3<f32>) -> vec3<f32> {
	if (direction.y < 0.0) {
		return sky.ground.rgb;
	}
	let texel = textureSampleLevel(cloud_map, linear, cloud_map_uv(direction), 0.0).r;
	return sky_color(sky, direction, cloud_cover(cloud_map_noise(texel)));
}

@compute @workgroup_size(8, 8, 1)
fn cs_fill(@builtin(global_invocation_id) texel: vec3<u32>) {
	if (!inside(texel)) {
		return;
	}
	// The cloud map is finer than the cube, so look in four places.
	let color = sky_or_ground(texel_direction(texel, vec2<f32>(-0.25, -0.25)))
		+ sky_or_ground(texel_direction(texel, vec2<f32>(0.25, -0.25)))
		+ sky_or_ground(texel_direction(texel, vec2<f32>(-0.25, 0.25)))
		+ sky_or_ground(texel_direction(texel, vec2<f32>(0.25, 0.25)));
	textureStore(level, texel.xy, texel.z, vec4<f32>(color * 0.25, 1.0));
}

// `source` is the level above alone, and its four texels meet here.
@compute @workgroup_size(8, 8, 1)
fn cs_halve(@builtin(global_invocation_id) texel: vec3<u32>) {
	if (!inside(texel)) {
		return;
	}
	let color = textureSampleLevel(source, linear, texel_direction(texel, vec2<f32>(0.0)), 0.0).rgb;
	textureStore(level, texel.xy, texel.z, vec4<f32>(color, 1.0));
}

// The sky through a GGX lobe, seen straight on, as the split-sum approximation
// takes it. Each sample reads the level whose texels are as wide as the space
// between samples, so that the glow cannot fall between them.
@compute @workgroup_size(8, 8, 1)
fn cs_blur(@builtin(global_invocation_id) texel: vec3<u32>) {
	if (!inside(texel)) {
		return;
	}
	let normal = texel_direction(texel, vec2<f32>(0.0));
	let sharpest = f32(textureDimensions(source).x);
	let step = log2(sharpest / f32(textureDimensions(level).x));
	if (step < 0.5) {
		textureStore(level, texel.xy, texel.z, vec4<f32>(textureSampleLevel(source, linear, normal, 0.0).rgb, 1.0));
		return;
	}
	let roughness = step / LAST_LEVEL;
	let a2 = roughness * roughness * roughness * roughness;
	let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(normal.y) < 0.999);
	let tangent = normalize(cross(up, normal));
	let bitangent = cross(normal, tangent);
	let texel_angle = 4.0 * PI / (6.0 * sharpest * sharpest);
	var sum = vec3<f32>(0.0);
	var weight = 0.0;
	for (var index = 0u; index < SAMPLES; index += 1u) {
		let spin = 2.0 * PI * (f32(index) + 0.5) / f32(SAMPLES);
		let height = f32(reverseBits(index)) * 2.3283064e-10;
		let cos2 = (1.0 - height) / (1.0 + (a2 - 1.0) * height);
		let cos_half = sqrt(cos2);
		let sin_half = sqrt(max(1.0 - cos2, 0.0));
		let half_way = tangent * (sin_half * cos(spin)) + bitangent * (sin_half * sin(spin)) + normal * cos_half;
		let light = 2.0 * cos_half * half_way - normal;
		let n_dot_l = dot(normal, light);
		if (n_dot_l > 0.0) {
			let spread = cos2 * (a2 - 1.0) + 1.0;
			let density = a2 / (4.0 * PI * spread * spread);
			let lod = 0.5 * log2(1.0 / (f32(SAMPLES) * density * texel_angle));
			sum += textureSampleLevel(source, linear, light, max(lod, 0.0)).rgb * n_dot_l;
			weight += n_dot_l;
		}
	}
	textureStore(level, texel.xy, texel.z, vec4<f32>(sum / max(weight, 1.0e-4), 1.0));
}
