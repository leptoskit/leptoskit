// How much light what is close to a surface keeps from it, for the meshes. The
// passes in `contact_search.wgsl` found that before anything is lit.

const CONTACT_SHADOWS: bool = true;

@group(3) @binding(8) var contact_map: texture_2d<f32>;
@group(3) @binding(9) var<uniform> contact: Contact;

// How much full light counts for next to what was found. A texel on the same surface
// counts for 1 to 400.
const LIT: f32 = 0.02;

// How much of the sky's light (x), of the sun's (y), and of what the surface mirrors (z)
// gets past what is close.
//
// It takes derivatives, so a fragment shader has to call it where all of its
// fragments go.
fn light_past_contact(pixel: vec2<f32>, view_depth: f32) -> vec3<f32> {
	let slope = fwidth(view_depth);
	if (any(globals.camera.xyz != contact.eye.xyz)) {
		// Another view: a reflection.
		return vec3<f32>(1.0);
	}
	let at = (floor(pixel) - contact.places.xy) * 0.5;
	let base = floor(at);
	let middle = (base + 1.0) / ceil(contact.size.xy * 0.5);
	let distances = textureGather(0, contact_map, shadow_depth_sampler, middle);
	let sky = textureGather(1, contact_map, shadow_depth_sampler, middle);
	let mirrored = textureGather(2, contact_map, shadow_depth_sampler, middle);
	let sun = 2.0 * fract(textureGather(3, contact_map, shadow_depth_sampler, middle));
	// Texels on other surfaces hardly count, and still do where there's no other. What
	// is further in front of everything, as glass can be, gets all of the light.
	let off = abs(distances - view_depth) / (slope * 2.0 + 0.004 * view_depth);
	let near = 1.0 / (off + 0.05);
	let weights = (gather_shares(at - base) + 0.001) * near * near;
	let light = vec3<f32>(dot(sky, weights), dot(sun, weights), dot(mirrored, weights));
	return (light + LIT) / (dot(weights, vec4<f32>(1.0)) + LIT);
}
