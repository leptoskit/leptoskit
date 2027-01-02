// GPU Compute Skinning (4-bone and 8-bone: JOINTS_0/1 + WEIGHTS_0/1)
// and Morph Target Pre-Pass on `RenderTier::Modern`.
//
// Deforms each animated primitive's positions, normals, and `MikkTSpace`
// tangents ONCE per frame into a storage/vertex buffer reused by CSM shadow
// cascades, depth-first prepass, main Forward+ PBR pass, and TAA motion pass.

const NONE: u32 = 0xffffffffu;
const DATA_WIDTH: u32 = 1024u;
const MORPH_WIDTH: u32 = 2048u;

struct SkinDispatchParams {
	// x: vertex_count; y: base_vertex; z: skin_base; w: joints_texel
	counts: vec4<u32>,
	// x: morph_header_texel; y: output_base_vertex;
	// z: flags (bit 0 = skinned, bit 1 = 8-bone storage); w: pad
	extra: vec4<u32>,
}

// Mirrors Rust `Vertex` (48 bytes = 12 u32 words) via raw u32 words for tight
// 4-byte alignment matching `wgpu::VertexBufferLayout` with zero padding drift.
// Words:
//   0..2: position.xyz (f32)
//   3..5: normal.xyz (f32)
//   6..9: uv.xyzw (f32)
//   10:   color (unorm8x4 packed u32)
//   11:   tangent (snorm8x4 packed u32)
struct RawVertex {
	w0: u32,
	w1: u32,
	w2: u32,
	w3: u32,
	w4: u32,
	w5: u32,
	w6: u32,
	w7: u32,
	w8: u32,
	w9: u32,
	w10: u32,
	w11: u32,
}

@group(0) @binding(0) var<uniform> params: SkinDispatchParams;
@group(0) @binding(1) var<storage, read> src_vertices: array<RawVertex>;
// 1 vec4<u32> (16 B) per vertex for 4-bone `SkinVertex`, or 2 vec4<u32> (32 B)
// per vertex for 8-bone `SkinVertex8`.
@group(0) @binding(2) var<storage, read> skin_words: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> dst_vertices: array<RawVertex>;
@group(0) @binding(4) var data_tex: texture_2d<f32>;
@group(0) @binding(5) var morphs_tex: texture_2d<u32>;
@group(0) @binding(6) var<storage, read> jobs: array<SkinDispatchParams>;

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data_tex, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

struct SkinRows {
	r0: vec4<f32>,
	r1: vec4<f32>,
	r2: vec4<f32>,
}

fn morph_delta(texel: u32) -> vec4<u32> {
	return textureLoad(morphs_tex, vec2<u32>(texel % MORPH_WIDTH, texel / MORPH_WIDTH), 0);
}

fn cofactor_mat3(m: mat3x3<f32>) -> mat3x3<f32> {
	let c0 = cross(m[1], m[2]);
	let s = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	return mat3x3<f32>(c0 * s, cross(m[2], m[0]) * s, cross(m[0], m[1]) * s);
}

// Matches `normalize_nonzero` in `shader/vertex.wgsl` so gltfpack-quantized
// meshes (tiny scales where cofactor^2 ~ 1e-18) preserve valid normals.
fn safe_norm(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len2 = dot(v, v);
	return select(fallback, v * inverseSqrt(len2), len2 > 0.0);
}

fn unpack_snorm8x4(packed: u32) -> vec4<f32> {
	let b0 = f32(bitcast<i32>(packed << 24u) >> 24) / 127.0;
	let b1 = f32(bitcast<i32>(packed << 16u) >> 24) / 127.0;
	let b2 = f32(bitcast<i32>(packed << 8u) >> 24) / 127.0;
	let b3 = f32(bitcast<i32>(packed) >> 24) / 127.0;
	return clamp(vec4<f32>(b0, b1, b2, b3), vec4<f32>(-1.0), vec4<f32>(1.0));
}

fn pack_snorm8x4(v: vec4<f32>) -> u32 {
	let c = clamp(v, vec4<f32>(-1.0), vec4<f32>(1.0)) * 127.0;
	let b0 = u32(i32(round(c.x))) & 0xffu;
	let b1 = u32(i32(round(c.y))) & 0xffu;
	let b2 = u32(i32(round(c.z))) & 0xffu;
	let b3 = u32(i32(round(c.w))) & 0xffu;
	return b0 | (b1 << 8u) | (b2 << 16u) | (b3 << 24u);
}

fn accumulate_joint(first: u32, j: u32, w: f32, rows: ptr<function, SkinRows>) {
	if (w > 0.0) {
		let at = first + j * 3u;
		(*rows).r0 += data_texel(at) * w;
		(*rows).r1 += data_texel(at + 1u) * w;
		(*rows).r2 += data_texel(at + 2u) * w;
	}
}

fn accumulate_group4(first: u32, packed: vec4<u32>, rows: ptr<function, SkinRows>) {
	accumulate_joint(first, packed.x & 0xffffu, f32(packed.z & 0xffffu) / 65535.0, rows);
	accumulate_joint(first, packed.x >> 16u, f32(packed.z >> 16u) / 65535.0, rows);
	accumulate_joint(first, packed.y & 0xffffu, f32(packed.w & 0xffffu) / 65535.0, rows);
	accumulate_joint(first, packed.y >> 16u, f32(packed.w >> 16u) / 65535.0, rows);
}

fn deform_vertex(job: SkinDispatchParams, local_v: u32) {
	if (local_v >= job.counts.x) {
		return;
	}
	let src_idx = job.counts.y + local_v;
	let dst_idx = job.extra.y + local_v;
	var v = src_vertices[src_idx];

	var pos = vec3<f32>(bitcast<f32>(v.w0), bitcast<f32>(v.w1), bitcast<f32>(v.w2));
	var norm = vec3<f32>(bitcast<f32>(v.w3), bitcast<f32>(v.w4), bitcast<f32>(v.w5));
	let tan_unpacked = unpack_snorm8x4(v.w11);
	var tan_dir = safe_norm(tan_unpacked.xyz, vec3<f32>(1.0, 0.0, 0.0));
	var tan_sign = select(1.0, -1.0, tan_unpacked.w < 0.0);

	// 1. Morph targets.
	let morph_header = job.extra.x;
	if (morph_header != NONE) {
		let hdr = data_texel(morph_header);
		let base = u32(hdr.x);
		let vcount = u32(hdr.y);
		let pairs = u32(hdr.z);
		for (var i = 0u; i < pairs; i += 1u) {
			let pair = data_texel(morph_header + 1u + i / 2u);
			let target_idx = select(u32(pair.x), u32(pair.z), i % 2u == 1u);
			let weight = select(pair.y, pair.w, i % 2u == 1u);
			let packed = morph_delta(base + target_idx * vcount + local_v);
			let p_xy = unpack2x16float(packed.x);
			let p_z = unpack2x16float(packed.y).x;
			let n_xy = unpack2x16float(packed.z);
			let n_z = unpack2x16float(packed.w).x;
			pos += vec3<f32>(p_xy, p_z) * weight;
			norm += vec3<f32>(n_xy, n_z) * weight;
		}
	}

	// 2. 4-bone or 8-bone skinning.
	if ((job.extra.z & 1u) != 0u) {
		let skin_idx = job.counts.z + local_v;
		let first = job.counts.w;
		var rows = SkinRows(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
		if ((job.extra.z & 2u) != 0u) {
			let base = skin_idx * 2u;
			accumulate_group4(first, skin_words[base], &rows);
			accumulate_group4(first, skin_words[base + 1u], &rows);
		} else {
			accumulate_group4(first, skin_words[skin_idx], &rows);
		}

		let p4 = vec4<f32>(pos, 1.0);
		pos = vec3<f32>(dot(rows.r0, p4), dot(rows.r1, p4), dot(rows.r2, p4));
		let lin = mat3x3<f32>(
			vec3<f32>(rows.r0.x, rows.r1.x, rows.r2.x),
			vec3<f32>(rows.r0.y, rows.r1.y, rows.r2.y),
			vec3<f32>(rows.r0.z, rows.r1.z, rows.r2.z),
		);
		let c0 = cross(lin[1], lin[2]);
		let det_sign = select(1.0, -1.0, dot(lin[0], c0) < 0.0);
		let cof = mat3x3<f32>(c0 * det_sign, cross(lin[2], lin[0]) * det_sign, cross(lin[0], lin[1]) * det_sign);
		norm = safe_norm(cof * norm, vec3<f32>(0.0, 1.0, 0.0));
		tan_dir = safe_norm(lin * tan_dir, vec3<f32>(1.0, 0.0, 0.0));
		// Re-orthogonalize tangent against deformed normal and flip handedness on mirrored skins.
		tan_dir = safe_norm(tan_dir - norm * dot(norm, tan_dir), vec3<f32>(1.0, 0.0, 0.0));
		tan_sign *= det_sign;
	} else {
		norm = safe_norm(norm, vec3<f32>(0.0, 1.0, 0.0));
	}

	v.w0 = bitcast<u32>(pos.x);
	v.w1 = bitcast<u32>(pos.y);
	v.w2 = bitcast<u32>(pos.z);
	v.w3 = bitcast<u32>(norm.x);
	v.w4 = bitcast<u32>(norm.y);
	v.w5 = bitcast<u32>(norm.z);
	v.w11 = pack_snorm8x4(vec4<f32>(tan_dir, tan_sign));
	dst_vertices[dst_idx] = v;
}

@compute @workgroup_size(64, 1, 1)
fn cs_skin_and_morph(@builtin(global_invocation_id) gid: vec3<u32>) {
	deform_vertex(params, gid.x);
}

@compute @workgroup_size(64, 1, 1)
fn cs_skin_batch(@builtin(global_invocation_id) gid: vec3<u32>) {
	let job = jobs[params.counts.x + gid.y];
	deform_vertex(job, gid.x);
}
