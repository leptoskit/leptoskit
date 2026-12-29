// No shadow maps: the sun reaches everything. `ground_shadow.wgsl` still
// draws a soft disc under each model.

fn sun_visibility(world_position: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	return 1.0;
}
