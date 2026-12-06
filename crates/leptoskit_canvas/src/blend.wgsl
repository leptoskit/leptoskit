// Programmable W3C / CSS separable and non-separable HSL blend modes.
// Pure uniform + 2D texture bindings (zero storage buffers) for universal
// Metal, Vulkan, Direct3D 12, and WebGL2 / GLES 3.0 portability.

struct BlendUniforms {
	// Target viewport (w, h) and origin (ox, oy) in canvas device pixels.
	viewport_origin: vec4<f32>,
	// Layer bounds (lx, ly, lw, lh) in canvas device pixels.
	bounds: vec4<f32>,
	// (opacity, blend_mode_code, srgb, unused)
	params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> blend_u: BlendUniforms;
@group(0) @binding(1) var blend_src: texture_2d<f32>;
@group(0) @binding(2) var blend_dst: texture_2d<f32>;

struct BlendOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) src_px: vec2<f32>,
	@location(1) dst_px: vec2<f32>,
};

@vertex
fn vs_blend(@builtin(vertex_index) vi: u32) -> BlendOut {
	let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
	let screen = blend_u.bounds.xy + blend_u.bounds.zw * corner;
	let local = screen - blend_u.viewport_origin.zw;
	var o: BlendOut;
	o.pos = vec4<f32>(
		local.x / blend_u.viewport_origin.x * 2.0 - 1.0,
		1.0 - local.y / blend_u.viewport_origin.y * 2.0,
		0.0,
		1.0,
	);
	o.src_px = blend_u.bounds.zw * corner;
	o.dst_px = local;
	return o;
}

fn w3c_lum(c: vec3<f32>) -> f32 {
	return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b;
}

fn w3c_clip_color(c_in: vec3<f32>) -> vec3<f32> {
	var c = c_in;
	let l = w3c_lum(c);
	let n = min(c.r, min(c.g, c.b));
	let x = max(c.r, max(c.g, c.b));
	if (n < 0.0) {
		c = vec3<f32>(l) + ((c - vec3<f32>(l)) * l) / max(l - n, 1e-5);
	}
	if (x > 1.0) {
		c = vec3<f32>(l) + ((c - vec3<f32>(l)) * (1.0 - l)) / max(x - l, 1e-5);
	}
	return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn w3c_set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
	let d = l - w3c_lum(c);
	return w3c_clip_color(c + vec3<f32>(d));
}

fn w3c_sat(c: vec3<f32>) -> f32 {
	return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
}

fn w3c_set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
	let cmin = min(c.r, min(c.g, c.b));
	let cmax = max(c.r, max(c.g, c.b));
	let delta = cmax - cmin;
	if (delta <= 1e-5) {
		return vec3<f32>(0.0);
	}
	return ((c - vec3<f32>(cmin)) / delta) * s;
}

fn blend_channel_soft_light(cb: f32, cs: f32) -> f32 {
	if (cs <= 0.5) {
		return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
	}
	let d = select(sqrt(max(cb, 0.0)), ((16.0 * cb - 12.0) * cb + 4.0) * cb, cb <= 0.25);
	return cb + (2.0 * cs - 1.0) * (d - cb);
}

fn blend_channel_dodge(cb: f32, cs: f32) -> f32 {
	if (cb <= 0.0) {
		return 0.0;
	}
	if (cs >= 1.0) {
		return 1.0;
	}
	return min(1.0, cb / max(1.0 - cs, 1e-5));
}

fn blend_channel_burn(cb: f32, cs: f32) -> f32 {
	if (cb >= 1.0) {
		return 1.0;
	}
	if (cs <= 0.0) {
		return 0.0;
	}
	return 1.0 - min(1.0, (1.0 - cb) / max(cs, 1e-5));
}

fn apply_w3c_blend(cb: vec3<f32>, cs: vec3<f32>, mode: u32) -> vec3<f32> {
	if (mode == 0u) {
		return cb * cs;
	}
	if (mode == 1u) {
		return cb + cs - cb * cs;
	}
	if (mode == 2u) {
		return select(1.0 - 2.0 * (1.0 - cb) * (1.0 - cs), 2.0 * cb * cs, cb <= vec3<f32>(0.5));
	}
	if (mode == 3u) {
		return min(cb, cs);
	}
	if (mode == 4u) {
		return max(cb, cs);
	}
	if (mode == 5u) {
		return vec3<f32>(
			blend_channel_dodge(cb.r, cs.r),
			blend_channel_dodge(cb.g, cs.g),
			blend_channel_dodge(cb.b, cs.b),
		);
	}
	if (mode == 6u) {
		return vec3<f32>(
			blend_channel_burn(cb.r, cs.r),
			blend_channel_burn(cb.g, cs.g),
			blend_channel_burn(cb.b, cs.b),
		);
	}
	if (mode == 7u) {
		return select(1.0 - 2.0 * (1.0 - cb) * (1.0 - cs), 2.0 * cb * cs, cs <= vec3<f32>(0.5));
	}
	if (mode == 8u) {
		return vec3<f32>(
			blend_channel_soft_light(cb.r, cs.r),
			blend_channel_soft_light(cb.g, cs.g),
			blend_channel_soft_light(cb.b, cs.b),
		);
	}
	if (mode == 9u) {
		return abs(cb - cs);
	}
	if (mode == 10u) {
		return cb + cs - 2.0 * cb * cs;
	}
	if (mode == 11u) {
		return w3c_set_lum(w3c_set_sat(cs, w3c_sat(cb)), w3c_lum(cb));
	}
	if (mode == 12u) {
		return w3c_set_lum(w3c_set_sat(cb, w3c_sat(cs)), w3c_lum(cb));
	}
	if (mode == 13u) {
		return w3c_set_lum(cs, w3c_lum(cb));
	}
	return w3c_set_lum(cb, w3c_lum(cs));
}

@fragment
fn fs_blend(i: BlendOut) -> @location(0) vec4<f32> {
	let src_dims = vec2<i32>(textureDimensions(blend_src));
	let dst_dims = vec2<i32>(textureDimensions(blend_dst));
	let src_c = clamp(vec2<i32>(floor(i.src_px)), vec2<i32>(0), src_dims - vec2<i32>(1));
	let dst_c = clamp(vec2<i32>(floor(i.dst_px)), vec2<i32>(0), dst_dims - vec2<i32>(1));
	let src_p = textureLoad(blend_src, src_c, 0) * blend_u.params.x;
	let dst_p = textureLoad(blend_dst, dst_c, 0);

	let a_s = clamp(src_p.a, 0.0, 1.0);
	let a_b = clamp(dst_p.a, 0.0, 1.0);
	let c_s = select(vec3<f32>(0.0), clamp(src_p.rgb / max(a_s, 1e-5), vec3<f32>(0.0), vec3<f32>(1.0)), a_s > 1e-5);
	let c_b = select(vec3<f32>(0.0), clamp(dst_p.rgb / max(a_b, 1e-5), vec3<f32>(0.0), vec3<f32>(1.0)), a_b > 1e-5);

	let mode = u32(blend_u.params.y + 0.5);
	let blended = apply_w3c_blend(c_b, c_s, mode);
	let out_rgb = (1.0 - a_b) * src_p.rgb + (1.0 - a_s) * dst_p.rgb + a_s * a_b * blended;
	let out_a = a_s + a_b - a_s * a_b;
	return vec4<f32>(out_rgb, out_a);
}
