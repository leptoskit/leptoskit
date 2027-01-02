// Draws the scene's depth before anything is lit.
//
// The meshes are drawn over it and keep only what is as near, so both have to
// come out the same to the last bit. So this works out positions as `vertex.wgsl`
// does and cuts out what `surface.wgsl` does, and both declare the positions
// `@invariant`: see `EXACT_CLIP` in `shader.rs`.

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(6) var material_sampler: sampler;

struct Placed {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(8) tint: vec4<f32>,
	// x: joints' first texel; y: morph header's texel.
	@location(11) params: vec4<u32>,
}

// What a material that cuts parts out needs of a vertex.
struct Cut {
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
}

struct CutVaryings {
	@builtin(position) @invariant clip: vec4<f32>,
	@location(0) uv: vec4<f32>,
	@location(1) color_alpha: f32,
	@location(2) tint_alpha: f32,
}

fn morphed(header: u32, index: u32, position: vec3<f32>) -> vec4<f32> {
	var moved = position;
	var normal = vec3<f32>(0.0);
	morph(header, index, &moved, &normal);
	return vec4<f32>(moved, 1.0);
}

fn place(index: u32, position: vec3<f32>, placed: Placed) -> vec4<f32> {
	let model = mat4x4<f32>(placed.model_0, placed.model_1, placed.model_2, placed.model_3);
	let world = model * morphed(placed.params.y, index, position);
	return globals.view_projection * world;
}

fn place_skinned(index: u32, position: vec3<f32>, skin: Skin, placed: Placed) -> vec4<f32> {
	let first = placed.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let world = skinning * morphed(placed.params.y, index, position);
	return globals.view_projection * world;
}

@vertex
fn vs_whole(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	placed: Placed,
) -> @builtin(position) @invariant vec4<f32> {
	return place(index, position, placed);
}

@vertex
fn vs_whole_skinned(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	skin: Skin,
	placed: Placed,
) -> @builtin(position) @invariant vec4<f32> {
	return place_skinned(index, position, skin, placed);
}

@vertex
fn vs_cut(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	cut: Cut,
	placed: Placed,
) -> CutVaryings {
	return CutVaryings(place(index, position, placed), cut.uv, cut.color.a, placed.tint.a);
}

@vertex
fn vs_cut_skinned(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	cut: Cut,
	skin: Skin,
	placed: Placed,
) -> CutVaryings {
	return CutVaryings(place_skinned(index, position, skin, placed), cut.uv, cut.color.a, placed.tint.a);
}

@fragment
fn fs_cut(in: CutVaryings) {
	let mask = material.flags.z;
	var alpha = material.base_color.a * in.color_alpha * in.tint_alpha;
	if ((mask & 1u) != 0u) {
		alpha *= textureSample(base_texture, material_sampler, slot_uv(in.uv, mask, 256u)).a;
	}
	if (alpha < bitcast<f32>(material.flags.w)) {
		discard;
	}
}
