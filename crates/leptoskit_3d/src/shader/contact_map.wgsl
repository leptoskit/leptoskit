// What the passes in `contact_search.wgsl` find, and what they and the meshes
// read of it. Every texel stands for one pixel in 2 x 2, another in each frame.

struct Contact {
	// xyz: the way to the sun from the viewer, x to the right, y down, and z ahead;
	// w: how far a surface looks that way, in metres.
	sun: vec4<f32>,
	// xyz: where the viewer is in the world.
	eye: vec4<f32>,
	// xy: the picture's size; z: how far a surface looks for what hides the sky, in
	// metres.
	size: vec4<f32>,
	// What makes a distance of a depth: (x - y * depth) / (z * depth - w).
	distance: vec4<f32>,
	// What makes a place in the picture at 1 m of a pixel: xy times it, plus zw.
	across: vec4<f32>,
	// Which pixel a texel stands for this time: xy in 2 x 2 for what is found, zw in
	// 4 x 4 for the coarse distances.
	places: vec4<f32>,
	// How far the pattern has turned (x) and moved (y) this time.
	pattern: vec4<f32>,
	// From a place in this view to where the last frame saw it: its pixel (x and y),
	// both times its distance (z).
	last_x: vec4<f32>,
	last_y: vec4<f32>,
	last_z: vec4<f32>,
	// xy: `places` in the last frame; z: 1 if there was one.
	last: vec4<f32>,
}

// The furthest that anything is told apart from the sky.
const FURTHEST: f32 = 60000.0;

// The distances of four texels. They fill the high half of each.
fn distances_in(found: vec4<u32>) -> vec4<f32> {
	return vec4<f32>(
		unpack2x16float(found.x).y,
		unpack2x16float(found.y).y,
		unpack2x16float(found.z).y,
		unpack2x16float(found.w).y,
	);
}

// How much of the sky's light reaches the surface: 8 bits.
fn sky_in(found: vec4<u32>) -> vec4<f32> {
	return vec4<f32>(found & vec4<u32>(255u)) / 255.0;
}

// How many frames that is the mean of: 3 bits.
fn frames_in(found: vec4<u32>) -> vec4<f32> {
	return vec4<f32>((found >> vec4<u32>(8u)) & vec4<u32>(7u));
}

// How much of the sun's light reaches it: 5 bits.
fn sun_in(found: vec4<u32>) -> vec4<f32> {
	return vec4<f32>((found >> vec4<u32>(11u)) & vec4<u32>(31u)) / 31.0;
}

// The shares of a gather's four texels for a place `part` of the way between them.
fn gather_shares(part: vec2<f32>) -> vec4<f32> {
	return vec4<f32>(
		(1.0 - part.x) * part.y,
		part.x * part.y,
		part.x * (1.0 - part.y),
		(1.0 - part.x) * (1.0 - part.y),
	);
}
