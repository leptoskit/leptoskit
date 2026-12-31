// Where the light of a place is in the textures of the scene's probes, which
// `probes/gpu.rs` fills.
//
// The index says which brick of probes a place is in. A brick has five probes
// along each edge. Each says how much light gets there, as light that comes from
// all around, and more from one side.
//
// There are no branches in it: the edge of the index and all cells without
// probes name a brick with the open sky's light.

@group(0) @binding(6) var probe_index: texture_3d<f32>;
@group(0) @binding(7) var probe_light: texture_3d<f32>;

// The width of the largest brick, in metres: `SIZES` in `probes/grid.rs`.
const LARGEST: f32 = 16.0;

// Where in `probe_light` the first texel for `place` is. That is in widths of the
// largest brick, from `globals.probes.origin`. Those of the others go into it 2, 4,
// 8, and 16 times, so all that follows is exact.
fn probe_texel(place: vec3<f32>) -> vec3<f32> {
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
	return texel * globals.probes.texel.xyz;
}
