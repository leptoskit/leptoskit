// No punctual lights: the sun and the environment are the only light.

fn punctual_light(
	world_pos: vec3<f32>,
	frag_xy: vec2<f32>,
	view_depth: f32,
	n: vec3<f32>,
	v: vec3<f32>,
	diffuse_color: vec3<f32>,
	specular_color: vec3<f32>,
	alpha: f32,
	n_dot_v: f32,
) -> vec3<f32> {
	return vec3<f32>(0.0);
}
