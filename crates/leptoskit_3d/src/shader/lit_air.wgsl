// Finds the colour of the haze in front of a view, with the light that the scene's
// probes let into it: what `lit_air_before` in `air.wgsl` reads. Each invocation
// follows one way through the picture.

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(2) var environment_sampler: sampler;
@group(0) @binding(5) var air_colors: texture_3d<f32>;
@group(0) @binding(8) var lit_air: texture_storage_3d<rgba16float, write>;

// Places to look at for each layer.
const PLACES: f32 = 2.0;

@compute @workgroup_size(8, 8)
fn cs_lit_air(@builtin(global_invocation_id) id: vec3<u32>) {
	let at = vec2<f32>(id.xy) / (LIT_AIR.xy - 1.0) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
	let rays = globals.sky_rays;
	let way = normalize(rays[0].xyz * at.x + rays[1].xyz * at.y + rays[2].xyz);
	let toward = vec4<f32>(1.0, way);
	let open = max(dot(globals.probes.open, toward), 1.0e-3);
	let eye = globals.camera.xyz / LARGEST + globals.probes.origin.xyz;
	let size = textureDimensions(lit_air);
	let first = u32((globals.viewport.x * globals.lit_air.x + globals.lit_air.z) * f32(size.x));

	// How much haze there is up to where the last layer ended, how much of it shows,
	// and how much of the sky's light that got.
	var near = 0.0;
	var shown = 0.0;
	var lit = 0.0;
	for (var layer = 0.0; layer < LIT_AIR.z - 1.0; layer += 1.0) {
		let far = exp2(((layer + 0.5) / LIT_AIR.z - globals.lit_air_layer) * (LIT_AIR.z / LIT_AIR_LAYERS));
		let step = (far - near) / PLACES;
		for (var place = 0.5; place < PLACES; place += 1.0) {
			let haze = near + place * step;
			let away = (haze + globals.clear_air) / globals.air.z;
			let seen = textureSampleLevel(probe_light, environment_sampler, probe_texel(eye + way * (away / LARGEST)), 0.0);
			// The haze further on hides behind the haze before it.
			let shows = exp(-haze) * step;
			shown += shows;
			lit += shows * clamp(dot(seen, toward) / open, 0.0, 1.0);
		}
		near = far;

		let air = 1.0 - exp(-far);
		let light = mix(globals.air.w, 1.0, air) * lit / shown;
		textureStore(lit_air, vec3<u32>(first + id.x, id.y, u32(layer)), vec4<f32>(air_color(way, 1.0, air) * light, 1.0));
	}

	// This one's share of the table.
	for (var x = id.x; x < size.x; x += u32(LIT_AIR.x)) {
		let place = (vec2<f32>(vec2<u32>(x, id.y)) + 0.5) / vec2<f32>(size.xy);
		let colors = textureSampleLevel(air_colors, environment_sampler, vec3<f32>(place, 1.0), 0.0);
		textureStore(lit_air, vec3<u32>(x, id.y, size.z - 1), colors);
	}
}
