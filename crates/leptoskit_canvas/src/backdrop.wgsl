// Frosted Glassmorphism & Apple-Style SDF Liquid Glass Backdrop Shader.
// Pure uniform + 2D texture bindings (zero storage buffers) for universal
// Metal, Vulkan, Direct3D 12, and WebGL2 / GLES 3.0 portability.

struct BackdropUniforms {
	// Target viewport (w, h) and origin (ox, oy) in canvas device pixels.
	viewport_origin: vec4<f32>,
	// Local rect (x, y, w, h) in shape space.
	rect: vec4<f32>,
	// Corner radii (tl, tr, br, bl) in shape space.
	radii: vec4<f32>,
	// Affine transform rows: m0 = (a, b, c, d), m1 = (tx, ty, px_per_unit, margin)
	m0: vec4<f32>,
	m1: vec4<f32>,
	// Tint colour (premultiplied RGBA in sRGB space).
	tint: vec4<f32>,
	// (mode: 0=blur 1=liquid_glass, saturation, refraction_px, dispersion_px)
	glass0: vec4<f32>,
	// (fresnel_strength, edge_thickness_px, srgb, backdrop_inv_w)
	glass1: vec4<f32>,
	// (backdrop_inv_h, unused, unused, unused)
	glass2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> bd: BackdropUniforms;
@group(0) @binding(1) var bd_blurred: texture_2d<f32>;
@group(0) @binding(2) var bd_sharp: texture_2d<f32>;
@group(0) @binding(3) var bd_sampler: sampler;

struct BackdropOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) local_p: vec2<f32>,
	@location(1) screen_p: vec2<f32>,
};

fn bd_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
	return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn bd_decode_tint(c: vec4<f32>, srgb: f32) -> vec4<f32> {
	if (srgb < 0.5 || c.a <= 0.0) {
		return c;
	}
	return vec4<f32>(
		bd_srgb_to_linear(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0))) * c.a,
		c.a,
	);
}

fn bd_sd_rounded(p: vec2<f32>, half: vec2<f32>, radii: vec4<f32>) -> f32 {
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

@vertex
fn vs_backdrop(@builtin(vertex_index) vi: u32) -> BackdropOut {
	let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
	let lo = bd.rect.xy - vec2<f32>(bd.m1.w);
	let hi = bd.rect.xy + bd.rect.zw + vec2<f32>(bd.m1.w);
	let p = mix(lo, hi, corner);
	let screen = vec2<f32>(
		bd.m0.x * p.x + bd.m0.z * p.y + bd.m1.x,
		bd.m0.y * p.x + bd.m0.w * p.y + bd.m1.y,
	);
	let local = screen - bd.viewport_origin.zw;
	var o: BackdropOut;
	o.pos = vec4<f32>(
		local.x / bd.viewport_origin.x * 2.0 - 1.0,
		1.0 - local.y / bd.viewport_origin.y * 2.0,
		0.0,
		1.0,
	);
	o.local_p = p;
	o.screen_p = local;
	return o;
}

@fragment
fn fs_backdrop(i: BackdropOut) -> @location(0) vec4<f32> {
	let half = bd.rect.zw * 0.5;
	let q = i.local_p - (bd.rect.xy + half);
	let d = bd_sd_rounded(q, half, bd.radii);
	let cov = clamp(0.5 - d * bd.m1.z, 0.0, 1.0);
	if (cov <= 0.0) {
		discard;
	}

	let inv_dims = vec2<f32>(bd.glass1.w, bd.glass2.x);
	let base_uv = clamp(i.screen_p * inv_dims, vec2<f32>(0.001), vec2<f32>(0.999));
	let orig = textureSampleLevel(bd_sharp, bd_sampler, base_uv, 0.0);
	let tint = bd_decode_tint(bd.tint, bd.glass1.z);

	if (bd.glass0.x < 0.5) {
		// Mode 0: Frosted Glassmorphism (Dual Kawase blur + vibrancy saturation + tint)
		let blurred = textureSampleLevel(bd_blurred, bd_sampler, base_uv, 0.0);
		let a = max(blurred.a, 1e-5);
		let straight = clamp(blurred.rgb / a, vec3<f32>(0.0), vec3<f32>(1.0));
		let luma = dot(straight, vec3<f32>(0.2126, 0.7152, 0.0722));
		let sat = clamp(mix(vec3<f32>(luma), straight, bd.glass0.y), vec3<f32>(0.0), vec3<f32>(1.0));
		let base_col = vec4<f32>(sat * blurred.a, blurred.a);
		let tinted = tint + base_col * (1.0 - tint.a);
		return mix(orig, tinted, cov);
	}

	// Mode 1: SDF Liquid Glass (analytical bevel normal + Snell refraction +
	// chromatic dispersion + Fresnel specular rim).
	let eps = 0.5 / max(bd.m1.z, 1e-4);
	let gx = bd_sd_rounded(q + vec2<f32>(eps, 0.0), half, bd.radii)
		- bd_sd_rounded(q - vec2<f32>(eps, 0.0), half, bd.radii);
	let gy = bd_sd_rounded(q + vec2<f32>(0.0, eps), half, bd.radii)
		- bd_sd_rounded(q - vec2<f32>(0.0, eps), half, bd.radii);
	let grad = vec2<f32>(gx, gy);
	let g_len = max(length(grad), 1e-5);
	let normal = grad / g_len;

	let edge_px = max(-d * bd.m1.z, 0.0);
	let thickness = max(bd.glass1.y, 1.0);
	let rim = clamp(1.0 - edge_px / thickness, 0.0, 1.0);
	let bend = rim * rim;

	let refr = normal * (bd.glass0.z * bend) * inv_dims;
	let disp = normal * (bd.glass0.w * bend) * inv_dims;

	let uv_r = clamp(base_uv - refr - disp, vec2<f32>(0.001), vec2<f32>(0.999));
	let uv_g = clamp(base_uv - refr, vec2<f32>(0.001), vec2<f32>(0.999));
	let uv_b = clamp(base_uv - refr + disp, vec2<f32>(0.001), vec2<f32>(0.999));

	let blur_r = textureSampleLevel(bd_blurred, bd_sampler, uv_r, 0.0);
	let blur_g = textureSampleLevel(bd_blurred, bd_sampler, uv_g, 0.0);
	let blur_b = textureSampleLevel(bd_blurred, bd_sampler, uv_b, 0.0);
	let sharp_g = textureSampleLevel(bd_sharp, bd_sampler, uv_g, 0.0);

	// Blend crisp refracted highlights right at the bevel edge with frosted interior.
	let edge_clarity = bend * 0.45;
	let glass_rgb = mix(vec3<f32>(blur_r.r, blur_g.g, blur_b.b), sharp_g.rgb, edge_clarity);
	let glass_a = mix(blur_g.a, sharp_g.a, edge_clarity);
	let glass_base = vec4<f32>(glass_rgb, glass_a);

	// Directional + grazing Fresnel specular rim highlight.
	let light_dir = normalize(vec2<f32>(-0.55, -0.835));
	let spec_dir = max(dot(-normal, light_dir), 0.0);
	let fresnel = (rim * rim * rim) * (0.35 + 0.65 * spec_dir) * bd.glass1.x;
	let highlight = vec4<f32>(vec3<f32>(fresnel), fresnel * 0.5);

	let tinted = tint + glass_base * (1.0 - tint.a);
	let final_col = vec4<f32>(
		clamp(tinted.rgb + highlight.rgb, vec3<f32>(0.0), vec3<f32>(1.0)),
		clamp(max(tinted.a, highlight.a), 0.0, 1.0),
	);
	return mix(orig, final_col, cov);
}
