// Depth-only Cascaded Shadow Map (CSM) and local spotlight shadow atlas vertex shader.
// Reuses the exact Vertex, Skin, Instance, per-frame data texture, and morph delta
// texture layouts of `shader/vertex.wgsl` so zero extra geometry buffers are needed.

const NONE: u32 = 0xffffffffu;
const DATA_WIDTH: u32 = 1024u;
const MORPH_WIDTH: u32 = 2048u;

struct ShadowPass {
	light_view_projection: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> shadow_pass: ShadowPass;
@group(0) @binding(1) var data: texture_2d<f32>;

@group(1) @binding(0) var morphs: texture_2d<u32>;

struct ShadowVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
}

struct ShadowSkin {
	@location(12) joints: vec4<u32>,
	@location(13) weights: vec4<f32>,
}

struct ShadowInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(11) params: vec4<u32>,
}

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

fn joint(first: u32, index: u32) -> mat4x4<f32> {
	let at = first + index * 3u;
	let r0 = data_texel(at);
	let r1 = data_texel(at + 1u);
	let r2 = data_texel(at + 2u);
	return transpose(mat4x4<f32>(r0, r1, r2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
}

fn morph_delta(texel: u32) -> vec4<u32> {
	return textureLoad(morphs, vec2<u32>(texel % MORPH_WIDTH, texel / MORPH_WIDTH), 0);
}

fn apply_morph(header_at: u32, vertex: u32, position: ptr<function, vec3<f32>>) {
	if (header_at == NONE) {
		return;
	}
	let header = data_texel(header_at);
	let base = u32(header.x);
	let count = u32(header.y);
	let pairs = u32(header.z);
	for (var index = 0u; index < pairs; index += 1u) {
		let pair = data_texel(header_at + 1u + index / 2u);
		let target_index = select(u32(pair.x), u32(pair.z), index % 2u == 1u);
		let weight = select(pair.y, pair.w, index % 2u == 1u);
		let packed = morph_delta(base + target_index * count + vertex);
		let position_xy = unpack2x16float(packed.x);
		let position_z_normal_x = unpack2x16float(packed.y);
		*position += vec3<f32>(position_xy, position_z_normal_x.x) * weight;
	}
}

@vertex
fn vs_shadow_static(vertex: ShadowVertex, instance: ShadowInstance) -> @builtin(position) vec4<f32> {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	apply_morph(instance.params.y, vertex.index, &position);
	let world = model * vec4<f32>(position, 1.0);
	return shadow_pass.light_view_projection * world;
}

@vertex
fn vs_shadow_skinned(
	vertex: ShadowVertex,
	skin: ShadowSkin,
	instance: ShadowInstance,
) -> @builtin(position) vec4<f32> {
	var position = vertex.position;
	apply_morph(instance.params.y, vertex.index, &position);
	let first = instance.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let world = skinning * vec4<f32>(position, 1.0);
	return shadow_pass.light_view_projection * world;
}
