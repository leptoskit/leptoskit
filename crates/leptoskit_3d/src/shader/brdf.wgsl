// The reflectance terms: how a surface scatters light, wherever it comes from.

// What a surface does with the light that reaches it.
struct Reflectance {
	// The colour it scatters.
	diffuse: vec3<f32>,
	// How much it reflects seen straight on, and at a glancing angle (glTF's
	// F0 and F90).
	specular: vec3<f32>,
	edge: f32,
	// The colour of the light that falls on its back and leaves by its front, if
	// it is thin.
	through: vec3<f32>,
}

// Schlick's fit of how reflections grow towards a glancing angle.
fn fresnel_schlick(specular: vec3<f32>, edge: f32, cosine: f32) -> vec3<f32> {
	let f = 1.0 - cosine;
	let f2 = f * f;
	return specular + (edge - specular) * (f2 * f2 * f);
}

// Karis's fit of the split-sum environment BRDF, for mobile.
fn environment_brdf(specular: vec3<f32>, edge: f32, roughness: f32, n_dot_v: f32) -> vec3<f32> {
	let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
	let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
	let r = roughness * c0 + c1;
	let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
	let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
	return specular * ab.x + edge * ab.y;
}

// The angle whose cosine is `x`, in radians, for `x` from 0 to 1. It is at
// most 0.00007 off, and takes much less time than `acos` (Abramowitz and
// Stegun, "Handbook of Mathematical Functions", 4.4.45).
fn fast_acos(x: f32) -> f32 {
	return sqrt(max(1.0 - x, 0.0)) * (1.5707288 + x * (-0.2121144 + x * (0.0742610 - 0.0187293 * x)));
}

// How much two cones share, as part of a hemisphere. Of each cone, `a` and
// `b`, x is half its width in radians and y is the cosine of that. `apart` is
// the angle between them (Oat and Sander, "Ambient Aperture Lighting"; changed
// from Filament, see LICENSE-filament).
fn shared_cone(a: vec2<f32>, b: vec2<f32>, apart: f32) -> f32 {
	let narrower = max(min(a.x, b.x), 1.0e-4);
	let x = 1.0 - clamp((apart - abs(a.x - b.x)) / (2.0 * narrower), 0.0, 1.0);
	return x * x * (3.0 - 2.0 * x) * (1.0 - max(a.y, b.y));
}

// How much of what a surface reflects from the direction `r` really reaches
// it.
//
// `ao` is a cone around the normal that light gets in by, and a reflection
// comes from a cone around `r`, the narrower the smoother the surface is. What
// they share is what is seen (Jimenez and others, "Practical Real-Time
// Strategies for Accurate Indirect Occlusion"). So a crease reflects least at
// a glancing angle, where reflections are strongest. A direction that a normal
// map turns below the real surface sees only that surface.
fn reflection_occlusion(
	r: vec3<f32>,
	v: vec3<f32>,
	geo_n: vec3<f32>,
	n_dot_v: f32,
	roughness: f32,
	ao: f32,
) -> f32 {
	// Smooth normals face away from the viewer at a model's outline. That is
	// no bump, so it does not count.
	let above = clamp(1.0 + dot(r, geo_n) - min(dot(v, geo_n), 0.0), 0.0, 1.0);
	if (ao >= 1.0) {
		return above * above;
	}
	let alpha = roughness * roughness;
	// No narrower than 0.25 radians: what covers a surface has no edge so sharp.
	let lobe_cos = min(exp2(-3.321928 * alpha * alpha), 0.9689124);
	let lobe = vec2<f32>(fast_acos(lobe_cos), lobe_cos);
	let gap_cos = sqrt(clamp(1.0 - ao, 0.0, 1.0));
	let gap = vec2<f32>(fast_acos(gap_cos), gap_cos);
	let apart = fast_acos(n_dot_v);
	let seen = shared_cone(gap, lobe, apart) / shared_cone(vec2<f32>(0.5 * PI, 0.0), lobe, apart);
	return seen * above * above;
}

// What of a reflection gets past a surface's own hollows and what is close, for contact
// shadows: x is the `ao` for `reflection_occlusion`, and y is how much of the rest does.
//
// `close.z` was found for the way that the reflection comes from. It fits a surface up to
// a roughness of 0.5. A rougher one mirrors from more and more of the sky, and the cone
// around its normal, `close.x`, is closer.
fn mirrored_past(ao: f32, close: vec3<f32>, roughness: f32) -> vec2<f32> {
	let rough = clamp(2.0 * roughness - 1.0, 0.0, 1.0);
	return vec2<f32>(min(ao, mix(1.0, close.x, rough)), mix(close.z, 1.0, rough));
}

// How much light from `l` gets past the real surface to a bump on it. A
// normal map can turn a bump to a light that the surface faces away from,
// which must not light it (Chiang and others, "Taming the Shadow
// Terminator"; changed from Cycles, see LICENSE-cycles). 1 wherever the
// normal is not bent.
fn bump_light(n: vec3<f32>, geo_n: vec3<f32>, l: vec3<f32>) -> f32 {
	let g = clamp(dot(geo_n, l) / max(dot(n, l) * dot(geo_n, n), 1.0e-6), 0.0, 1.0);
	return g + g * g * (1.0 - g);
}

fn distribution(n_dot_h: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
	return a2 / (PI * d * d);
}

fn visibility(n_dot_v: f32, n_dot_l: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let v = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
	let l = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
	return 0.5 / max(v + l, 1.0e-5);
}

// Anisotropic GGX NDF & correlated Smith visibility (KHR_materials_anisotropy).
fn distribution_anisotropic(
	n_dot_h: f32,
	t_dot_h: f32,
	b_dot_h: f32,
	at: f32,
	ab: f32,
) -> f32 {
	let a2 = at * ab;
	let v = vec3<f32>(ab * t_dot_h, at * b_dot_h, a2 * n_dot_h);
	let v2 = dot(v, v);
	let w2 = a2 / max(v2, 1.0e-6);
	return a2 * w2 * w2 / PI;
}

fn visibility_anisotropic(
	n_dot_v: f32,
	n_dot_l: f32,
	t_dot_v: f32,
	b_dot_v: f32,
	t_dot_l: f32,
	b_dot_l: f32,
	at: f32,
	ab: f32,
) -> f32 {
	let gv = n_dot_l * length(vec3<f32>(at * t_dot_v, ab * b_dot_v, n_dot_v));
	let gl = n_dot_v * length(vec3<f32>(at * t_dot_l, ab * b_dot_l, n_dot_l));
	return 0.5 / max(gv + gl, 1.0e-5);
}

// Charlie NDF & Ashikhmin visibility for cloth/velvet sheen (KHR_materials_sheen).
fn distribution_charlie(n_dot_h: f32, roughness: f32) -> f32 {
	let alpha = max(roughness * roughness, 0.0049);
	let inv_a = 1.0 / alpha;
	let sin2 = max(1.0 - n_dot_h * n_dot_h, 0.0078125);
	return (2.0 + inv_a) * pow(sin2, inv_a * 0.5) / (2.0 * PI);
}

fn visibility_charlie(n_dot_v: f32, n_dot_l: f32) -> f32 {
	return 1.0 / max(4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v), 1.0e-4);
}

// Thin-film Airy interference reflectance (KHR_materials_iridescence, Belcour & Barla).
fn eval_iridescence(
	outside_ior: f32,
	eta2: f32,
	cos_theta1: f32,
	thickness_nm: f32,
	base_f0: vec3<f32>,
) -> vec3<f32> {
	let ior = mix(outside_ior, eta2, smoothstep(0.0, 0.03, thickness_nm));
	let sin_theta2_sq = (outside_ior / max(ior, 1.0e-4)) * (outside_ior / max(ior, 1.0e-4))
		* (1.0 - cos_theta1 * cos_theta1);
	let cos_theta2_sq = 1.0 - sin_theta2_sq;
	if (cos_theta2_sq < 0.0) {
		return vec3<f32>(1.0);
	}
	let cos_theta2 = sqrt(cos_theta2_sq);
	let r0 = (ior - outside_ior) / max(ior + outside_ior, 1.0e-4);
	let r12_0 = r0 * r0;
	let f12 = r12_0 + (1.0 - r12_0) * pow(1.0 - cos_theta1, 5.0);
	let phi12 = select(0.0, PI, ior < outside_ior);
	let opd = 2.0 * ior * thickness_nm * cos_theta2;
	// Evaluate interference across RGB reference wavelengths (650nm, 550nm, 450nm).
	let phase = (2.0 * PI * opd) / vec3<f32>(650.0, 550.0, 450.0) + vec3<f32>(phi12);
	let r23 = clamp(base_f0, vec3<f32>(0.02), vec3<f32>(0.98));
	let num = vec3<f32>(f12) + r23 + 2.0 * sqrt(vec3<f32>(f12) * r23) * cos(phase);
	let den = vec3<f32>(1.0) + vec3<f32>(f12) * r23 + 2.0 * sqrt(vec3<f32>(f12) * r23) * cos(phase);
	return clamp(num / max(den, vec3<f32>(1.0e-4)), vec3<f32>(0.0), vec3<f32>(1.0));
}
