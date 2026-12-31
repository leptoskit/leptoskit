// How much of the sky's light the things that stand in a place leave, and what
// light they send on, from the scene's probes. `probes/gpu.rs` fills the two
// textures.
//
// The index says which brick of probes a place is in. A brick has five probes
// along each edge. Each says how much light gets there, as light that comes from
// all around, and more from one side.

// Whether the scene has probes.
override PROBES: bool = (PARTS & 64u) != 0u;

@group(0) @binding(6) var probe_index: texture_3d<f32>;
@group(0) @binding(7) var probe_light: texture_3d<f32>;

// How far off a surface its light is looked up: `OFF` in `probes/samples.rs`.
const PROBE_OFF: f32 = 0.12;
// The width of the largest brick, in metres: `SIZES` in `probes/grid.rs`.
const LARGEST: f32 = 16.0;

// The light at a place.
struct Probed {
	// The sky's: how much reaches a side that faces `n` is its dot product with
	// `(1, n)`, next to that of the open sky.
	sky: vec4<f32>,
	// How much more is left of its red and its blue than of its green.
	tint: vec3<f32>,
	// What other things send on, from all around.
	bounced: vec3<f32>,
	// How much more of that comes from where: towards the brightest side, and as
	// long as a share of it.
	lean: vec3<f32>,
}

// The light in front of a surface at `world_position` that faces `normal`. It is
// also right for what comes through a thin surface from behind.
//
// There are no branches in it: the edge of the index and all cells without
// probes name a brick with the open sky's light.
fn probed_at(world_position: vec3<f32>, normal: vec3<f32>) -> Probed {
	if (!PROBES) {
		return Probed();
	}
	// In widths of the largest brick. Those of the others go into it 2, 4, 8, and 16
	// times, so all that follows is exact.
	let place = world_position / LARGEST + normal * (PROBE_OFF / LARGEST) + globals.probes.origin.xyz;
	let cell = floor(place * 8.0);
	// Where the brick is in the light's texture, and how often it goes into the
	// largest. In the middle of a texel the sampler mixes nothing, and it stays inside.
	let middle = cell * globals.probes.cell.xyz + globals.probes.first.xyz;
	let brick = textureSampleLevel(probe_index, environment_sampler, middle, 0.0) * 255.0;
	let times = round(brick.w);
	// Eight of the smallest share a cell, and lie there as one brick of 9 probes
	// along each edge.
	let steps = max(times * 0.5, 4.0);
	let texel = brick.xyz * 5.0 + 0.5 + fract(place * min(times, 8.0)) * steps;
	// A probe's three texels lie behind each other, a third of the texture apart.
	let at = texel * globals.probes.texel.xyz;
	let third = vec3<f32>(0.0, 0.0, 1.0 / 3.0);
	let sky = textureSampleLevel(probe_light, environment_sampler, at, 0.0);
	let bounced = textureSampleLevel(probe_light, environment_sampler, at + third, 0.0);
	let side = textureSampleLevel(probe_light, environment_sampler, at + 2.0 * third, 0.0);
	let bright = dot(bounced.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
	let light = max(bounced.rgb, vec3<f32>(0.0)) * globals.probes.texel.w;
	return Probed(sky, vec3<f32>(bounced.a, 1.0, side.a), light, side.xyz / max(bright, 1.0e-6));
}

// How much is left of the sky's light from around `direction`.
fn sky_left(probed: Probed, direction: vec3<f32>) -> f32 {
	let toward = vec4<f32>(1.0, direction);
	return clamp(dot(probed.sky, toward) / max(dot(globals.probes.open, toward), 1.0e-3), 0.0, 1.0);
}

// As that, where small things close by leave `past` of it. Some of them the probes see
// too, so the two together take less than one after the other. Measured against path
// tracing: one after the other is right in thatch, and the lower of the two at the foot
// of a wall.
fn sky_past(probed: Probed, direction: vec3<f32>, past: f32) -> f32 {
	if (!PROBES) {
		return past;
	}
	let left = sky_left(probed, direction);
	return min(left, past) * sqrt(max(left, past));
}

// How much of what other things send on comes from around `direction`, next to its
// mean from all around, where small things close by leave `past` of it.
fn bounced_past(probed: Probed, direction: vec3<f32>, past: f32) -> f32 {
	// Light from a single point is 2.5 times as bright as its mean where a surface
	// faces it. More comes from probes inside of walls, next to which it is dark.
	return clamp(1.0 + dot(probed.lean, direction), 0.0, 2.5) * past;
}

// What a surface sends on to the viewer of the light around it, before the colours
// that all of the light at a place has. They come last, in `in_place`: that saves
// 0.15 ms in a frame of 2560 x 1440 on an M2 Max.
struct Around {
	// Of the sky's.
	sky: vec3<f32>,
	// And how much of `Probed::bounced`.
	bounced: vec3<f32>,
}

// What a surface that faces `n` scatters of it: `color` of all that small things close
// by leave.
fn scattered_around(probed: Probed, n: vec3<f32>, color: vec3<f32>, ao: f32) -> Around {
	return Around(color * irradiance(n) * sky_past(probed, n, ao), color * bounced_past(probed, n, ao));
}

// What a surface of `roughness` mirrors of it from around `direction`.
fn mirrored_around(
	probed: Probed,
	direction: vec3<f32>,
	roughness: f32,
	color: vec3<f32>,
	past: f32,
) -> Around {
	let sky = sky_radiance(direction, roughness) * color * sky_past(probed, direction, past);
	return Around(sky, color * bounced_past(probed, direction, past));
}

// The light of `around` in the colours of its place.
fn in_place(probed: Probed, around: Around) -> vec3<f32> {
	if (!PROBES) {
		return around.sky;
	}
	return around.sky * probed.tint + around.bounced * probed.bounced;
}
