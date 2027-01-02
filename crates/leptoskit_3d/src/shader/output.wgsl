// From linear light to the target: tone mapping and sRGB.

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
	let low = color * 12.92;
	let high = 1.055 * pow(color, vec3<f32>(1.0 / 2.4)) - 0.055;
	return select(high, low, color <= vec3<f32>(0.0031308));
}

// Khronos PBR Neutral: keeps base colours true up to bright highlights,
// which it compresses smoothly.
fn tonemap(color: vec3<f32>) -> vec3<f32> {
	let start = 0.76;
	let desaturation = 0.15;
	let x = min(color.r, min(color.g, color.b));
	let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
	var mapped = color - offset;
	let peak = max(mapped.r, max(mapped.g, mapped.b));
	if (peak < start) {
		return mapped;
	}
	let d = 1.0 - start;
	let new_peak = 1.0 - d * d / (peak + d - start);
	mapped *= new_peak / peak;
	let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
	return mix(mapped, vec3<f32>(new_peak), g);
}

// What the target stores for `light`. With HDR that is the light itself, which
// post-processing turns into screen colours later.
fn to_target(light: vec3<f32>) -> vec3<f32> {
	var color = light;
	if (globals.params.y >= -0.5) {
		color = tonemap(color * globals.params.x);
	}
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return color;
}
