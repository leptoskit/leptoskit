// GPU Compute Skinning (up to 8 bones per vertex: JOINTS_0/1 + WEIGHTS_0/1)
// and Morph Target Pre-Pass on `RenderTier::Modern`.
//
// Deforms each animated primitive's positions, normals, and tangents ONCE per
// frame into a storage/vertex buffer reused by CSM shadow cascades, the main
// PBR pass, and ink outlines — eliminating 3x redundant vertex re-skinning.

const NONE: u32 = 0xffffffffu;
const DATA_WIDTH: u32 = 1024u;
const MORPH_WIDTH: u32 = 2048u;

struct SkinDispatchParams {
	// x: vertex_count; y: base_vertex; z: skin_base; w: joints_texel
	counts: vec4<u32>,
	// x: morph_header_texel; y: output_base_vertex; z: flags (bit 0 = skinned); w: pad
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

// Mirrors Rust `SkinVertex8` (32 bytes = 8 u32 words):
//   joints0: 4 × u16 packed in 2 × u32
//   weights0: 4 × unorm16 packed in 2 × u32
//   joints1: 4 × u16 packed in 2 × u32
//   weights1: 4 × unorm16 packed in 2 × u32
struct RawSkin8 {
	j0_01: u32,
	j0_23: u32,
	w0_01: u32,
	w0_23: u32,
	j1_01: u32,
	j1_23: u32,
	w1_01: u32,
	w1_23: u32,
}

@group(0) @binding(0) var<uniform> params: SkinDispatchParams;
@group(0) @binding(1) var<storage, read> src_vertices: array<RawVertex>;
@group(0) @binding(2) var<storage, read> skin8: array<RawSkin8>;
@group(0) @binding(3) var<storage, read_write> dst_vertices: array<RawVertex>;
@group(0) @binding(4) var data_tex: texture_2d<f32>;
@group(0) @binding(5) var morphs_tex: texture_2d<u32>;

fn data_texel(index: u32) -> vec4<f32> {
	return textureLoad(data_tex, vec2<u32>(index % DATA_WIDTH, index / DATA_WIDTH), 0);
}

fn joint_mat(first: u32, index: u32) -> mat4x4<f32> {
	let at = first + index * 3u;
	let r0 = data_texel(at);
	let r1 = data_texel(at + 1u);
	let r2 = data_texel(at + 2u);
	return transpose(mat4x4<f32>(r0, r1, r2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
}

fn morph_delta(texel: u32) -> vec4<u32> {
	return textureLoad(morphs_tex, vec2<u32>(texel % MORPH_WIDTH, texel / MORPH_WIDTH), 0);
}

fn cofactor_mat3(m: mat3x3<f32>) -> mat3x3<f32> {
	let c0 = cross(m[1], m[2]);
	let s = select(1.0, -1.0, dot(m[0], c0) < 0.0);
	return mat3x3<f32>(c0 * s, cross(m[2], m[0]) * s, cross(m[0], m[1]) * s);
}

fn safe_norm(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
	let len2 = dot(v, v);
	if (len2 > 1.0e-12) {
		return v * inverseSqrt(len2);
	}
	return fallback;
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

fn accumulate_joint(first: u32, j: u32, w: f32, acc: ptr<function, mat4x4<f32>>) {
	if (w > 0.0) {
		*acc = *acc + joint_mat(first, j) * w;
	}
}

@compute @workgroup_size(64, 1, 1)
fn cs_skin_and_morph(@builtin(global_invocation_id) gid: vec3<u32>) {
	let local_v = gid.x;
	if (local_v >= params.counts.x) {
		return;
	}
	let src_idx = params.counts.y + local_v;
	let dst_idx = params.extra.y + local_v;
	var v = src_vertices[src_idx];

	var pos = vec3<f32>(bitcast<f32>(v.w0), bitcast<f32>(v.w1), bitcast<f32>(v.w2));
	var norm = vec3<f32>(bitcast<f32>(v.w3), bitcast<f32>(v.w4), bitcast<f32>(v.w5));
	let tan_unpacked = unpack_snorm8x4(v.w11);
	var tan_dir = safe_norm(tan_unpacked.xyz, vec3<f32>(1.0, 0.0, 0.0));
	let tan_sign = select(1.0, -1.0, tan_unpacked.w < 0.0);

	// 1. Morph targets.
	let morph_header = params.extra.x;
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

	// 2. 8-bone skinning (JOINTS_0/WEIGHTS_0 + JOINTS_1/WEIGHTS_1).
	if ((params.extra.z & 1u) != 0u) {
		let s = skin8[params.counts.z + local_v];
		let first = params.counts.w;
		let inv_u16 = 1.0 / 65535.0;

		var skin_m = mat4x4<f32>(
			vec4<f32>(0.0),
			vec4<f32>(0.0),
			vec4<f32>(0.0),
			vec4<f32>(0.0),
		);
		accumulate_joint(first, s.j0_01 & 0xffffu, f32(s.w0_01 & 0xffffu) * inv_u16, &skin_m);
		accumulate_joint(first, s.j0_01 >> 16u, f32(s.w0_01 >> 16u) * inv_u16, &skin_m);
		accumulate_joint(first, s.j0_23 & 0xffffu, f32(s.w0_23 & 0xffffu) * inv_u16, &skin_m);
		accumulate_joint(first, s.j0_23 >> 16u, f32(s.w0_23 >> 16u) * inv_u16, &skin_m);
		accumulate_joint(first, s.j1_01 & 0xffffu, f32(s.w1_01 & 0xffffu) * inv_u16, &skin_m);
		accumulate_joint(first, s.j1_01 >> 16u, f32(s.w1_01 >> 16u) * inv_u16, &skin_m);
		accumulate_joint(first, s.j1_23 & 0xffffu, f32(s.w1_23 & 0xffffu) * inv_u16, &skin_m);
		accumulate_joint(first, s.j1_23 >> 16u, f32(s.w1_23 >> 16u) * inv_u16, &skin_m);

		pos = (skin_m * vec4<f32>(pos, 1.0)).xyz;
		let lin = mat3x3<f32>(skin_m[0].xyz, skin_m[1].xyz, skin_m[2].xyz);
		norm = safe_norm(cofactor_mat3(lin) * norm, vec3<f32>(0.0, 1.0, 0.0));
		tan_dir = safe_norm(lin * tan_dir, vec3<f32>(1.0, 0.0, 0.0));
		// Re-orthogonalize tangent against deformed normal.
		tan_dir = safe_norm(tan_dir - norm * dot(norm, tan_dir), vec3<f32>(1.0, 0.0, 0.0));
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
