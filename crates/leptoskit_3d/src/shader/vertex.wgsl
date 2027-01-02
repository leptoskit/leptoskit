// The vertex stage of the lit meshes, static or skinned, with morph targets,
// and the helpers the ink outline and the paper knockout share with it.

const NONE: u32 = 0xffffffffu;
const MORPH_WIDTH: u32 = 2048u;
// The bit of an instance's params.w that is set when its normals follow its
// surface.
const FOLLOWS_SURFACE: u32 = 512u;

@group(2) @binding(0) var morphs: texture_2d<u32>;

struct Instance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	// Multiplies base colour; a carries opacity.
	@location(8) tint: vec4<f32>,
	// rgb: emissive override; w: its strength, or below 0 for none.
	@location(9) emissive: vec4<f32>,
	// rgb: rim colour; w: rim strength.
	@location(10) rim: vec4<f32>,
	// x: joints' first texel, or the first of the two that say where ground
	// stands; y: morph header's texel; z: rim power bits;
	// w: bit 0 set when the part adds its light to what is behind it, bits
	// 1 to 8 how wet the part is, out of 255, FOLLOWS_SURFACE, and in its high
	// half log2 of the length of a unit of the mesh's space in metres as a half
	// float (0 for 1 m).
	@location(11) params: vec4<u32>,
	// rgb: the part's ink; w: its line's weight, 0 for none.
	@location(14) ink: vec4<f32>,
}

// Instance attributes for non-styled PBR draws (`!STYLES`), omitting `ink`.
struct SlimInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(8) tint: vec4<f32>,
	@location(9) emissive: vec4<f32>,
	@location(10) rim: vec4<f32>,
	@location(11) params: vec4<u32>,
}

// Minimal vertex and instance inputs for compact PBR draws without `TEXCOORD_1`,
// vertex colours, or per-instance tint/emissive/rim/wet overrides.
struct CompactVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec2<f32>,
}

struct CompactNormalVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec2<f32>,
	@location(15) tangent: vec4<f32>,
}

struct CompactInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(11) params: vec4<u32>,
}

struct Vertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	// xy: TEXCOORD_0, zw: TEXCOORD_1.
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
	// xyz: MikkTSpace tangent; w: bitangent handedness (+1 or -1).
	@location(15) tangent: vec4<f32>,
}

struct Skin {
	@location(12) joints: vec4<u32>,
	@location(13) weights: vec4<f32>,
}

struct Varyings {
	@builtin(position) clip: vec4<f32>,
	// xyz: world position; w: view-space depth for occlusion and CSM.
	@location(0) world_depth: vec4<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
	@location(4) @interpolate(flat) tint: vec4<f32>,
	@location(5) @interpolate(flat) emissive: vec4<f32>,
	@location(6) @interpolate(flat) rim: vec4<f32>,
	// x: rim power; y: additive flag (0.0 or 1.0); z: how wet the part is.
	@location(7) @interpolate(flat) part: vec3<f32>,
	@location(8) @interpolate(flat) ink: vec4<f32>,
	// The position in the model's own space before morphs and skinning, so
	// ink drawn on the surface stays fixed to it.
	@location(9) local: vec3<f32>,
	// Print mode: high 8 bits are flags (bit 0 flat, bit 1 cross-hatch,
	// bit 2 rim, bit 3 knockout); low 24 bits index the per-part data texel.
	@location(10) @interpolate(flat) print_meta: u32,
	// World-space MikkTSpace tangent xyz and handedness w.
	@location(11) tangent: vec4<f32>,
}

// Compact varyings for non-styled PBR draws (`!STYLES && !GROUND`): drops `ink`,
// `local`, and `print_meta` and packs flat per-instance tint/emissive/rim into
// f16 pairs, cutting Apple Silicon TBDR parameter buffer writes by 34%.
struct SlimVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) world_depth: vec4<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
	@location(4) tangent: vec4<f32>,
	@location(5) @interpolate(flat) tint_emissive: vec4<u32>,
	@location(6) @interpolate(flat) rim_params: vec4<u32>,
}

fn finish_slim(
	world: vec4<f32>,
	normal: vec3<f32>,
	tangent: vec4<f32>,
	vertex: Vertex,
	instance: SlimInstance,
) -> SlimVaryings {
	var out: SlimVaryings;
	out.clip = globals.view_projection * world;
	out.world_depth = vec4<f32>(world.xyz, -(globals.view * world).z);
	out.normal = normal;
	out.uv = vertex.uv;
	out.color = vertex.color;
	out.tangent = tangent;
	out.tint_emissive = vec4<u32>(
		pack2x16float(instance.tint.xy),
		pack2x16float(instance.tint.zw),
		pack2x16float(instance.emissive.xy),
		pack2x16float(instance.emissive.zw),
	);
	out.rim_params = vec4<u32>(
		pack2x16float(instance.rim.xy),
		pack2x16float(instance.rim.zw),
		instance.params.z,
		instance.params.w,
	);
	return out;
}

fn unpack_slim(s: SlimVaryings) -> Varyings {
	var out: Varyings;
	out.clip = s.clip;
	out.world_depth = s.world_depth;
	out.normal = s.normal;
	out.uv = s.uv;
	out.color = s.color;
	out.tint = vec4<f32>(unpack2x16float(s.tint_emissive.x), unpack2x16float(s.tint_emissive.y));
	out.emissive = vec4<f32>(unpack2x16float(s.tint_emissive.z), unpack2x16float(s.tint_emissive.w));
	out.rim = vec4<f32>(unpack2x16float(s.rim_params.x), unpack2x16float(s.rim_params.y));
	out.part = vec3<f32>(
		bitcast<f32>(s.rim_params.z),
		f32(s.rim_params.w & 1u),
		f32((s.rim_params.w >> 1u) & 255u) / 255.0,
	);
	out.ink = vec4<f32>(0.0);
	out.local = vec3<f32>(0.0);
	out.print_meta = 0u;
	out.tangent = s.tangent;
	return out;
}

// Minimal varyings for non-styled PBR meshes without normal maps, `TEXCOORD_1`,
// vertex colours, or per-instance overrides (3.5x smaller TBDR parameter buffer
// than full `Varyings`). View-space depth is reconstructed in the fragment
// shader from `world` and `globals.view` in 3 FMAs. The 4-byte flat `flags`
// scalar keeps MSAA silhouette interpolation bit-identical with `Varyings` on
// Apple Silicon.
struct CompactVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) world: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec2<f32>,
	@location(3) @interpolate(flat) flags: u32,
}

// Compact varyings for plain normal-mapped / anisotropic glTF primitives
// without `TEXCOORD_1`, vertex colours, or per-instance overrides (2.7x smaller
// TBDR parameter buffer than full `Varyings`, 1.8x smaller than `SlimVaryings`).
struct CompactNormalVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) world: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec2<f32>,
	@location(3) tangent: vec4<f32>,
	@location(4) @interpolate(flat) flags: u32,
}

fn view_depth_of(world: vec3<f32>) -> f32 {
	return -(globals.view[0].z * world.x
		+ globals.view[1].z * world.y
		+ globals.view[2].z * world.z
		+ globals.view[3].z);
}

fn finish_compact(world: vec4<f32>, normal: vec3<f32>, uv: vec2<f32>) -> CompactVaryings {
	var out: CompactVaryings;
	out.clip = globals.view_projection * world;
	out.world = world.xyz;
	out.normal = normal;
	out.uv = uv;
	out.flags = 0u;
	return out;
}

fn finish_compact_normal(
	world: vec4<f32>,
	normal: vec3<f32>,
	uv: vec2<f32>,
	tangent: vec4<f32>,
) -> CompactNormalVaryings {
	var out: CompactNormalVaryings;
	out.clip = globals.view_projection * world;
	out.world = world.xyz;
	out.normal = normal;
	out.uv = uv;
	out.tangent = tangent;
	out.flags = 0u;
	return out;
}

fn unpack_compact(c: CompactVaryings) -> Varyings {
	var out: Varyings;
	out.clip = c.clip;
	out.world_depth = vec4<f32>(c.world, view_depth_of(c.world));
	out.normal = c.normal;
	out.uv = vec4<f32>(c.uv, c.uv);
	out.color = vec4<f32>(1.0);
	out.tint = vec4<f32>(1.0);
	out.emissive = vec4<f32>(0.0, 0.0, 0.0, -1.0);
	out.rim = vec4<f32>(0.0);
	out.part = vec3<f32>(0.0, 0.0, f32(c.flags));
	out.ink = vec4<f32>(0.0);
	out.local = vec3<f32>(0.0);
	out.print_meta = 0u;
	out.tangent = vec4<f32>(0.0);
	return out;
}

fn unpack_compact_normal(c: CompactNormalVaryings) -> Varyings {
	var out: Varyings;
	out.clip = c.clip;
	out.world_depth = vec4<f32>(c.world, view_depth_of(c.world));
	out.normal = c.normal;
	out.uv = vec4<f32>(c.uv, c.uv);
	out.color = vec4<f32>(1.0);
	out.tint = vec4<f32>(1.0);
	out.emissive = vec4<f32>(0.0, 0.0, 0.0, -1.0);
	out.rim = vec4<f32>(0.0);
	out.part = vec3<f32>(0.0, 0.0, f32(c.flags));
	out.ink = vec4<f32>(0.0);
	out.local = vec3<f32>(0.0);
	out.print_meta = 0u;
	out.tangent = c.tangent;
	return out;
}

// A joint matrix, stored as the three rows of its affine part.
fn joint(first: u32, index: u32) -> mat4x4<f32> {
	let at = first + index * 3u;
	let r0 = data_texel(at);
	let r1 = data_texel(at + 1u);
	let r2 = data_texel(at + 2u);
	return transpose(mat4x4<f32>(r0, r1, r2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
}

// Blended 3x4 affine skinning matrix stored in row form, avoiding 4x4 transposes
// and skipping texture fetches for zero-weight joint slots.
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

fn skin_rows(first: u32, skin: Skin) -> SkinRows {
	var rows = SkinRows(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
	add_joint_row(first, skin.joints.x, skin.weights.x, &rows);
	add_joint_row(first, skin.joints.y, skin.weights.y, &rows);
	add_joint_row(first, skin.joints.z, skin.weights.z, &rows);
	add_joint_row(first, skin.joints.w, skin.weights.w, &rows);
	return rows;
}

fn skin_position(rows: SkinRows, position: vec3<f32>) -> vec4<f32> {
	let p = vec4<f32>(position, 1.0);
	return vec4<f32>(dot(rows.r0, p), dot(rows.r1, p), dot(rows.r2, p), 1.0);
}

fn skin_linear(rows: SkinRows) -> mat3x3<f32> {
	return mat3x3<f32>(
		vec3<f32>(rows.r0.x, rows.r1.x, rows.r2.x),
		vec3<f32>(rows.r0.y, rows.r1.y, rows.r2.y),
		vec3<f32>(rows.r0.z, rows.r1.z, rows.r2.z),
	);
}

fn morph_delta(texel: u32) -> vec4<u32> {
	return textureLoad(morphs, vec2<u32>(texel % MORPH_WIDTH, texel / MORPH_WIDTH), 0);
}

// Two directions, or a position and a normal, stored as eight halves.
fn unpack_pair(packed: vec4<u32>) -> mat2x4<f32> {
	return mat2x4<f32>(
		vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y)),
		vec4<f32>(unpack2x16float(packed.z), unpack2x16float(packed.w)),
	);
}

// Which target the header's pair at `index` is for, and its weight.
fn morph_weight(header_at: u32, index: u32) -> vec2<f32> {
	let pair = data_texel(header_at + 1u + index / 2u);
	return select(pair.xy, pair.zw, index % 2u == 1u);
}

// Adds the active morph targets' deltas. The header texel holds the
// primitive's first morph texel, its vertex count, and how many
// (target, weight) pairs follow, two to a texel. Its w is 0 unless the normals
// follow the surface: it is one more than the first texel of the slopes, or -1
// if they are with a sum. The normals of the shapes are not read then.
fn morph(header_at: u32, vertex: u32, position: ptr<function, vec3<f32>>, normal: ptr<function, vec3<f32>>) {
	if (header_at == NONE) {
		return;
	}
	let header = data_texel(header_at);
	let base = u32(header.x);
	let count = u32(header.y);
	let pairs = u32(header.z);
	for (var index = 0u; index < pairs; index += 1u) {
		let pair = morph_weight(header_at, index);
		let delta = unpack_pair(morph_delta(base + u32(pair.x) * count + vertex));
		*position += delta[0].xyz * pair.y;
		*normal += delta[1].xyz * select(0.0, pair.y, header.w == 0.0);
	}
}

// A position in the mesh's own space, measured in metres of the model's
// rest pose, which ink on the surface reads. `params`' high half carries
// `log2(units)` as a half float so quantized and large scales stay normal.
fn local_position(position: vec3<f32>, params: u32) -> vec3<f32> {
	if ((params >> 16u) == 0u) {
		return position;
	}
	return position * exp2(unpack2x16float(params).y);
}

fn finish(
	world: vec4<f32>,
	normal: vec3<f32>,
	tangent: vec4<f32>,
	vertex: Vertex,
	instance: Instance,
) -> Varyings {
	var out: Varyings;
	out.clip = globals.view_projection * world;
	out.world_depth = vec4<f32>(world.xyz, -(globals.view * world).z);
	out.normal = normal;
	out.uv = vertex.uv;
	out.color = vertex.color;
	out.tint = instance.tint;
	out.emissive = instance.emissive;
	out.rim = instance.rim;
	let is_print = globals.style.x > 1.5;
	out.part = vec3<f32>(
		select(bitcast<f32>(instance.params.z), 0.0, is_print),
		f32(instance.params.w & 1u),
		f32((instance.params.w >> 1u) & 255u) / 255.0,
	);
	out.ink = instance.ink;
	out.local = local_position(vertex.position, instance.params.w);
	out.print_meta = select(0u, instance.params.z, is_print);
	out.tangent = tangent;
	return out;
}

// The inverse transpose of `m`, up to positive scale, by cofactors;
// negated for mirrored transforms (negative determinant) so outward
// normals stay outward.
fn cofactor_matrix(m: mat3x3<f32>) -> mat3x3<f32> {
	let c0 = cross(m[1], m[2]);
	let sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	return mat3x3<f32>(c0 * sign, cross(m[2], m[0]) * sign, cross(m[0], m[1]) * sign);
}

// Normalizes vectors even at gltfpack-quantized scales (e.g. 5e-5 -> cofactor^2 ~ 1e-18)
// where a fixed 1e-12 threshold would zero out valid normals/tangents.
fn normalize_nonzero(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len_sq = dot(v, v);
	return select(fallback, v * inverseSqrt(len_sq), len_sq > 0.0);
}

fn static_vertex(vertex: Vertex, instance: Instance) -> Varyings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let world = model * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}

// How the four weights of a vertex change, from the first three: they always add
// up to one.
fn balanced(change: vec3<f32>) -> vec4<f32> {
	return vec4<f32>(change, -(change.x + change.y + change.z));
}

// Where two directions of the surface go: the vertex's tangent, and what is
// square to that and to its normal. `m` turns them as it turns the vertex. The
// slopes add what its neighbours do: how the morph targets change along each
// direction, and how the weights of its joints do. A joint that weighs more
// further on takes the surface there towards `joints`, which is how far each
// alone would take the vertex from where all of them do. See `surface.rs`.
fn moved_directions(vertex: Vertex, header_at: u32, m: mat3x3<f32>, joints: mat4x3<f32>) -> mat2x3<f32> {
	let header = data_texel(header_at);
	let count = u32(header.y);
	var u = vertex.tangent.xyz - vertex.normal * dot(vertex.normal, vertex.tangent.xyz);
	var v = cross(vertex.normal, u);
	var weights: mat2x4<f32>;
	if (header.w < 0.0) {
		// Nine numbers in a row, the last of which is where the weights have room.
		let first = u32(header.x) + vertex.index;
		let sum = unpack_pair(morph_delta(first));
		weights = unpack_pair(morph_delta(first + count));
		u += vec3<f32>(sum[0].w, sum[1].xy);
		v += vec3<f32>(sum[1].zw, weights[0].w);
	} else {
		let first = u32(header.w) - 1u + vertex.index;
		let pairs = u32(header.z);
		weights = unpack_pair(morph_delta(first));
		for (var index = 0u; index < pairs; index += 1u) {
			let pair = morph_weight(header_at, index);
			let change = unpack_pair(morph_delta(first + (1u + u32(pair.x)) * count));
			u += change[0].xyz * pair.y;
			v += change[1].xyz * pair.y;
		}
	}
	return mat2x3<f32>(m * u + joints * balanced(weights[0].xyz), m * v + joints * balanced(weights[1].xyz));
}

fn static_vertex_slim(vertex: Vertex, instance: SlimInstance) -> SlimVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let world = model * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish_slim(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}

fn skinned_vertex_slim(vertex: Vertex, skin: Skin, instance: SlimInstance) -> SlimVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let rows = skin_rows(first, skin);
	let world = skin_position(rows, position);
	let m = skin_linear(rows);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	var moved_n = vec3<f32>(0.0);
	var moved_t = vec3<f32>(0.0);
	if ((instance.params.w & FOLLOWS_SURFACE) != 0u) {
		let p = vec4<f32>(position, 1.0);
		let joints = mat4x3<f32>(
			(joint(first, skin.joints.x) * p - world).xyz,
			(joint(first, skin.joints.y) * p - world).xyz,
			(joint(first, skin.joints.z) * p - world).xyz,
			(joint(first, skin.joints.w) * p - world).xyz,
		);
		let directions = moved_directions(vertex, instance.params.y, m, joints);
		moved_n = cross(directions[0], directions[1]) * det_sign;
		moved_t = directions[0];
	} else {
		let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
		moved_n = cofactor * normal;
		moved_t = m * vertex.tangent.xyz;
	}
	let world_n = normalize_nonzero(moved_n, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(moved_t, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish_slim(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}

fn static_vertex_compact(vertex: CompactVertex, instance: CompactInstance) -> CompactVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let world = model * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	return finish_compact(world, world_n, vertex.uv);
}

fn skinned_vertex_compact(vertex: CompactVertex, skin: Skin, instance: CompactInstance) -> CompactVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let rows = skin_rows(instance.params.x, skin);
	let world = skin_position(rows, position);
	let m = skin_linear(rows);
	let world_n = normalize_nonzero(cofactor_matrix(m) * normal, vec3<f32>(0.0, 1.0, 0.0));
	return finish_compact(world, world_n, vertex.uv);
}

fn static_vertex_compact_normal(
	vertex: CompactNormalVertex,
	instance: CompactInstance,
) -> CompactNormalVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let world = model * vec4<f32>(position, 1.0);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish_compact_normal(world, world_n, vertex.uv, vec4<f32>(world_t, handedness));
}

fn skinned_vertex_compact_normal(
	vertex: CompactNormalVertex,
	skin: Skin,
	instance: CompactInstance,
) -> CompactNormalVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let rows = skin_rows(instance.params.x, skin);
	let world = skin_position(rows, position);
	let m = skin_linear(rows);
	let c0 = cross(m[1], m[2]);
	let det_sign = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	let cofactor = mat3x3<f32>(c0 * det_sign, cross(m[2], m[0]) * det_sign, cross(m[0], m[1]) * det_sign);
	let world_n = normalize_nonzero(cofactor * normal, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(m * vertex.tangent.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish_compact_normal(world, world_n, vertex.uv, vec4<f32>(world_t, handedness));
}

fn skinned_vertex(vertex: Vertex, skin: Skin, instance: Instance) -> Varyings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let rows = skin_rows(first, skin);
	let world = skin_position(rows, position);
	let m = skin_linear(rows);
	let det_sign = select(1.0, -1.0, dot(m[0], cross(m[1], m[2])) < 0.0);
	var moved_n = vec3<f32>(0.0);
	var moved_t = vec3<f32>(0.0);
	if ((instance.params.w & FOLLOWS_SURFACE) != 0u) {
		let p = vec4<f32>(position, 1.0);
		let joints = mat4x3<f32>(
			(joint(first, skin.joints.x) * p - world).xyz,
			(joint(first, skin.joints.y) * p - world).xyz,
			(joint(first, skin.joints.z) * p - world).xyz,
			(joint(first, skin.joints.w) * p - world).xyz,
		);
		let directions = moved_directions(vertex, instance.params.y, m, joints);
		moved_n = cross(directions[0], directions[1]) * det_sign;
		moved_t = directions[0];
	} else {
		moved_n = cofactor_matrix(m) * normal;
		moved_t = m * vertex.tangent.xyz;
	}
	let world_n = normalize_nonzero(moved_n, vec3<f32>(0.0, 1.0, 0.0));
	let world_t = normalize_nonzero(moved_t, vec3<f32>(1.0, 0.0, 0.0));
	let handedness = select(1.0, -1.0, vertex.tangent.w < 0.0) * det_sign;
	return finish(world, world_n, vec4<f32>(world_t, handedness), vertex, instance);
}
