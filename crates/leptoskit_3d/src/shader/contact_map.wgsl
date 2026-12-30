// What the passes in `contact_search.wgsl` find, and what they and the meshes
// read of it. Every texel stands for one pixel in 2 x 2, another in each frame. In it are:
//
// - x: how far away the surface is, in metres.
// - y: how much of the sky's light reaches it.
// - z: how much reaches it of what it mirrors.
// - w: how many frames those are the mean of, plus half of how much of the sun's light
//   reaches it.

struct Contact {
	// xyz: the way to the sun from the viewer, x to the right, y down, and z ahead;
	// w: how far a surface looks that way, in metres.
	sun: vec4<f32>,
	// xyz: where the viewer is in the world.
	eye: vec4<f32>,
	// xy: the picture's size; z: how far a surface looks for what hides the sky, in
	// metres.
	size: vec4<f32>,
	// What makes one over the distance of a depth: x times it, plus y.
	nearness: vec4<f32>,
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

// The shares of a gather's four texels for a place `part` of the way between them.
fn gather_shares(part: vec2<f32>) -> vec4<f32> {
	return vec4<f32>(
		(1.0 - part.x) * part.y,
		part.x * part.y,
		part.x * (1.0 - part.y),
		(1.0 - part.x) * (1.0 - part.y),
	);
}
