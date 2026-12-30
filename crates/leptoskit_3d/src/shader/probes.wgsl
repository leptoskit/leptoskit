// How much of the sky's light the things that stand in a place leave, from the
// scene's probes. `probes/gpu.rs` fills the two textures.
//
// The index says which brick of probes a place is in. A brick has five probes
// along each edge. Each says how much light gets there from the sky, as light
// that comes from all around, and more from one side.

// Whether the scene has probes.
override PROBES: bool = (PARTS & 64u) != 0u;

@group(0) @binding(6) var probe_index: texture_3d<u32>;
@group(0) @binding(7) var probe_light: texture_3d<f32>;

// How far off a surface its light is looked up: `OFF` in `probes/samples.rs`.
const PROBE_OFF: f32 = 0.12;

// The sky's light in front of a surface at `world_position` that faces `normal`.
// What reaches a side that faces `n` is its dot product with `(1, n)`, also for
// what comes through a thin surface from behind.
//
// There are no branches in it: the edge of the index and all cells without
// probes name a brick with the open sky's light.
fn sky_share_at(world_position: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
	if (!PROBES) {
		return vec4<f32>(0.0);
	}
	let place = world_position + normal * PROBE_OFF - globals.probes.origin.xyz;
	let cells = place * 0.5;
	let cell = clamp(cells - globals.probes.first.xyz, vec3<f32>(0.0), globals.probes.last.xyz);
	// Where the brick is in the light's texture, and its size in metres.
	let brick = vec4<f32>(textureLoad(probe_index, vec3<u32>(cell), 0));
	// Which of the eight, where they share the cell.
	let part = floor(fract(cells) * (2.0 / brick.w));
	let at = (brick.xyz + part) * 5.0 + 0.5 + fract(place / brick.w) * 4.0;
	return textureSampleLevel(probe_light, environment_sampler, at * globals.probes.texel.xyz, 0.0);
}

// How much is left of the sky's light from around `direction`.
fn sky_left(share: vec4<f32>, direction: vec3<f32>) -> f32 {
	let toward = vec4<f32>(1.0, direction);
	return clamp(dot(share, toward) / max(dot(globals.probes.open, toward), 1.0e-3), 0.0, 1.0);
}

// And how much of it reaches a surface that faces `n`, of which small things
// close to it leave `ao`. Some of them the probes see too, so the two together
// take less than one after the other. Measured against path tracing: one after
// the other is right in thatch, and the lower of the two at the foot of a wall.
fn sky_left_near(share: vec4<f32>, n: vec3<f32>, ao: f32) -> f32 {
	if (!PROBES) {
		return ao;
	}
	let left = sky_left(share, n);
	return min(left, ao) * sqrt(max(left, ao));
}

// `sky_radiance` where only `share` of the sky's light gets to.
fn sky_radiance_at(share: vec4<f32>, direction: vec3<f32>, roughness: f32) -> vec3<f32> {
	let sky = sky_radiance(direction, roughness);
	if (!PROBES) {
		return sky;
	}
	return sky * sky_left(share, direction);
}
