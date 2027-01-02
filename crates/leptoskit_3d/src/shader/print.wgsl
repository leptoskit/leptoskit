// The relief-print style: its bands and hatching, its line's wobble, and the
// paper knockout around each figure.

// Relief-print hatch directions in glTF Y-up rest-pose space:
// normalize(vec3(0.70, -0.70, -0.30)) and normalize(vec3(0.55, 0.80, 0.20)).
const PRINT_HATCH_DIR: vec3<f32> = vec3<f32>(0.67671553, -0.67671553, -0.29002094);
const PRINT_CROSS_DIR: vec3<f32> = vec3<f32>(0.55487660, 0.80709323, 0.20177331);

// Relief-print hatching: symmetric two-edge antialiasing that fades smoothly
// to its exact mean tone as its device-pixel pitch shrinks below fade_px.
fn print_hatch(under: vec3<f32>, ink: vec3<f32>, u: f32, fw: f32, duty: f32) -> vec3<f32> {
	if (duty <= 0.0) {
		return under;
	}
	let centered = fract(u - 0.5 * duty + 0.5) - 0.5;
	let inside = 0.5 * duty - abs(centered);
	let cover = clamp(inside / fw + 0.5, 0.0, 1.0);
	let drawn = mix(under, ink, cover);
	let mean = mix(under, ink, duty);
	let fade_lo = globals.ink.y;
	let fade_span = max(globals.ink.z - fade_lo, 1.0e-4);
	let fade_hi = fade_lo + fade_span;
	let fade = smoothstep(fade_lo, fade_hi, 1.0 / fw);
	return mix(mean, drawn, fade);
}

// Relief-print shading: three un-tonemapped bands whose edges blend over
// about a pixel, object-space hatching and cross-hatching, turning-edge
// paper specular, and backlit spot rim. Skips all PBR textures (except the
// alpha of a Mask cutout or a Blend), lighting intensity, and tonemapping.
fn print_shade(in: Varyings, front: bool) -> vec4<f32> {
	let extra = data_texel(in.print_meta & 0x00ffffffu);
	let hatch_per_m = extra.w;
	// Every derivative is taken here, in uniform control flow, before any
	// branch on the part's flags and before any alpha discard.
	let u1 = dot(in.local, PRINT_HATCH_DIR) * hatch_per_m;
	let fw1 = max(fwidth(u1), 1.0e-5);
	let u2 = dot(in.local, PRINT_CROSS_DIR) * hatch_per_m * 1.1;
	let fw2 = max(fwidth(u2), 1.0e-5);
	let n = select(-1.0, 1.0, front) * safe_normalize(in.normal, vec3<f32>(0.0, 1.0, 0.0));
	let l = globals.light_direction.xyz;
	let n_dot_l = dot(n, l);
	// Half a pixel's change in N·L on either side of a band edge.
	let band_edge = 0.5 * max(fwidth(n_dot_l), 1.0e-5);
	let base_uv = slot_uv(in.uv, material.flags.z, 256u);

	var alpha = in.tint.a;
	if (material.flags.x == 1u) {
		let mask_alpha = material.base_color.a * in.color.a * in.tint.a * base_alpha(base_uv);
		if (mask_alpha < bitcast<f32>(material.flags.w)) {
			discard;
		}
	} else if (material.flags.x == 2u) {
		alpha *= material.base_color.a * in.color.a;
		// The texture's alpha too, as PBR takes it, so the clear texels of
		// glass, hair cards and decals stay clear.
		alpha *= base_alpha(base_uv);
	}
	return finish_print_shade(in, extra, hatch_per_m, u1, fw1, u2, fw2, n, l, n_dot_l, band_edge, alpha);
}

// Same as `print_shade`, without alpha-mask `discard` for solid pipelines.
fn print_shade_solid(in: Varyings, front: bool) -> vec4<f32> {
	let extra = data_texel(in.print_meta & 0x00ffffffu);
	let hatch_per_m = extra.w;
	let u1 = dot(in.local, PRINT_HATCH_DIR) * hatch_per_m;
	let fw1 = max(fwidth(u1), 1.0e-5);
	let u2 = dot(in.local, PRINT_CROSS_DIR) * hatch_per_m * 1.1;
	let fw2 = max(fwidth(u2), 1.0e-5);
	let n = select(-1.0, 1.0, front) * safe_normalize(in.normal, vec3<f32>(0.0, 1.0, 0.0));
	let l = globals.light_direction.xyz;
	let n_dot_l = dot(n, l);
	let band_edge = 0.5 * max(fwidth(n_dot_l), 1.0e-5);
	let base_uv = slot_uv(in.uv, material.flags.z, 256u);

	var alpha = in.tint.a;
	if (material.flags.x == 2u) {
		alpha *= material.base_color.a * in.color.a;
		alpha *= base_alpha(base_uv);
	}
	return finish_print_shade(in, extra, hatch_per_m, u1, fw1, u2, fw2, n, l, n_dot_l, band_edge, alpha);
}

fn finish_print_shade(
	in: Varyings,
	extra: vec4<f32>,
	hatch_per_m: f32,
	u1: f32,
	fw1: f32,
	u2: f32,
	fw2: f32,
	n: vec3<f32>,
	l: vec3<f32>,
	n_dot_l: f32,
	band_edge: f32,
	alpha: f32,
) -> vec4<f32> {

	let flags = in.print_meta >> 24u;
	let flat_mode = (flags & 1u) != 0u;
	let cross_enabled = (flags & 2u) != 0u;
	let rim_enabled = (flags & 4u) != 0u;

	var color = in.tint.rgb;
	if (!flat_mode) {
		let v = safe_normalize(globals.camera.xyz - in.world_depth.xyz, vec3<f32>(0.0, 0.0, 1.0));
		let n_dot_v = max(dot(n, v), 0.0);

		// How far into the lit band and into the deep band, from 0 to 1,
		// each rising over about a pixel at its edge.
		let t_lit = globals.print_bands.x;
		let t_deep = globals.print_bands.y;
		let edge = max(band_edge, 1.0e-5);
		let lit_w = smoothstep(t_lit - edge, t_lit + edge, n_dot_l);
		let deep_w = 1.0 - smoothstep(t_deep - edge, t_deep + edge, n_dot_l);
		color = mix(mix(in.emissive.rgb, in.tint.rgb, lit_w), in.rim.rgb, deep_w);

		if (deep_w > 0.0 && in.rim.w > 0.0 && hatch_per_m > 0.0) {
			let duty = min(globals.shade.z, in.rim.w + globals.shade.y * max(t_deep - n_dot_l, 0.0));
			var hatched = print_hatch(color, in.ink.rgb, u1, fw1, duty);
			if (cross_enabled && n_dot_l < globals.print_bands.z && globals.shade.w > 0.0) {
				hatched = print_hatch(hatched, in.ink.rgb, u2, fw2, globals.shade.w);
			}
			color = mix(color, hatched, deep_w);
		}

		let half_vec = l + v;
		let half_len_sq = dot(half_vec, half_vec);
		if (in.emissive.w > 0.0 && n_dot_v < 0.5 && half_len_sq > 1.0e-8) {
			let n_dot_h = dot(n, half_vec * inverseSqrt(half_len_sq));
			if (n_dot_h > in.emissive.w) {
				color = globals.print_paper.rgb;
			}
		}

		if (rim_enabled && globals.print_bands.w > 0.0 && n_dot_v < globals.print_bands.w && n_dot_l < 0.05) {
			color = extra.rgb;
		}
	}

	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	let opacity = clamp(alpha, 0.0, 1.0);
	return vec4<f32>(color * opacity, opacity * (1.0 - in.part.y));
}

// Relief-print wobble: reads per-part noise offset and frequency from the
// frame's data texture so each part has its own seed and boil slot.
fn print_wobble(local: vec3<f32>, extra_idx: u32) -> f32 {
	let noise_freq = data_texel(extra_idx + 1u);
	return 1.0 + globals.ink.w * (noise(local * noise_freq.w + noise_freq.xyz) * 2.0 - 1.0);
}

// Relief-print paper knockout: expands each figure past its key ink line in
// the same render pass, masked outside the figure by per-figure stencil refs.
struct KnockoutVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
	@location(2) uv: vec4<f32>,
	@location(3) color: vec4<f32>,
}

struct KnockoutInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(8) tint: vec4<f32>,
	@location(11) params: vec4<u32>,
	@location(14) ink: vec4<f32>,
}

struct KnockoutVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) color: vec3<f32>,
	@location(1) view_depth: f32,
	@location(2) uv: vec2<f32>,
	@location(3) alpha: f32,
}

// Like `outline_normal`, flipping the cofactor for mirrored
// (negative-determinant) transforms and avoiding `inverseSqrt(0.0)`.
fn knockout_normal(transform: mat3x3<f32>, welded: vec3<f32>, normal: vec3<f32>, rest: vec3<f32>) -> vec3<f32> {
	let cofactor = cofactor_matrix(transform);
	let turned = cofactor * (welded + normal - rest);
	let length_squared = dot(turned, turned);
	if (length_squared > 0.0) {
		return turned * inverseSqrt(length_squared);
	}
	return vec3<f32>(0.0);
}

fn knockout(
	world: vec4<f32>,
	normal: vec3<f32>,
	local: vec3<f32>,
	uv: vec2<f32>,
	alpha: f32,
	ink: vec4<f32>,
	vertex_weight: f32,
	params_z: u32,
) -> KnockoutVaryings {
	var out: KnockoutVaryings;
	out.color = globals.print_paper.rgb;
	out.uv = uv;
	out.alpha = alpha;
	let enabled = ((params_z >> 24u) & 8u) != 0u;
	if (!enabled || globals.print_paper.w <= 0.0) {
		out.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
		out.view_depth = 0.0;
		return out;
	}
	var key_width = 0.0;
	if (ink.w > 0.0 && globals.ink.x > 0.0) {
		let extra_idx = params_z & 0x00ffffffu;
		let side_span = max(globals.shade.x - globals.style.w, 1.0e-4);
		let side_to = globals.style.w + side_span;
		let side = globals.style.y - globals.style.z * smoothstep(globals.style.w, side_to, dot(normal, globals.light_direction.xyz));
		let base_width = globals.ink.x * max(side, 0.0) * print_wobble(local, extra_idx);
		if (base_width > 0.0) {
			key_width = max(base_width, 1.0) * ink.w * vertex_weight;
		}
	}
	let total_width = key_width + globals.print_paper.w;
	// Remove any component toward the camera plane (`+z` in view space) so
	// double-sided open sheets expand purely laterally with zero forward depth
	// poke, while closed back faces (`dot <= 0`) keep their exact outward push.
	let cam_back = safe_normalize(
		vec3<f32>(globals.view[0].z, globals.view[1].z, globals.view[2].z),
		vec3<f32>(0.0, 0.0, 1.0),
	);
	var push_dir = normal - cam_back * max(dot(normal, cam_back), 0.0);
	let push_len2 = dot(push_dir, push_dir);
	if (push_len2 > 0.01) {
		push_dir *= inverseSqrt(push_len2);
	} else {
		push_dir = vec3<f32>(0.0);
	}
	let depth = (globals.view_projection * world).w;
	let pushed = world + vec4<f32>(push_dir * (total_width * max(depth, 0.0) * globals.ink_noise.w), 0.0);
	out.clip = globals.view_projection * pushed;
	// Unpushed surface depth keeps AR real-world occlusion aligned with the
	// figure's true distance.
	out.view_depth = -(globals.view * world).z;
	return out;
}

fn knockout_static_vertex(vertex: KnockoutVertex, instance: KnockoutInstance, ink_vertex: vec4<f32>) -> KnockoutVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let world_normal = knockout_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return knockout(
		model * vec4<f32>(position, 1.0),
		world_normal,
		local,
		vertex.uv.xy,
		vertex.color.a * instance.tint.a,
		instance.ink,
		ink_vertex.w + 1.0,
		instance.params.z,
	);
}

fn knockout_skinned_vertex(vertex: KnockoutVertex, skin: Skin, instance: KnockoutInstance, ink_vertex: vec4<f32>) -> KnockoutVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let rows = skin_rows(instance.params.x, skin);
	let m = skin_linear(rows);
	let world_normal = knockout_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return knockout(
		skin_position(rows, position),
		world_normal,
		local,
		vertex.uv.xy,
		vertex.color.a * instance.tint.a,
		instance.ink,
		ink_vertex.w + 1.0,
		instance.params.z,
	);
}

fn knockout_fragment(in: KnockoutVaryings) -> vec4<f32> {
	if (material.flags.x == 1u) {
		let mask_alpha = material.base_color.a * in.alpha * base_alpha(in.uv);
		if (mask_alpha < bitcast<f32>(material.flags.w)) {
			discard;
		}
	}
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// Same as `knockout_fragment` without `discard` or texture fetches, keeping hardware
// Early-Z and Early-Stencil active on opaque unoccluded knockout draws.
fn knockout_solid_fragment(in: KnockoutVaryings) -> vec4<f32> {
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}
