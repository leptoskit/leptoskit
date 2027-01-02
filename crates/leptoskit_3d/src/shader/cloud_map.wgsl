// Draws the noise the clouds are made of into the map `sky.wgsl` reads. The
// clouds do not move, so a device does this once.
//
// `perlin_noise`, `gradient`, `hash`, and `fractal_noise` are changed from
// Cycles' noise.h (BSD-3-Clause), hash.h, and fractal_noise.h (Apache-2.0).
// LICENSE-cycles has the notices.

// Blender's noise texture at detail 6.
const OCTAVES: u32 = 7u;
// Clouds are wider than they are tall. In Blender's axes, where +z is up.
const FREQUENCY: vec3<f32> = vec3<f32>(2.4, 2.4, 8.25);

struct MapVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) uv: vec2<f32>,
}

@vertex
fn vs_cloud_map(@builtin(vertex_index) index: u32) -> MapVaryings {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
	var out: MapVaryings;
	out.clip = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
	out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
	return out;
}

@fragment
fn fs_cloud_map(in: MapVaryings) -> @location(0) vec4<f32> {
	// The inverse of `cloud_map_uv`.
	let square = in.uv * 2.0 - 1.0;
	let flat = vec2<f32>(square.x + square.y, square.x - square.y) * 0.5;
	let direction = normalize(vec3<f32>(flat.x, 1.0 - abs(flat.x) - abs(flat.y), flat.y));
	let noise = fractal_noise(vec3<f32>(direction.x, -direction.z, direction.y) * FREQUENCY);
	return vec4<f32>((noise - CLOUD_MAP_LOW) / (CLOUD_MAP_HIGH - CLOUD_MAP_LOW), 0.0, 0.0, 1.0);
}

fn rotate(x: u32, bits: u32) -> u32 {
	return (x << bits) | (x >> (32u - bits));
}

// Bob Jenkins' lookup3, for three words.
fn hash(cell: vec3<u32>) -> u32 {
	var a = 0xdeadbeefu + 25u + cell.x;
	var b = 0xdeadbeefu + 25u + cell.y;
	var c = 0xdeadbeefu + 25u + cell.z;
	c = (c ^ b) - rotate(b, 14u);
	a = (a ^ c) - rotate(c, 11u);
	b = (b ^ a) - rotate(a, 25u);
	c = (c ^ b) - rotate(b, 16u);
	a = (a ^ c) - rotate(c, 4u);
	b = (b ^ a) - rotate(a, 14u);
	return (c ^ b) - rotate(b, 24u);
}

fn gradient(cell: vec3<u32>, p: vec3<f32>) -> f32 {
	let h = hash(cell) & 15u;
	let u = select(p.y, p.x, h < 8u);
	let v = select(select(p.z, p.x, h == 12u || h == 14u), p.y, h < 4u);
	return select(u, -u, (h & 1u) != 0u) + select(v, -v, (h & 2u) != 0u);
}

fn perlin_noise(point: vec3<f32>) -> f32 {
	let low = floor(point);
	let p = point - low;
	let q = p - 1.0;
	let cell = bitcast<vec3<u32>>(vec3<i32>(low));
	let next = cell + 1u;
	let t = p * p * p * (p * (p * 6.0 - 15.0) + 10.0);
	let near = mix(
		mix(gradient(cell, p), gradient(vec3<u32>(next.x, cell.yz), vec3<f32>(q.x, p.yz)), t.x),
		mix(
			gradient(vec3<u32>(cell.x, next.y, cell.z), vec3<f32>(p.x, q.y, p.z)),
			gradient(vec3<u32>(next.xy, cell.z), vec3<f32>(q.xy, p.z)),
			t.x,
		),
		t.y,
	);
	let far = mix(
		mix(
			gradient(vec3<u32>(cell.xy, next.z), vec3<f32>(p.xy, q.z)),
			gradient(vec3<u32>(next.x, cell.y, next.z), vec3<f32>(q.x, p.y, q.z)),
			t.x,
		),
		mix(gradient(vec3<u32>(cell.x, next.yz), vec3<f32>(p.x, q.yz)), gradient(next, q), t.x),
		t.y,
	);
	return 0.982 * mix(near, far, t.z);
}

// Octaves of noise, each twice as fine and half as strong, from 0 to 1.
fn fractal_noise(point: vec3<f32>) -> f32 {
	var scale = 1.0;
	var strength = 1.0;
	var sum = 0.0;
	var most = 0.0;
	for (var octave = 0u; octave < OCTAVES; octave += 1u) {
		sum += perlin_noise(point * scale) * strength;
		most += strength;
		scale *= 2.0;
		strength *= 0.5;
	}
	return 0.5 * sum / most + 0.5;
}
