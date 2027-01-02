// The fragment stage of the lit meshes: reads the surface, shades it in the
// scene's style, adds the rim and the ink, and writes it out.

// Whether this pipeline can draw toon and print styles, and ink inside a shape.
override STYLES: bool = (PARTS & 2u) != 0u;

fn mesh_fragment(in: Varyings, front: bool) -> vec4<f32> {
	let hidden = occluded(in.clip, in.world_depth.w);
	if (STYLES && globals.style.x > 1.5) {
		// Shaded first and dropped after: on GLSL ES a discarded fragment
		// leaves its quad's derivatives undefined, and print_shade takes
		// fwidth and samples a texture.
		let printed = print_shade(in, front);
		if (hidden) {
			discard;
		}
		return printed;
	}
	if (hidden) {
		discard;
	}
	let toon = STYLES && globals.style.x > 0.5;
	// Looked up before the material, which costs less: see `sun_visibility_at`.
	var sun = 1.0;
	var bend = 0.0;
	var thickness = 0.0;
	if (!toon && material.flags.y == 0u) {
		var lit_normal = own_normal(in, front);
		if (THIN) {
			// The sun shines on one side of it or the other.
			lit_normal *= select(-1.0, 1.0, dot(lit_normal, globals.light_direction.xyz) >= 0.0);
		}
		var lit_place = in.world_depth.xyz;
		let bend_to_sun = bend_toward(lit_normal, lit_place, globals.light_direction.xyz);
		if (SKIN) {
			bend = bend_of(lit_normal, lit_place);
			thickness = thickness_of(in);
			let way = way_in(lit_normal, globals.light_direction.xyz, thickness, widest_edge(bend));
			lit_place += globals.light_direction.xyz * way.w;
			lit_normal = way.xyz;
		}
		sun = sun_visibility_at(in.clip.xy, globals.pattern, lit_place, lit_normal, bend_to_sun, in.world_depth.w);
	}
	var surface = read_surface(in, front);
	surface.bend = bend;
	surface.thickness = thickness;
	return shade_mesh(in, surface, sun, toon);
}

// Same as `mesh_fragment`, with no `discard` anywhere in its call graph so
// opaque and blended pipelines keep Apple Silicon hardware HSR and Early-Z on.
fn mesh_fragment_solid(in: Varyings, front: bool) -> vec4<f32> {
	if (STYLES && globals.style.x > 1.5) {
		return print_shade_solid(in, front);
	}
	let toon = STYLES && globals.style.x > 0.5;
	// Looked up before the material, which costs less: see `sun_visibility_at`.
	var sun = 1.0;
	var bend = 0.0;
	var thickness = 0.0;
	if (!toon && material.flags.y == 0u) {
		var lit_normal = own_normal(in, front);
		if (THIN) {
			lit_normal *= select(-1.0, 1.0, dot(lit_normal, globals.light_direction.xyz) >= 0.0);
		}
		var lit_place = in.world_depth.xyz;
		let bend_to_sun = bend_toward(lit_normal, lit_place, globals.light_direction.xyz);
		if (SKIN) {
			bend = bend_of(lit_normal, lit_place);
			thickness = thickness_of(in);
			let way = way_in(lit_normal, globals.light_direction.xyz, thickness, widest_edge(bend));
			lit_place += globals.light_direction.xyz * way.w;
			lit_normal = way.xyz;
		}
		sun = sun_visibility_at(in.clip.xy, globals.pattern, lit_place, lit_normal, bend_to_sun, in.world_depth.w);
	}
	var surface = read_surface_solid(in, front);
	surface.bend = bend;
	surface.thickness = thickness;
	return shade_mesh(in, surface, sun, toon);
}

fn shade_mesh(in: Varyings, surface_in: Surface, sun_in: f32, toon: bool) -> vec4<f32> {
	var surface = surface_in;
	var sun = sun_in;
	if (CONTACT_SHADOWS) {
		// After the material and the sun's shadow, so that it isn't kept through all their
		// lookups. That takes 0.05 ms less in a frame of 2560 x 1440 on an M4.
		let close = light_past_contact(in.clip.xy, in.world_depth.w);
		sun = min(sun, close.y);
		surface.mirrored = mirrored_past(surface.ao, close, surface.roughness);
		surface.ao = min(surface.ao, close.x);
	}
	let v = normalize(globals.camera.xyz - in.world_depth.xyz);
	var color: vec3<f32>;
	var hatch = 0.0;
	if (material.flags.y == 0u) {
		surface.emissive *= globals.air.y;
	}
	if (material.flags.y != 0u) {
		color = surface.base.rgb + surface.emissive;
	} else if (toon) {
		let lit = toon_light(surface.base.rgb, surface.metallic, surface.roughness, surface.n, v, surface.ao);
		color = lit.rgb + surface.emissive;
		if (globals.shade.w > 0.0) {
			hatch = globals.shade.w * lit.w * hatching(in.local) * min(in.ink.w, 1.0);
		}
	} else {
		color = shade_pbr(in, surface, v, sun);
	}

	// The rim: a glow along the silhouette, over everything else. Toon
	// shading draws it hard-edged, where the soft rim would reach half its
	// strength.
	let facing = 1.0 - clamp(dot(surface.n, v), 0.0, 1.0);
	let facing_edge = max(fwidth(facing), 1.0e-5);
	if (in.rim.w > 0.0) {
		var rim = pow(facing, max(in.part.x, 0.01));
		if (toon) {
			let start = pow(0.5, 1.0 / max(in.part.x, 0.01));
			rim = smoothstep(start - facing_edge, start + facing_edge, facing);
		}
		color += in.rim.rgb * in.rim.w * rim;
	}

	// What an additive part is drawn over already has this air's light.
	var air: vec4<f32>;
	if (PROBES) {
		air = any_air_before(in.world_depth.xyz, in.clip.xy);
	} else {
		air = air_before(in.world_depth.xyz);
	}
	color = color * air.a + air.rgb * (1.0 - in.part.y);

	// Skip inline tonemapping when rendering into an Rgba16Float HDR target
	// (`globals.params.y < -0.5`) so downstream bloom, auto-exposure, and
	// filmic tonemapping operate on linear scene radiance.
	if (globals.params.y >= -0.5) {
		color = tonemap(color * globals.params.x);
	}
	// Ink drawn on the surface, in the part's ink colour exactly: hatching in
	// the darkest band and the inner line. Both conditions are uniform, so
	// the inner line's derivatives are too.
	if (STYLES && (globals.ink.y > 0.0 || globals.shade.w > 0.0)) {
		var inner = 0.0;
		if (globals.ink.y > 0.0) {
			// The surface's own facing, before a normal map: from the file's
			// normal, whichever way the triangle is wound, since quantizing a
			// mesh turns some of its tiniest triangles over.
			inner = inner_line(abs(dot(surface.geo_n, v)), in.local, in.ink.w);
		}
		color = mix(color, in.ink.rgb, max(hatch, inner));
	}
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	let opacity = clamp(surface.base.a, 0.0, 1.0);
	// Premultiplied blending adds the colour and keeps what is behind it by
	// one minus alpha, so an additive part writes no alpha at all.
	return vec4<f32>(color * opacity, opacity * (1.0 - in.part.y) * surface.coverage);
}

struct Covered {
	@location(0) color: vec4<f32>,
	@builtin(sample_mask) samples: u32,
}

// What `mesh_fragment` drew, over as many of a pixel's four samples as its alpha
// says. The GPU can take that from the alpha itself, but the picture must not keep
// it, and a GPU that keeps what is there instead shades all of what lies below.
fn covered_samples(drawn: vec4<f32>) -> Covered {
	// None, one, two that are far apart, three, and all, four bits each.
	let samples = 0xfd910u >> (4u * u32(drawn.a * 4.0 + 0.5));
	return Covered(vec4<f32>(drawn.rgb, 1.0), samples & 15u);
}
