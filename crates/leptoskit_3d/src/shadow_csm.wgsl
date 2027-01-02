// Draws what casts shadows into the sun's cascades and the spot lights' atlas:
// depth alone. Poses vertices as `shader/vertex.wgsl` does, from the same
// buffers and textures, but with a smaller record for each instance.
//
// Solid casters have no fragment stage. Only those their material cuts out,
// such as leaf cards, read a texture.

const NONE: u32 = 0xffffffffu;
const DATA_WIDTH: u32 = 1024u;
const MORPH_WIDTH: u32 = 2048u;

struct ShadowPass {
	light_view_projection: mat4x4<f32>,
	// x: the least depth a vertex may have. 0 for the sun on a device that
	// cannot clamp pixels to the near plane; far below 0 otherwise.
	least_depth: vec4<f32>,
	// Which texel the world's origin falls on (xy), and how far patterns have moved on in
	// this frame (z).
	pattern: vec4<f32>,
}

@group(0) @binding(0) var<uniform> shadow_pass: ShadowPass;
@group(0) @binding(1) var data: texture_2d<f32>;

@group(1) @binding(0) var morphs: texture_2d<u32>;

// The first fields of `Material` in `shader/surface.wgsl`.
struct Material {
	base_color: vec4<f32>,
	emissive: vec4<f32>,
	surface: vec4<f32>,
	flags: vec4<u32>,
}

@group(2) @binding(0) var<uniform> material: Material;
@group(2) @binding(1) var base_texture: texture_2d<f32>;
@group(2) @binding(6) var material_sampler: sampler;

struct ShadowVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
}

struct CutoutVertex {
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
}

struct ShadowSkin {
	@location(12) joints: vec4<u32>,
	@location(13) weights: vec4<f32>,
}

// `CasterRecord` in casters.rs: the rows of the matrix, then where the joints
// (x) and morph weights (y) start.
struct ShadowInstance {
	@location(4) row_0: vec4<f32>,
	@location(5) row_1: vec4<f32>,
	@location(6) row_2: vec4<f32>,
	@location(11) params: vec4<u32>,
}

struct Cutout {
	@builtin(position) clip: vec4<f32>,
	@location(0) uv: vec4<f32>,
	@location(1) alpha: f32,
}

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

struct SkinRows {
	r0: vec4<f32>,
	r1: vec4<f32>,
	r2: vec4<f32>,
}

fn add_joint_row(first: u32, index: u32, w: f32, rows: ptr<function, SkinRows>) {
	if (w > 0.0) {
		let at = first + index * 3u;
		(*rows).r0 += data_texel(at) * w;
		(*rows).r1 += data_texel(at + 1u) * w;
		(*rows).r2 += data_texel(at + 2u) * w;
	}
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
		let position_z = unpack2x16float(packed.y).x;
		*position += vec3<f32>(position_xy, position_z) * weight;
	}
}

fn cast_from(world: vec4<f32>) -> vec4<f32> {
	var clip = shadow_pass.light_view_projection * world;
	clip.z = max(clip.z, shadow_pass.least_depth.x);
	return clip;
}

fn place_static(vertex: ShadowVertex, instance: ShadowInstance) -> vec4<f32> {
	var position = vertex.position;
	apply_morph(instance.params.y, vertex.index, &position);
	let local = vec4<f32>(position, 1.0);
	let world = vec3<f32>(dot(instance.row_0, local), dot(instance.row_1, local), dot(instance.row_2, local));
	return cast_from(vec4<f32>(world, 1.0));
}

fn place_skinned(vertex: ShadowVertex, skin: ShadowSkin, instance: ShadowInstance) -> vec4<f32> {
	var position = vertex.position;
	apply_morph(instance.params.y, vertex.index, &position);
	let first = instance.params.x;
	var rows = SkinRows(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
	add_joint_row(first, skin.joints.x, skin.weights.x, &rows);
	add_joint_row(first, skin.joints.y, skin.weights.y, &rows);
	add_joint_row(first, skin.joints.z, skin.weights.z, &rows);
	add_joint_row(first, skin.joints.w, skin.weights.w, &rows);
	let p = vec4<f32>(position, 1.0);
	return cast_from(vec4<f32>(dot(rows.r0, p), dot(rows.r1, p), dot(rows.r2, p), 1.0));
}

@vertex
fn vs_shadow_static(vertex: ShadowVertex, instance: ShadowInstance) -> @builtin(position) vec4<f32> {
	return place_static(vertex, instance);
}

@vertex
fn vs_shadow_skinned(
	vertex: ShadowVertex,
	skin: ShadowSkin,
	instance: ShadowInstance,
) -> @builtin(position) vec4<f32> {
	return place_skinned(vertex, skin, instance);
}

@vertex
fn vs_cutout_static(vertex: ShadowVertex, cutout: CutoutVertex, instance: ShadowInstance) -> Cutout {
	return Cutout(place_static(vertex, instance), cutout.uv, cutout.color.a);
}

@vertex
fn vs_cutout_skinned(
	vertex: ShadowVertex,
	cutout: CutoutVertex,
	skin: ShadowSkin,
	instance: ShadowInstance,
) -> Cutout {
	return Cutout(place_skinned(vertex, skin, instance), cutout.uv, cutout.color.a);
}

// The material's bit for a shadow that is as thin as its alpha says.
const BY_ALPHA: u32 = 0x1000000u;

// Another number from 0 to 1 for every texel, spread evenly between neighbours. It counts
// from the world's origin, so that it stays where it is as the map follows the camera.
fn pattern_at(texel: vec2<f32>) -> f32 {
	let place = floor(texel) - shadow_pass.pattern.xy;
	return fract(52.9829189 * fract(dot(place, vec2<f32>(0.06711056, 0.00583715))) + shadow_pass.pattern.z);
}

// Drops what the material cuts out, by the rule `read_surface` draws it with. Hair drops
// as many texels as its alpha lets light through, and what reads the map takes their mean.
//
// It reads the full-size texture. Smaller mips average a net's cords and holes
// into one alpha below the cutoff, and the net would cast nothing. The filter
// that reads the map smooths what this leaves rough.
@fragment
fn fs_cutout(in: Cutout) {
	var alpha = material.base_color.a * in.alpha;
	if ((material.flags.z & 1u) != 0u) {
		let uv = select(in.uv.xy, in.uv.zw, (material.flags.z & 256u) != 0u);
		alpha *= textureSampleLevel(base_texture, material_sampler, uv, 0.0).a;
	}
	var least = bitcast<f32>(material.flags.w);
	if ((material.flags.z & BY_ALPHA) != 0u) {
		least = 1.0 - pattern_at(in.clip.xy);
	}
	if (alpha < least) {
		discard;
	}
}
