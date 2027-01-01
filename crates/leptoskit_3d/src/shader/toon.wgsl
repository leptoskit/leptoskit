// Banded "toon" light, and the hatching in its darkest band.

// Hatching lines per unit of the model's own space (Toon mode).
const HATCH_DENSITY: f32 = 60.0;

// Banded light: the colour, and in w how much of the darkest band the
// point is in. The bands' edges are antialiased over about a pixel, more
// with softness, and the darkest band takes the shade's tint, not black.
// The ambient light is flat (the irradiance's constant term), so it never
// smears the bands, and the highlight is a hard-edged spot.
fn toon_light(base: vec3<f32>, metallic: f32, roughness: f32, n: vec3<f32>, v: vec3<f32>, ao: f32) -> vec4<f32> {
	let l = globals.light_direction.xyz;
	let bands = globals.style.y;
	let n_dot_l = dot(n, l);
	// Steps at whole values of y, so each band is centred on a half.
	let y = (n_dot_l * 0.5 + 0.5) * bands + 0.5;
	let edge = clamp(0.5 * fwidth(y) + 0.5 * globals.style.z, 1.0e-5, 0.5);
	let level = clamp(floor(y) - 1.0 + smoothstep(0.5 - edge, 0.5 + edge, fract(y)), 0.0, bands - 1.0);
	let tone = mix(globals.shade.rgb, vec3<f32>(1.0), level / (bands - 1.0)) * ao;
	let light = globals.light_color.rgb * globals.light_direction.w / PI + average_irradiance() * globals.light_color.w;
	var color = base * tone * light;
	// Guard on uniform specular strength (keeping fwidth in uniform control
	// flow) and avoid normalize(vec3(0.0)) when directly backlit (l == -v).
	if (globals.style.w > 0.0) {
		let half_vec = l + v;
		let h_len2 = dot(half_vec, half_vec);
		let h = select(vec3<f32>(0.0), half_vec * inverseSqrt(max(h_len2, 1.0e-8)), h_len2 > 1.0e-8);
		let n_dot_h = dot(n, h);
		let spot = 1.0 - 0.15 * roughness * roughness;
		let spot_edge = max(fwidth(n_dot_h), 1.0e-5);
		let highlight = smoothstep(spot - spot_edge, spot + spot_edge, n_dot_h)
			* select(0.0, 1.0, n_dot_l > 0.0 && h_len2 > 1.0e-8);
		color += highlight * globals.style.w * (1.0 - 0.5 * roughness) * mix(vec3<f32>(0.08), base, metallic)
			* globals.light_color.rgb * globals.light_direction.w;
	}
	return vec4<f32>(color, 1.0 - clamp(level, 0.0, 1.0));
}

// Hatching fixed to the model's own space: lines from 0 to 1, fading where
// they would be finer than the pixels can show.
fn hatching(local: vec3<f32>) -> f32 {
	let s = dot(local, vec3<f32>(0.53, 0.75, 0.40)) * HATCH_DENSITY;
	let width = max(fwidth(s), 1.0e-5);
	let distance = abs(fract(s + 0.5) - 0.5);
	let line = 1.0 - smoothstep(0.15 - width, 0.15 + width, distance);
	return line * (1.0 - smoothstep(0.2, 0.45, width));
}
