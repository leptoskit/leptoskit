// The sky drawn behind a scene: one triangle over the whole view, after the
// opaque meshes, so that it costs nothing where they hide it. The pass puts it
// at the far end of the depth range.

@group(1) @binding(0) var cloud_map: texture_2d<f32>;

// The sine under the horizon, about 3 degrees, at which the clouds have faded
// into the colour of the haze.
const CLOUDS_END: f32 = 0.05;
// As bright as the sun is drawn. It is far brighter, and a half float ends at
// twice this.
const SUN_LIMIT: f32 = 32000.0;

struct SkyVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) ray: vec3<f32>,
}

fn sky_vertex(index: u32) -> SkyVaryings {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	var out: SkyVaryings;
	out.clip = vec4<f32>(corner, 0.0, 1.0);
	out.ray = globals.sky_rays[0].xyz * corner.x + globals.sky_rays[1].xyz * corner.y + globals.sky_rays[2].xyz;
	return out;
}

fn sky_fragment(in: SkyVaryings) -> vec4<f32> {
	let sky = globals.sky;
	let direction = normalize(in.ray);
	let texel = textureSampleLevel(cloud_map, environment_sampler, cloud_map_uv(direction), 0.0).r;
	let faded = clamp(-direction.y / CLOUDS_END, 0.0, 1.0);
	let cover = mix(cloud_cover(cloud_map_noise(texel)), sky.cloud.w, faded);
	var color = sky_color(sky, direction, cover) + sun_disc(direction);

	if (globals.params.y >= -0.5) {
		color = tonemap(color * globals.params.x);
	}
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// The sun itself: its light over the patch of sky it fills. The environment
// map leaves it out, because it already lights the scene directly.
fn sun_disc(direction: vec3<f32>) -> vec3<f32> {
	let radius = globals.air.x;
	let apart = distance(direction, globals.sky.toward_sun.xyz);
	// How much of the pixel the disc fills. A wider edge would show as a bigger
	// sun, because a hundredth of its light is still white.
	let inside = clamp((radius - apart) / max(fwidth(apart), 1.0e-6) + 0.5, 0.0, 1.0);
	let light = globals.light_color.rgb * globals.light_direction.w / (PI * radius * radius);
	let brightest = max(light.r, max(light.g, light.b));
	return light * (inside * SUN_LIMIT / max(brightest, SUN_LIMIT));
}
