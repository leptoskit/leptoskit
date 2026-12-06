// The leptoskit canvas shaders: instanced quads that shade rounded rectangles,
// borders, and box shadows analytically from signed distances, triangle meshes
// for tessellated paths and Coons mesh gradients, textured image/pattern quads
// (nearest, linear, and Catmull-Rom bicubic), stencil-only meshes for rounded
// or arbitrary clips, and a bounded quad that blends a finished layer into its
// parent.
//
// All paint records live in an Rgba32Float 2D texture read via `textureLoad`
// (zero storage buffers), translating cleanly to Metal, SPIR-V, HLSL, and
// GLSL ES 3.0 (WebGL2 / OpenGL ES 3.0).
//
// `sd_rounded`, `gaussian`, `erf2`, `shadow_x`, and `shadow` are adapted from
// Rune's uber shader (crates/rune/src/shader.wgsl and clip.wgsl), MIT license
// Copyright (c) 2026 Anomaly.

struct Globals {
	// Active render-pass region size in device pixels.
	viewport: vec2<f32>,
	// Pixel origin of the active render-pass region in canvas device pixels.
	origin: vec2<f32>,
	// 1.0 when drawing to an sRGB render target, 0.0 otherwise.
	srgb: f32,
	pad0: f32,
	pad1: f32,
	pad2: f32,
};

// Paint records are packed into an Rgba32Float 2D texture, 4 texels per paint,
// 64 paints (256 texels) per row:
//   texel 0 (header): (kind, ramp_row, tile_mode, has_xform)
//     kind: 0=solid, 1=linear, 2=radial, 3=two-point focal radial, 4=sweep
//     tile_mode: 0=clamp, 1=repeat, 2=mirror, 3=decal
//   texel 1 (color / inv_m0): solid RGBA OR inverse paint affine (a, b, c, d)
//   texel 2 (geom):
//     linear: (start.x, start.y, dx/len², dy/len²)
//     radial: (center.x, center.y, 1/r, 0)
//     two-point radial (shifted so start_center is origin): (dc.x, dc.y, r0, r1)
//     sweep: (center.x, center.y, start_angle, inv_span)
//   texel 3 (extra): (inv_e, inv_f, 0, 0)
const PAINTS_PER_ROW: u32 = 64u;
const PAINT_TEXELS: u32 = 4u;
const TAU: f32 = 6.28318530718;

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var paints: texture_2d<f32>;
@group(0) @binding(2) var ramps: texture_2d<f32>;
@group(0) @binding(3) var ramp_sampler: sampler;

fn to_clip(screen: vec2<f32>) -> vec4<f32> {
	let p = screen - g.origin;
	return vec4<f32>(p.x / g.viewport.x * 2.0 - 1.0, 1.0 - p.y / g.viewport.y * 2.0, 0.0, 1.0);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
	return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
	let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
	return select(1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055, clamped * 12.92, clamped <= vec3<f32>(0.0031308));
}

fn output(c: vec4<f32>) -> vec4<f32> {
	if (g.srgb < 0.5 || c.a <= 0.0) {
		return c;
	}
	return vec4<f32>(srgb_to_linear(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0))) * c.a, c.a);
}

// Interleaved gradient noise for smooth 8-bit gradient dithering (±0.5/255).
fn dither_gradient(c: vec4<f32>, frag_xy: vec2<f32>) -> vec4<f32> {
	if (c.a <= 0.0) {
		return c;
	}
	let n = fract(52.9829189 * fract(dot(frag_xy, vec2<f32>(0.06711056, 0.00583715))));
	let delta = (n - 0.5) / 255.0;
	return vec4<f32>(clamp(c.rgb + vec3<f32>(delta * c.a), vec3<f32>(0.0), vec3<f32>(c.a)), c.a);
}

fn tile_coord(t: f32, mode: u32) -> f32 {
	if (mode == 1u) {
		return t - floor(t);
	}
	if (mode == 2u) {
		let m = t - 2.0 * floor(t * 0.5);
		return select(2.0 - m, m, m <= 1.0);
	}
	return clamp(t, 0.0, 1.0);
}

fn paint_output(id: u32, p_in: vec2<f32>, frag_xy: vec2<f32>) -> vec4<f32> {
	let base_x = i32((id & (PAINTS_PER_ROW - 1u)) * PAINT_TEXELS);
	let row_y = i32(id / PAINTS_PER_ROW);
	let header = textureLoad(paints, vec2<i32>(base_x, row_y), 0);
	let kind = u32(header.x + 0.5);
	if (kind == 5u) {
		let c = textureLoad(paints, vec2<i32>(base_x + 1, row_y), 0);
		if (g.srgb >= 0.5 || c.a <= 0.0) {
			return c;
		}
		return vec4<f32>(linear_to_srgb(c.rgb / c.a) * c.a, c.a);
	}
	return output(paint(id, p_in, frag_xy));
}

fn paint(id: u32, p_in: vec2<f32>, frag_xy: vec2<f32>) -> vec4<f32> {
	let base_x = i32((id & (PAINTS_PER_ROW - 1u)) * PAINT_TEXELS);
	let row_y = i32(id / PAINTS_PER_ROW);
	let header = textureLoad(paints, vec2<i32>(base_x, row_y), 0);
	let kind = u32(header.x + 0.5);
	if (kind == 0u) {
		return textureLoad(paints, vec2<i32>(base_x + 1, row_y), 0);
	}
	var p = p_in;
	if (header.w > 0.5) {
		let m0 = textureLoad(paints, vec2<i32>(base_x + 1, row_y), 0);
		let tr = textureLoad(paints, vec2<i32>(base_x + 3, row_y), 0);
		p = vec2<f32>(
			m0.x * p_in.x + m0.z * p_in.y + tr.x,
			m0.y * p_in.x + m0.w * p_in.y + tr.y,
		);
	}
	let geom = textureLoad(paints, vec2<i32>(base_x + 2, row_y), 0);
	let tile_mode = u32(header.z + 0.5);
	var t: f32 = 0.0;
	var valid: bool = true;

	if (kind == 1u) {
		t = dot(p - geom.xy, geom.zw);
	} else if (kind == 2u) {
		t = length(p - geom.xy) * geom.z;
	} else if (kind == 3u) {
		// Two-point focal radial gradient in start_center-shifted space.
		// Solve |p - t*dc|^2 = (r0 + t*dr)^2.
		let dc = geom.xy;
		let r0 = geom.z;
		let dr = geom.w - r0;
		let a = dot(dc, dc) - dr * dr;
		let b = dot(p, dc) + r0 * dr;
		let c = dot(p, p) - r0 * r0;
		if (abs(a) < 1e-6) {
			if (abs(b) < 1e-6) {
				valid = false;
			} else {
				t = 0.5 * c / b;
				if (r0 + t * dr < 0.0) {
					valid = false;
				}
			}
		} else {
			let disc = b * b - a * c;
			if (disc < 0.0) {
				valid = false;
			} else {
				let s = sqrt(disc);
				let t1 = (b + s) / a;
				let t2 = (b - s) / a;
				let r1_ok = (r0 + t1 * dr) >= 0.0;
				let r2_ok = (r0 + t2 * dr) >= 0.0;
				if (r1_ok && r2_ok) {
					t = max(t1, t2);
				} else if (r1_ok) {
					t = t1;
				} else if (r2_ok) {
					t = t2;
				} else {
					valid = false;
				}
			}
		}
	} else {
		// Sweep / conic gradient around geom.xy from geom.z with inv_span geom.w.
		let delta = p - geom.xy;
		var angle = atan2(delta.y, delta.x) - geom.z;
		angle = angle - floor(angle / TAU) * TAU;
		t = angle * geom.w;
	}

	if (!valid || (tile_mode == 3u && (t < 0.0 || t > 1.0))) {
		return vec4<f32>(0.0);
	}
	let tiled = tile_coord(t, tile_mode);
	let u = (tiled * 255.0 + 0.5) / 256.0;
	let v = (header.y + 0.5) / f32(textureDimensions(ramps).y);
	let sampled = textureSampleLevel(ramps, ramp_sampler, vec2<f32>(u, v), 0.0);
	return dither_gradient(sampled, frag_xy);
}

// Signed distance from `p` (relative to the centre) to a rounded rectangle
// with half-size `half`; radii run top-left, top-right, bottom-right,
// bottom-left with y down.
fn sd_rounded(p: vec2<f32>, half: vec2<f32>, radii: vec4<f32>) -> f32 {
	var r: f32;
	if (p.x > 0.0) {
		r = select(radii.y, radii.z, p.y > 0.0);
	} else {
		r = select(radii.x, radii.w, p.y > 0.0);
	}
	r = min(r, min(half.x, half.y));
	let q = abs(p) - half + vec2<f32>(r);
	return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

// Evan Wallace's analytic rounded-box shadow: exact along x, 4 samples along y.
fn gaussian(x: f32, sigma: f32) -> f32 {
	return exp(-(x * x) / (2.0 * sigma * sigma)) / (sqrt(2.0 * 3.14159265) * sigma);
}

fn erf2(x: vec2<f32>) -> vec2<f32> {
	let s = sign(x);
	let a = abs(x);
	var r = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
	r = r * r;
	return s - s / (r * r);
}

fn shadow_x(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
	let delta = min(half.y - corner - abs(y), 0.0);
	let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
	let integral = 0.5 + 0.5 * erf2((x + vec2<f32>(-curved, curved)) * (sqrt(0.5) / sigma));
	return integral.y - integral.x;
}

const SHADOW_INSIDE: f32 = 0.99863125;

fn shadow(p: vec2<f32>, half: vec2<f32>, sigma: f32, corner: f32) -> f32 {
	if (abs(p.x) <= half.x - 6.0 * sigma && abs(p.y) <= half.y - corner - 6.0 * sigma) {
		return SHADOW_INSIDE;
	}
	let lo = p.y - half.y;
	let hi = p.y + half.y;
	let start = clamp(-3.0 * sigma, lo, hi);
	let end = clamp(3.0 * sigma, lo, hi);
	let step = (end - start) / 4.0;
	var y = start + step * 0.5;
	var v = 0.0;
	for (var i = 0; i < 4; i = i + 1) {
		v = v + shadow_x(p.x, p.y - y, sigma, corner, half) * gaussian(y, sigma) * step;
		y = y + step;
	}
	return v;
}

// ---------------------------------------------------------------------------
// Analytical Rounded-Rect & Box-Shadow Quad Pipeline
// ---------------------------------------------------------------------------

struct QuadIn {
	@builtin(vertex_index) vi: u32,
	@location(0) rect: vec4<f32>,
	@location(1) radii: vec4<f32>,
	@location(2) m0: vec4<f32>,
	@location(3) m1: vec4<f32>,
	@location(4) params: vec4<f32>,
	@location(5) color: vec4<f32>,
	@location(6) paint: u32,
};

struct QuadOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) p: vec2<f32>,
	@location(1) @interpolate(flat) rect: vec4<f32>,
	@location(2) @interpolate(flat) radii: vec4<f32>,
	@location(3) @interpolate(flat) params: vec4<f32>,
	@location(4) @interpolate(flat) color: vec4<f32>,
	@location(5) @interpolate(flat) paint: u32,
	@location(6) @interpolate(flat) px: f32,
};

@vertex
fn vs_quad(i: QuadIn) -> QuadOut {
	let corner = vec2<f32>(f32(i.vi & 1u), f32(i.vi >> 1u));
	let lo = i.rect.xy - vec2<f32>(i.m1.w);
	let hi = i.rect.xy + i.rect.zw + vec2<f32>(i.m1.w);
	let p = mix(lo, hi, corner);
	var o: QuadOut;
	o.pos = to_clip(vec2<f32>(i.m0.x * p.x + i.m0.z * p.y + i.m1.x, i.m0.y * p.x + i.m0.w * p.y + i.m1.y));
	o.p = p;
	o.rect = i.rect;
	o.radii = i.radii;
	o.params = i.params;
	o.color = i.color;
	o.paint = i.paint;
	o.px = i.m1.z;
	return o;
}

@fragment
fn fs_quad(i: QuadOut) -> @location(0) vec4<f32> {
	let half = i.rect.zw * 0.5;
	let q = i.p - (i.rect.xy + half);
	let d = sd_rounded(q, half, i.radii);
	let cov = clamp(0.5 - d * i.px, 0.0, 1.0);
	if (i.params.x > 0.5) {
		let sigma = i.params.z;
		if (sigma * i.px < 0.25) {
			return output(i.color * cov);
		}
		var corner: f32;
		if (q.x > 0.0) {
			corner = select(i.radii.y, i.radii.z, q.y > 0.0);
		} else {
			corner = select(i.radii.x, i.radii.w, q.y > 0.0);
		}
		return output(i.color * shadow(q, half, sigma, min(corner, min(half.x, half.y))));
	}
	let fill = paint_output(i.paint, i.p, i.pos.xy);
	let bw = i.params.y;
	if (bw > 0.0) {
		let inner = clamp(0.5 - (d + bw) * i.px, 0.0, 1.0);
		return fill * inner + output(i.color * (cov - inner));
	}
	return fill * cov;
}

// ---------------------------------------------------------------------------
// Tessellated Vector Path Mesh Pipeline
// ---------------------------------------------------------------------------

struct MeshIn {
	@location(0) pos: vec2<f32>,
	@location(1) local: vec2<f32>,
	@location(2) paint: u32,
};

struct MeshOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) local: vec2<f32>,
	@location(1) @interpolate(flat) paint: u32,
};

@vertex
fn vs_mesh(i: MeshIn) -> MeshOut {
	var o: MeshOut;
	o.pos = to_clip(i.pos);
	o.local = i.local;
	o.paint = i.paint;
	return o;
}

@fragment
fn fs_mesh(i: MeshOut) -> @location(0) vec4<f32> {
	return paint_output(i.paint, i.local, i.pos.xy);
}

@fragment
fn fs_clip() -> @location(0) vec4<f32> {
	return vec4<f32>(0.0);
}

// ---------------------------------------------------------------------------
// Vertex-Coloured Mesh Pipeline (Coons Patch Mesh Gradients)
// ---------------------------------------------------------------------------

struct ColorMeshIn {
	@location(0) pos: vec2<f32>,
	@location(1) color: vec4<f32>,
};

struct ColorMeshOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) color: vec4<f32>,
};

@vertex
fn vs_color_mesh(i: ColorMeshIn) -> ColorMeshOut {
	var o: ColorMeshOut;
	o.pos = to_clip(i.pos);
	o.color = i.color;
	return o;
}

@fragment
fn fs_color_mesh(i: ColorMeshOut) -> @location(0) vec4<f32> {
	return output(dither_gradient(i.color, i.pos.xy));
}

// ---------------------------------------------------------------------------
// Textured Image & ImagePattern Quad Pipeline (Nearest / Linear / Bicubic)
// ---------------------------------------------------------------------------

@group(1) @binding(0) var layer: texture_2d<f32>;

struct ImageQuadIn {
	@builtin(vertex_index) vi: u32,
	@location(0) rect: vec4<f32>,
	@location(1) radii: vec4<f32>,
	@location(2) m0: vec4<f32>,
	@location(3) m1: vec4<f32>,
	// (u0, v0, u_span, v_span) normalized [0, 1] or pattern scale.
	@location(4) uv_rect: vec4<f32>,
	// Premultiplied tint RGBA (opacity already multiplied in).
	@location(5) tint: vec4<f32>,
	// (filter: 0=nearest 1=linear 2=bicubic, tile_x, tile_y, is_pattern)
	@location(6) flags: vec4<f32>,
};

struct ImageQuadOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) p: vec2<f32>,
	@location(1) uv: vec2<f32>,
	@location(2) @interpolate(flat) rect: vec4<f32>,
	@location(3) @interpolate(flat) radii: vec4<f32>,
	@location(4) @interpolate(flat) tint: vec4<f32>,
	@location(5) @interpolate(flat) flags: vec4<f32>,
	@location(6) @interpolate(flat) px: f32,
};

@vertex
fn vs_image(i: ImageQuadIn) -> ImageQuadOut {
	let corner = vec2<f32>(f32(i.vi & 1u), f32(i.vi >> 1u));
	let lo = i.rect.xy - vec2<f32>(i.m1.w);
	let hi = i.rect.xy + i.rect.zw + vec2<f32>(i.m1.w);
	let p = mix(lo, hi, corner);
	let rel = (p - i.rect.xy) / max(i.rect.zw, vec2<f32>(1e-5));
	var o: ImageQuadOut;
	o.pos = to_clip(vec2<f32>(i.m0.x * p.x + i.m0.z * p.y + i.m1.x, i.m0.y * p.x + i.m0.w * p.y + i.m1.y));
	o.p = p;
	o.uv = i.uv_rect.xy + rel * i.uv_rect.zw;
	o.rect = i.rect;
	o.radii = i.radii;
	o.tint = i.tint;
	o.flags = i.flags;
	o.px = i.m1.z;
	return o;
}

fn catmull_rom_w(x: f32) -> f32 {
	let ax = abs(x);
	if (ax <= 1.0) {
		return 1.5 * ax * ax * ax - 2.5 * ax * ax + 1.0;
	}
	if (ax < 2.0) {
		return -0.5 * ax * ax * ax + 2.5 * ax * ax - 4.0 * ax + 2.0;
	}
	return 0.0;
}

fn load_image_texel(coord: vec2<i32>, dims: vec2<i32>, tile_x: u32, tile_y: u32) -> vec4<f32> {
	var cx = coord.x;
	var cy = coord.y;
	if (tile_x == 3u && (cx < 0 || cx >= dims.x)) {
		return vec4<f32>(0.0);
	}
	if (tile_y == 3u && (cy < 0 || cy >= dims.y)) {
		return vec4<f32>(0.0);
	}
	if (tile_x == 1u) {
		cx = ((cx % dims.x) + dims.x) % dims.x;
	} else if (tile_x == 2u) {
		let p = dims.x * 2;
		let m = ((cx % p) + p) % p;
		cx = select(p - 1 - m, m, m < dims.x);
	} else {
		cx = clamp(cx, 0, dims.x - 1);
	}
	if (tile_y == 1u) {
		cy = ((cy % dims.y) + dims.y) % dims.y;
	} else if (tile_y == 2u) {
		let p = dims.y * 2;
		let m = ((cy % p) + p) % p;
		cy = select(p - 1 - m, m, m < dims.y);
	} else {
		cy = clamp(cy, 0, dims.y - 1);
	}
	return textureLoad(layer, vec2<i32>(cx, cy), 0);
}

fn sample_image(uv_in: vec2<f32>, filt: u32, tile_x: u32, tile_y: u32) -> vec4<f32> {
	if ((tile_x == 3u && (uv_in.x < 0.0 || uv_in.x > 1.0))
		|| (tile_y == 3u && (uv_in.y < 0.0 || uv_in.y > 1.0))) {
		return vec4<f32>(0.0);
	}
	let uv = vec2<f32>(tile_coord(uv_in.x, tile_x), tile_coord(uv_in.y, tile_y));
	let dims = vec2<i32>(textureDimensions(layer));
	let fdims = vec2<f32>(dims);

	if (filt == 0u) {
		let c = vec2<i32>(floor(uv * fdims));
		return load_image_texel(c, dims, tile_x, tile_y);
	}

	let texel = uv * fdims - vec2<f32>(0.5);
	let base = vec2<i32>(floor(texel));
	let f = texel - vec2<f32>(base);

	if (filt == 1u) {
		let c00 = load_image_texel(base, dims, tile_x, tile_y);
		let c10 = load_image_texel(base + vec2<i32>(1, 0), dims, tile_x, tile_y);
		let c01 = load_image_texel(base + vec2<i32>(0, 1), dims, tile_x, tile_y);
		let c11 = load_image_texel(base + vec2<i32>(1, 1), dims, tile_x, tile_y);
		return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
	}

	// Filter 2: Catmull-Rom 16-tap bicubic resampling.
	var acc = vec4<f32>(0.0);
	var wsum: f32 = 0.0;
	for (var dy = -1; dy <= 2; dy = dy + 1) {
		let wy = catmull_rom_w(f32(dy) - f.y);
		for (var dx = -1; dx <= 2; dx = dx + 1) {
			let w = catmull_rom_w(f32(dx) - f.x) * wy;
			acc = acc + load_image_texel(base + vec2<i32>(dx, dy), dims, tile_x, tile_y) * w;
			wsum = wsum + w;
		}
	}
	return clamp(acc / max(wsum, 1e-5), vec4<f32>(0.0), vec4<f32>(1.0));
}

@fragment
fn fs_image(i: ImageQuadOut) -> @location(0) vec4<f32> {
	let half = i.rect.zw * 0.5;
	let q = i.p - (i.rect.xy + half);
	let d = sd_rounded(q, half, i.radii);
	let cov = clamp(0.5 - d * i.px, 0.0, 1.0);
	if (cov <= 0.0) {
		return vec4<f32>(0.0);
	}
	let filt = u32(i.flags.x + 0.5);
	let tx = u32(i.flags.y + 0.5);
	let ty = u32(i.flags.z + 0.5);
	let texel = sample_image(i.uv, filt, tx, ty);
	return output(texel * i.tint * cov);
}

// ---------------------------------------------------------------------------
// Bounded Layer Composite Pipeline
// ---------------------------------------------------------------------------

struct CompositeIn {
	@builtin(vertex_index) vi: u32,
	@location(0) bounds: vec4<f32>,
	@location(1) opacity: f32,
};

struct CompositeOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) uv_px: vec2<f32>,
	@location(1) @interpolate(flat) opacity: f32,
};

@vertex
fn vs_composite(i: CompositeIn) -> CompositeOut {
	let corner = vec2<f32>(f32(i.vi & 1u), f32(i.vi >> 1u));
	let screen = i.bounds.xy + i.bounds.zw * corner;
	var o: CompositeOut;
	o.pos = to_clip(screen);
	o.uv_px = i.bounds.zw * corner;
	o.opacity = i.opacity;
	return o;
}

@fragment
fn fs_composite(i: CompositeOut) -> @location(0) vec4<f32> {
	let dims = vec2<i32>(textureDimensions(layer));
	let coord = clamp(vec2<i32>(floor(i.uv_px)), vec2<i32>(0), dims - vec2<i32>(1));
	return textureLoad(layer, coord, 0) * i.opacity;
}

// ---------------------------------------------------------------------------
// Instanced GPU Glyph Atlas Pipeline (R8Unorm single-draw text rendering)
// ---------------------------------------------------------------------------

struct GlyphIn {
	@builtin(vertex_index) vi: u32,
	@location(0) rect: vec4<f32>,
	@location(1) atlas: vec4<f32>,
	@location(2) m0: vec4<f32>,
	@location(3) m1: vec4<f32>,
	@location(4) color: vec4<f32>,
};

struct GlyphOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) atlas_px: vec2<f32>,
	@location(1) @interpolate(flat) atlas_bounds: vec4<f32>,
	@location(2) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_glyph(i: GlyphIn) -> GlyphOut {
	let corner = vec2<f32>(f32(i.vi & 1u), f32(i.vi >> 1u));
	let p = i.rect.xy + i.rect.zw * corner;
	let screen = vec2<f32>(
		i.m0.x * p.x + i.m0.z * p.y + i.m1.x,
		i.m0.y * p.x + i.m0.w * p.y + i.m1.y,
	);
	var o: GlyphOut;
	o.pos = to_clip(screen);
	o.atlas_px = i.atlas.xy + i.atlas.zw * corner;
	o.atlas_bounds = vec4<f32>(
		i.atlas.x,
		i.atlas.y,
		i.atlas.x + max(i.atlas.z - 1.0, 0.0),
		i.atlas.y + max(i.atlas.w - 1.0, 0.0),
	);
	o.color = i.color;
	return o;
}

fn load_glyph_alpha(coord: vec2<i32>, lo: vec2<i32>, hi: vec2<i32>) -> f32 {
	if (coord.x < lo.x || coord.x > hi.x || coord.y < lo.y || coord.y > hi.y) {
		return 0.0;
	}
	return textureLoad(layer, coord, 0).r;
}

@fragment
fn fs_glyph(i: GlyphOut) -> @location(0) vec4<f32> {
	let lo = vec2<i32>(floor(i.atlas_bounds.xy + vec2<f32>(0.5)));
	let hi = vec2<i32>(floor(i.atlas_bounds.zw + vec2<f32>(0.5)));
	let texel = i.atlas_px - vec2<f32>(0.5);
	let base = vec2<i32>(floor(texel));
	let f = texel - vec2<f32>(base);
	let a00 = load_glyph_alpha(base, lo, hi);
	let a10 = load_glyph_alpha(base + vec2<i32>(1, 0), lo, hi);
	let a01 = load_glyph_alpha(base + vec2<i32>(0, 1), lo, hi);
	let a11 = load_glyph_alpha(base + vec2<i32>(1, 1), lo, hi);
	let alpha = mix(mix(a00, a10, f.x), mix(a01, a11, f.x), f.y);
	if (alpha <= 0.0) {
		return vec4<f32>(0.0);
	}
	return output(i.color * alpha);
}
