// The sky as a function of direction: its colours, its clouds' cover, and the
// glow around the sun. `sky.rs` has the same functions in Rust, and says where
// they come from.

// `SkyUniform` in sky.rs, field for field. All colours are linear.
struct Sky {
	// rgb: straight up; w: the sine of the height at which the horizon's colour
	// has become this one.
	zenith: vec4<f32>,
	// rgb: along the horizon; w: how many times more the zenith counts where the
	// two blend.
	horizon: vec4<f32>,
	// rgb: a cloud's; w: how much of the sky near the horizon clouds cover.
	cloud: vec4<f32>,
	// rgb: what the air adds next to the sun; w: how much the brighter of two
	// colours is held back where they blend.
	glow: vec4<f32>,
	// xyz: towards the sun, unit length; w: one over `zenith.w`.
	toward_sun: vec4<f32>,
	// The light the ground sends up.
	ground: vec4<f32>,
}

// How far each ring of the glow reaches from the sun, as a distance between
// unit vectors, and how bright it is in the middle.
const GLOW_REACH: vec3<f32> = vec3<f32>(0.45, 0.21, 0.081);
const GLOW_STRENGTH: vec3<f32> = vec3<f32>(0.39, 1.02, 3.27);

// The noise a cloud starts at, the noise where it is thickest, and how much of
// the sky it hides there.
const CLOUD_FROM: f32 = 0.50;
const CLOUD_TO: f32 = 0.64;
const CLOUD_MOST: f32 = 0.85;

// The noise that the cloud map's 0 and 1 stand for. It ends a little past the
// clouds' own range, so that their edges stay sharp between two texels.
const CLOUD_MAP_LOW: f32 = 0.46;
const CLOUD_MAP_HIGH: f32 = 0.68;

fn sky_glow(sky: Sky, direction: vec3<f32>) -> vec3<f32> {
	let near = 1.0 - clamp(distance(direction, sky.toward_sun.xyz) / GLOW_REACH, vec3<f32>(0.0), vec3<f32>(1.0));
	let ease = near * near * near * (near * (near * 6.0 - 15.0) + 10.0);
	return sky.glow.rgb * dot(ease, GLOW_STRENGTH);
}

fn luminance(color: vec3<f32>) -> f32 {
	return max(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)), 1.0e-6);
}

// `part` of a blend, from 0 to 1, when it counts `times` less than the rest.
fn held_back(part: f32, times: f32) -> f32 {
	return part / (part + (1.0 - part) * times);
}

// The sky in `direction`, a unit vector, where clouds cover `cover` of it. It
// goes on below the horizon in the horizon's colour.
fn sky_color(sky: Sky, direction: vec3<f32>, cover: f32) -> vec3<f32> {
	let height = clamp(direction.y / sky.zenith.w, 0.0, 1.0);
	let clear = mix(sky.zenith.rgb, sky.horizon.rgb, held_back(1.0 - height, sky.horizon.w));
	let brighter = pow(luminance(sky.cloud.rgb) / luminance(clear), sky.glow.w);
	return mix(clear, sky.cloud.rgb, held_back(cover, brighter)) + sky_glow(sky, direction);
}

// How much of the sky a cloud of this much noise covers.
fn cloud_cover(noise: f32) -> f32 {
	return clamp((noise - CLOUD_FROM) / (CLOUD_TO - CLOUD_FROM), 0.0, 1.0) * CLOUD_MOST;
}

// Where the cloud map holds `direction`: the half of the sky above the horizon,
// unfolded from an octahedron on to a square. The other half mirrors it.
fn cloud_map_uv(direction: vec3<f32>) -> vec2<f32> {
	let flat = direction.xz / (abs(direction.x) + abs(direction.y) + abs(direction.z));
	return vec2<f32>(flat.x + flat.y, flat.x - flat.y) * 0.5 + 0.5;
}

fn cloud_map_noise(texel: f32) -> f32 {
	return mix(CLOUD_MAP_LOW, CLOUD_MAP_HIGH, texel);
}

// Above a smooth reflector the sun shines separately, but the clouds and
// the light between them should look as they do behind the scene.
fn cloudy_sky(sky: Sky, direction: vec3<f32>, texel: f32) -> vec3<f32> {
	// The sine under the horizon, about 3 degrees, at which the clouds have faded
	// into the colour of the haze.
	const CLOUDS_END: f32 = 0.05;
	let faded = clamp(-direction.y / CLOUDS_END, 0.0, 1.0);
	let cover = mix(cloud_cover(cloud_map_noise(texel)), sky.cloud.w, faded);
	return sky_color(sky, direction, cover);
}
