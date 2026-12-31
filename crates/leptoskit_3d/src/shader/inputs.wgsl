// What the mesh shader binds beside its view's globals: the environment, the
// per-frame data texture, real-world occlusion, and the haze's colours.
//
// Per-frame data that varies per draw (joint matrices and morph weights)
// lives in a float texture read with textureLoad, never a storage buffer,
// so the same shader runs on WebGL2 and on OpenGL ES drivers without vertex
// storage buffers.

const DATA_WIDTH: u32 = 1024u;

@group(0) @binding(1) var environment: texture_cube<f32>;
@group(0) @binding(2) var environment_sampler: sampler;
@group(0) @binding(3) var data: texture_2d<f32>;
@group(0) @binding(4) var occlusion: texture_2d<f32>;
@group(0) @binding(5) var air_colors: texture_3d<f32>;

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

fn occluded(position: vec4<f32>, view_depth: f32) -> bool {
	if (globals.params.z < 0.5) {
		return false;
	}
	let viewport = (position.xy - globals.viewport.xy) / globals.viewport.zw;
	let point = vec3<f32>(viewport, 1.0);
	let uv = vec2<f32>(dot(globals.occlusion_x.xyz, point), dot(globals.occlusion_y.xyz, point));
	if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
		return false;
	}
	let size = vec2<f32>(textureDimensions(occlusion));
	let texel = vec2<u32>(min(uv * size, size - vec2<f32>(1.0)));
	let real = textureLoad(occlusion, texel, 0).r * globals.occlusion_params.x;
	return real > 0.0 && view_depth > real + globals.occlusion_params.y;
}
