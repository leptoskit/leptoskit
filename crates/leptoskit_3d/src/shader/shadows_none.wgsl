// No shadow maps: the sun reaches everything. `ground_shadow.wgsl` still
// draws a soft disc under each model.

override REFLECTION: bool = false;

fn sun_visibility(world_position: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	return 1.0;
}

fn sun_visibility_at(
	pixel: vec2<f32>,
	phase: f32,
	world_position: vec3<f32>,
	normal: vec3<f32>,
	bend: f32,
	view_depth: f32,
) -> f32 {
	return 1.0;
}
