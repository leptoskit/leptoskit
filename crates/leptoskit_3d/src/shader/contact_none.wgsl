// Nothing is shaded for being close to something else.

const CONTACT_SHADOWS: bool = false;

fn light_past_contact(pixel: vec2<f32>, view_depth: f32) -> vec3<f32> {
	return vec3<f32>(1.0);
}
