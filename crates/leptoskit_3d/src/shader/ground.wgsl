// Reads ground: up to three layers of earth that a mask over the whole place
// blends, wets, and floods. It takes the place of `surface.wgsl`.

struct Ground {
	// Where the mask lies in the model's space: the x and z of its first
	// corner, one over its side in metres, and the number of the last layer.
	place: vec4<f32>,
	// What soaked ground multiplies its colour by, and how rough it is at
	// most.
	wet: vec4<f32>,
	// How strongly ground reflects, next to an ordinary surface: dry, soaked.
	// Then the scale of the layers' bumps.
	strength: vec4<f32>,
	// How much the normals of the dry, damp, and silt layers disagree in each
	// of their mips.
	spread: array<vec4<f32>, 13>,
}

// Wetness, silt, wear, and the depth of standing water.
@group(1) @binding(1) var ground_mask: texture_2d<f32>;
// The layers. Alpha is height.
@group(1) @binding(2) var layer_color: texture_2d_array<f32>;
@group(1) @binding(3) var layer_normal: texture_2d_array<f32>;
// Occlusion and roughness.
@group(1) @binding(4) var layer_surface: texture_2d_array<f32>;
// The relief of this tile, too fine for its mesh, and its spread.
@group(1) @binding(5) var normal_texture: texture_2d<f32>;
@group(1) @binding(6) var spread_texture: texture_2d<f32>;
@group(1) @binding(7) var layer_sampler: sampler;
// For what lies once over the ground, and so must not repeat.
@group(1) @binding(8) var place_sampler: sampler;
@group(1) @binding(9) var<uniform> ground: Ground;

// Bare earth turns from the dry layer to the damp one between these.
const DRY: f32 = 40.0 / 255.0;
const DAMP: f32 = 128.0 / 255.0;
// What every layer's share is short of. One with less shows nowhere, so its
// textures need no reading.
const LEAST_SHARE: f32 = 0.1;
// Between these distances, in metres, the layers grow to WIDE of their
// repeats, so that the repeat cannot be seen from afar.
const NEAR: f32 = 12.0;
const FAR: f32 = 20.0;
const WIDE: f32 = 0.227;
// How rough standing water is.
const POOL_ROUGHNESS: f32 = 0.06;
// How much of its reflection earth keeps under water, which bends light nearly
// as much as earth does.
const SUNK: f32 = 0.09;
// The most of a height that standing water must rise to cover: 8 mm.
const RELIEF: f32 = 0.16;

// Where a fragment is on the layers, with its derivatives, which must be
// taken outside of branches.
struct Spot {
	near: vec2<f32>,
	near_x: vec2<f32>,
	near_y: vec2<f32>,
	// 0 for the layers' own size, 1 for WIDE of it.
	far: f32,
}

fn color_at(layer: i32, spot: Spot) -> vec4<f32> {
	var texel = vec4<f32>(0.0);
	if (spot.far < 1.0) {
		texel = textureSampleGrad(layer_color, layer_sampler, spot.near, layer, spot.near_x, spot.near_y);
	}
	if (spot.far > 0.0) {
		let wide = textureSampleGrad(layer_color, layer_sampler, spot.near * WIDE, layer, spot.near_x * WIDE, spot.near_y * WIDE);
		texel = mix(texel, wide, spot.far);
	}
	return texel;
}

// A layer's slope in x and y, and its occlusion and roughness in z and w.
fn grain_at(layer: i32, spot: Spot) -> vec4<f32> {
	var texel = vec4<f32>(0.0);
	if (spot.far < 1.0) {
		texel = vec4<f32>(
			textureSampleGrad(layer_normal, layer_sampler, spot.near, layer, spot.near_x, spot.near_y).xy,
			textureSampleGrad(layer_surface, layer_sampler, spot.near, layer, spot.near_x, spot.near_y).xy,
		);
	}
	if (spot.far > 0.0) {
		let wide = vec4<f32>(
			textureSampleGrad(layer_normal, layer_sampler, spot.near * WIDE, layer, spot.near_x * WIDE, spot.near_y * WIDE).xy,
			textureSampleGrad(layer_surface, layer_sampler, spot.near * WIDE, layer, spot.near_x * WIDE, spot.near_y * WIDE).xy,
		);
		texel = mix(texel, wide, spot.far);
	}
	return texel;
}

// Which mip of a layer `size` texels wide the sampler reads, given that it
// takes up to 8 samples along the footprint's long side.
fn layer_mip(spot: Spot, size: f32) -> f32 {
	let across = length(spot.near_x) * size;
	let along = length(spot.near_y) * size;
	let texels = max(min(across, along), max(across, along) / 8.0);
	return clamp(log2(max(texels, 1.0)) + spot.far * log2(WIDE), 0.0, 11.99);
}

// Slow, smooth change over the ground, from 0 to 1.
fn drift(point: vec2<f32>) -> f32 {
	let i = floor(point);
	let f = fract(point);
	let u = f * f * (3.0 - 2.0 * f);
	let near = mix(hash(vec3<f32>(i, 0.0)), hash(vec3<f32>(i + vec2<f32>(1.0, 0.0), 0.0)), u.x);
	let far = mix(hash(vec3<f32>(i + vec2<f32>(0.0, 1.0), 0.0)), hash(vec3<f32>(i + vec2<f32>(1.0, 1.0), 0.0)), u.x);
	return mix(near, far, u.y);
}

// Has `local` say where the vertex is in the space of the whole model, which the
// mask lies in. At `plot` is the way there from the world, if they differ.
fn on_ground(vertex: Varyings, plot: u32) -> Varyings {
	var out = vertex;
	out.local = vertex.world_depth.xyz;
	if (plot != NONE) {
		let place = vec4<f32>(vertex.world_depth.xyz, 1.0);
		out.local.x = dot(data_texel(plot), place);
		out.local.z = dot(data_texel(plot + 1u), place);
	}
	return out;
}

// Ground is never cut out.
fn base_alpha(uv: vec2<f32>) -> f32 {
	return 1.0;
}

// Nor is it skin.
fn thickness_of(in: Varyings) -> f32 {
	return 0.0;
}

// Ground is never cut out, so solid and masked readers are identical.
fn read_surface_solid(in: Varyings, front: bool) -> Surface {
	return read_surface(in, front);
}

fn read_surface(in: Varyings, front: bool) -> Surface {
	var surface = bare_surface(in, front);
	let at = in.local.xz;
	let mask = textureSample(
		ground_mask,
		place_sampler,
		vec2<f32>(at.x - ground.place.x, ground.place.y - at.y) * ground.place.z,
	);
	let spot = Spot(in.uv.xy, dpdx(in.uv.xy), dpdy(in.uv.xy), smoothstep(NEAR, FAR, in.world_depth.w));

	// How much of each layer there is: dry earth, damp earth, and silt.
	let damp = clamp((mask.r - DRY) / (DAMP - DRY), 0.0, 1.0);
	let whole = vec3<f32>((1.0 - mask.g) * (1.0 - damp), (1.0 - mask.g) * damp, mask.g);
	let share = max(whole - LEAST_SHARE, vec3<f32>(0.0));
	let last = i32(ground.place.w);
	let layers = min(vec3<i32>(0, 1, 2), vec3<i32>(last));
	var dry = vec4<f32>(0.0);
	var moist = vec4<f32>(0.0);
	var silt = vec4<f32>(0.0);
	if (share.x > 0.0) {
		dry = color_at(layers.x, spot);
	}
	if (share.y > 0.0) {
		moist = color_at(layers.y, spot);
	}
	if (share.z > 0.0) {
		silt = color_at(layers.z, spot);
	}

	// The taller grain shows more: silt fills the cracks first, and stones
	// stand out of it last. If the tallest took all, the slow swells in a
	// layer's heights would show as patches with hard edges.
	let heights = vec3<f32>(dry.a, moist.a, silt.a);
	let rise = share * (heights + 0.25);
	let shown = max(rise - 0.2 * max(rise.x, max(rise.y, rise.z)), vec3<f32>(0.0));
	let part = shown / (shown.x + shown.y + shown.z);
	var grain = vec4<f32>(0.0);
	if (part.x > 0.0) {
		grain += part.x * grain_at(layers.x, spot);
	}
	if (part.y > 0.0) {
		grain += part.y * grain_at(layers.y, spot);
	}
	if (part.z > 0.0) {
		grain += part.z * grain_at(layers.z, spot);
	}

	// Two waves whose lengths never meet, so nothing seems to repeat.
	let change = drift(at * 0.19) + drift(at.yx * 0.47) - 1.0;
	let color = dry.rgb * part.x + moist.rgb * part.y + silt.rgb * part.z;
	let lit = material.base_color * in.color * in.tint;
	surface.base = vec4<f32>(color * lit.rgb * (1.0 + 0.12 * change), in.tint.a);
	surface.emissive = material.emissive.rgb * material.emissive.w;
	if (in.emissive.w >= 0.0) {
		surface.emissive = in.emissive.rgb * in.emissive.w;
	}
	surface.metallic = 0.0;
	surface.roughness = clamp(grain.w * material.surface.y + 0.04 * change, 0.045, 1.0);
	surface.ao = 1.0 + material.surface.w * (grain.z - 1.0);
	surface.strength = ground.strength.x;

	// Feet press the grain flat. Water stands in its hollows first, level and
	// smooth.
	let press = 1.0 - 0.8 * mask.b;
	let grain_height = RELIEF * press;
	let pool = smoothstep(0.0, 0.1, mask.a * (1.0 + grain_height) - dot(part, heights) * grain_height);
	// Rain, the tide, and the mask wet the same ground. It gets no darker for
	// being wet twice.
	let height = in.world_depth.y;
	let wetness = max(max(mask.r, in.part.z), max(pool, shore_wetness(height)));
	surface = soaked(surface, wetness, ground.wet, ground.strength.y);

	// The layers' bumps lie on the tile's.
	let mip = layer_mip(spot, f32(textureDimensions(layer_normal).x));
	let row = i32(mip);
	let scale = ground.strength.z * press;
	var bump = tangent_normal(grain.xy, scale);
	var spread = scale * dot(part, mix(ground.spread[row].xyz, ground.spread[row + 1].xyz, fract(mip)));
	if ((material.flags.z & 4u) != 0u) {
		let uv = slot_uv(in.uv, material.flags.z, 1024u);
		let texel = textureSample(normal_texture, place_sampler, uv);
		let relief = tangent_normal(texel.xy, material.surface.z);
		bump = vec3<f32>(bump.xy + relief.xy, bump.z * relief.z);
		var relief_spread = 0.0;
		if ((material.flags.z & 32u) != 0u) {
			relief_spread = texel.z;
		} else if ((material.flags.z & 64u) != 0u) {
			let size = vec2<f32>(textureDimensions(normal_texture));
			let footprint = max(length(dpdx(uv) * size), length(dpdy(uv) * size));
			relief_spread = textureSample(spread_texture, place_sampler, uv).r
				* clamp(log2(max(footprint, 1.0)), 0.0, 1.0);
		}
		spread = length(vec2<f32>(spread, relief_spread * material.surface.z));
	}
	let level = vec3<f32>(0.0, 1.0, 0.0);
	surface.n = safe_normalize(mix(bumped(surface, bump), level, pool), surface.geo_n);
	surface.roughness = mix(widened(surface.roughness, spread), POOL_ROUGHNESS, pool);
	surface.ao = mix(surface.ao, 1.0, pool);
	surface.strength = mix(surface.strength, 1.0, pool) * mix(1.0, SUNK, submerged(height));
	return surface;
}
