// The reflectance terms: how a surface scatters light, wherever it comes from.

// Karis's fit of the split-sum environment BRDF, for mobile.
fn environment_brdf(specular: vec3<f32>, roughness: f32, n_dot_v: f32) -> vec3<f32> {
	let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
	let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
	let r = roughness * c0 + c1;
	let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
	let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
	return specular * ab.x + ab.y;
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
