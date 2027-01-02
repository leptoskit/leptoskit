// Real shadow maps: the sun's cascades and the spot lights' shared atlas,
// both filtered. The maps themselves are drawn with `shadow_csm.wgsl`.

// Where one cascade's map lies in the light's space.
struct Cascade {
	// xyz: from metres to the map's uv and depth; w: how wide a texel is, in
	// metres.
	scale: vec4<f32>,
	// xyz: where the light space's origin falls in the map; w: how far from the
	// point each of four looks lies, in texels. 0 where the sun has a width.
	offset: vec4<f32>,
}

struct LightingHeader {
	// From the world to the light's own axes, in metres: +z toward the sun. Every
	// cascade is aligned with them.
	to_light: mat4x4<f32>,
	cascades: array<Cascade, 4>,
	// View-space far distance of each cascade [0..3].
	cascade_splits: vec4<f32>,
	// x: shadows_enabled (0/1); y, z: more offset toward the light and along
	// the normal, in metres; w: pcf_radius, in texels.
	shadow_params: vec4<f32>,
	// x: cascade_count; y: inv_csm_resolution; z: the tangent of half the sun's
	// width; w: light_count.
	shadow_extra: vec4<f32>,
	// x: near; y: far; z: inv_log_far_over_near; w: viewport_w.
	cluster_params: vec4<f32>,
	// x: viewport_h; y: local_shadow_count; z: viewport_x; w: viewport_y.
	cluster_params2: vec4<f32>,
	local_shadow_vp: array<mat4x4<f32>, 16>,
	// xy: atlas tile uv origin; z: its size; w: how wide a texel is one metre
	// from the lamp, in metres.
	local_shadow_rect: array<vec4<f32>, 16>,
}

// Whether this pipeline reads shadow maps at all. The renderer has a second set
// of pipelines without, for scenes that have lamps and no shadows: code that is
// compiled in costs a frame time even where it is never run.
override SHADOW_MAPS: bool = true;
// Whether this pipeline draws a quarter-height blurred planar water reflection:
// skips expensive far-blocker PCSS search/Vogel penumbra while keeping exact
// cascade coverage and 16-texel B-spline close filtering.
override REFLECTION: bool = false;

@group(3) @binding(0) var<uniform> lighting: LightingHeader;
@group(3) @binding(4) var csm_shadow_map: texture_depth_2d_array;
@group(3) @binding(5) var shadow_cmp_sampler: sampler_comparison;
@group(3) @binding(6) var local_shadow_atlas: texture_depth_2d;
@group(3) @binding(7) var shadow_depth_sampler: sampler;

// How a shadow gets its soft edge.
//
// The sun is a disc. Seen past an edge d metres away, it is partly hidden over a
// band as wide as d times the disc's width. So a post's shadow is sharp at its
// foot and soft at its far end, and a gap between leaves throws a round spot,
// not the gap's own shape. That band is a blocker's blur.
//
// What stands close blurs by less than a texel. Its edge is drawn as soft as three
// texels all the same, or the map's grid would show as steps. What stands further
// off is looked for first. Its mean blur says how wide to filter, and in which
// map: the coarsest whose texels the blur still covers.
//
// Close and far are kept apart because a map keeps only what is nearest to the
// sun. With one mean for both, a blade of grass would sharpen the shadow of the
// tree behind it.
//
// All reads are written out, not looped over a table: measured on an M4, looking
// up points in a constant array took more than half of what a shadow cost.

// The blur, in texels, at which a blocker starts to count as far. It stops
// counting as close over the next half texel.
const FAR_BLUR: f32 = 1.1;

// How far off a point each map is searched, in its texels: from this to twice as
// far. Each map's texels are at least twice as wide as those of the one before,
// so three maps leave little unsearched.
const SEARCH: f32 = 1.5;

// How much of a disc one look stands for, for a look this many texels off: the
// disc's area over the square of that.
const SEARCH_AREA: f32 = 2.4;

// How many of a map's texels a blur has to cover to be read there.
const COARSE_BLUR: f32 = 2.5;

// How far a surface is raised off itself, in texels, and how much nearer to the
// sun a close blocker has to be, in metres. A shadow starts this close to the
// foot of what casts it.
const RAISE: f32 = 0.25;
const CLEAR: f32 = 0.002;

// How far from their middle four pixels may lie, in texels, to read a close edge
// together. Further apart, a texel is too small to see.
const TOGETHER: f32 = 2.0;

// How far off, in texels, what casts a shadow still counts as in touch with the
// surface. It stops over as much again.
const CONTACT: f32 = 8.0;

// How much of the way to the sun, along the edge of its disc, a blocker has to
// stand to count where the filter reads. The whole way would be exact, but a map
// does not say what stands under what it shows, and that would then let light in.
const CONE: f32 = 0.12;

// The steepest slope that is followed, as the cosine between the surface and
// the light.
const LEAST_COSINE: f32 = 0.01;

// How much further towards the sun a bent surface may come than a circle of its bend
// does. Triangles are flat where their normals bend, and 1 would show each of them.
const BENDS: f32 = 2.5;

// What bends gets less steep the further it is followed. This is how steep it still is
// where the filter reads furthest, some six texels off, next to within one texel.
const FURTHEST_STEEP: f32 = 0.4;

// A rise in metres that no surface has within a few texels: that of a plane, which
// nothing holds back.
const UNBENT: f32 = 1.0e4;

// The share of each cascade, at its far end, that eases into the next one, and
// of the last that eases into light: `CASCADE_BLEND` in lighting.rs.
const CASCADE_BLEND: f32 = 0.1;

fn turned(offset: vec2<f32>, turn: vec2<f32>) -> vec2<f32> {
	return vec2<f32>(offset.x * turn.x - offset.y * turn.y, offset.x * turn.y + offset.y * turn.x);
}

// The quarter turn that each of four pixels, or of four looks, adds.
fn quarter_turn(place: vec2<f32>) -> vec2<f32> {
	let along = 1.0 - 2.0 * place.x;
	return select(vec2<f32>(along, 0.0), vec2<f32>(0.0, along), place.y > 0.5);
}

// Where a point lies in a cascade's map: its uv and depth.
fn in_cascade(point: vec3<f32>, cascade: u32) -> vec3<f32> {
	let map = lighting.cascades[cascade];
	return point * map.scale.xyz + map.offset.xyz;
}

// Whether a cascade's map covers a place, with the texels around it.
fn is_covered(at: vec3<f32>) -> bool {
	let border = 4.0 * lighting.shadow_extra.y;
	return all(abs(at.xy - 0.5) <= vec2<f32>(0.5 - border)) && at.z < 1.0;
}

// The sum of the blurs of the far blockers among four texels, in texels, each by
// its weight, and the sum of the weights. A blocker counts where it blurs as far
// as the look is off, and weighs as much as the look's share of its blur.
fn far_blockers(blur: vec4<f32>, off: f32, area: f32) -> vec2<f32> {
	let counts = blur >= vec4<f32>(max(off - 1.0, FAR_BLUR));
	let weights = select(vec4<f32>(0.0), min(vec4<f32>(area) / (blur * blur), vec4<f32>(1.0)), counts);
	return vec2<f32>(dot(weights, blur), dot(weights, vec4<f32>(1.0)));
}

// What stands at four texels of a map, in the order of `textureGather`.
struct Look {
	// How much of the sun each takes away, if it stands close. Below 0 for texels
	// that were not read.
	shade: vec4<f32>,
	// Whether those are in touch with the surface, from 0 to 1.
	contact: f32,
	// What stands far: the sum of its blurs, in metres, and of their weights.
	far: vec2<f32>,
}

// Looks for what stands far, `off` texels to one side of a point, in the map of a
// cascade. For a cascade past the last one it looks further off in the last.
fn look_beside(point: vec3<f32>, cascade: u32, last: u32, way: vec2<f32>, off: f32) -> vec2<f32> {
	let layer = min(cascade, last);
	let texels = off * f32(1u << (cascade - layer));
	let map = lighting.cascades[layer];
	let at = in_cascade(point, layer);
	let depths = textureGather(
		csm_shadow_map,
		shadow_depth_sampler,
		at.xy + way * (texels * lighting.shadow_extra.y),
		i32(layer),
	);
	let blur = (depths - at.z) * (lighting.shadow_extra.z / (map.scale.z * map.scale.w));
	return far_blockers(blur, texels, SEARCH_AREA * texels * texels) * vec2<f32>(map.scale.w, 1.0);
}

// Where a point lies in the map of a cascade, in texels from the middle of the
// first one.
fn in_texels(point: vec2<f32>, cascade: u32) -> vec2<f32> {
	let map = lighting.cascades[cascade];
	return (point * map.scale.xy + map.offset.xy) / lighting.shadow_extra.y - 0.5;
}

// How much nearer to the sun a bent surface comes at most, in metres, over a way of
// `across` metres to the side. By the edge of shade a plane comes nearer by a hundred
// times that. But what bends soon turns to face the sun: a ball comes nearer by the root
// of 2 x its radius x `across`. Without this, a whole head was no more than the slope of
// its own nose, and the sun came through it.
fn rise_over(across: f32, bend: f32) -> f32 {
	return BENDS * sqrt(2.0 * across / max(bend, 1.0e-8));
}

// Looks at four texels near a point, `base` and the next ones, for what stands
// close, and for what stands far right over them. `rise` is `rise_over` a texel.
fn look_at(point: vec3<f32>, facing: vec3<f32>, rise: f32, cascade: u32, base: vec2<f32>) -> Look {
	let map = lighting.cascades[cascade];
	let texel = map.scale.w;
	let depth = point.z * map.scale.z + map.offset.z;
	let around = textureGather(
		csm_shadow_map,
		shadow_depth_sampler,
		(base + 1.0) * lighting.shadow_extra.y,
		i32(cascade),
	);

	// Where the surface climbs toward the light from texel to texel, each is held
	// against the surface as it is there. Where it falls, against the point: what
	// lies below that, such as the ground at the foot of a wall, is not in its way.
	let first = base - in_texels(point.xy, cascade) - facing.xy * vec2<f32>(RAISE, -RAISE);
	let along = facing.x * (first.x + vec4<f32>(0.0, 1.0, 1.0, 0.0))
		- facing.y * (first.y + vec4<f32>(1.0, 1.0, 0.0, 0.0));
	// The line that lies on the curve of `rise_over` a texel off, and above it elsewhere:
	// a root for each texel cost 0.1 ms more on an M4.
	let climb = max(along * (texel / max(facing.z, LEAST_COSINE)), (along - 1.0) * (0.5 * rise));
	let away = (around - depth) / map.scale.z - facing.z * RAISE * texel;
	let blur = away * (lighting.shadow_extra.z / texel);
	let is_close = clamp((FAR_BLUR + 0.5 - blur) * 2.0, vec4<f32>(0.0), vec4<f32>(1.0));

	var found: Look;
	found.shade = select(vec4<f32>(0.0), is_close, away + min(climb, vec4<f32>(0.0)) > vec4<f32>(CLEAR));
	let casting = select(vec4<f32>(0.0), away, found.shade > vec4<f32>(0.0));
	let furthest = max(max(casting.x, casting.y), max(casting.z, casting.w));
	found.contact = clamp(2.0 - furthest / (CONTACT * texel), 0.0, 1.0);
	found.far = far_blockers(blur, 0.0, 4.0) * vec2<f32>(texel, 1.0);
	return found;
}

// Where a point is held against the texels of a map, given where it lies. It is
// raised to one side as well, or its shadow would start late at the foot of what
// casts it. What casts from further off that would only move.
fn raised(own: vec2<f32>, facing: vec3<f32>, contact: f32) -> vec2<f32> {
	return own + facing.xy * vec2<f32>(RAISE, -RAISE) * contact;
}

// How much of the sun the four texels of a look take away from a point `part` of
// the way from the first of them to the last: an edge one texel wide.
fn blended(shade: vec4<f32>, part: vec2<f32>) -> f32 {
	let place = clamp(part, vec2<f32>(0.0), vec2<f32>(1.0));
	let rows = mix(shade.wx, shade.zy, place.x);
	return mix(rows.x, rows.y, place.y);
}

// How much each of two texels in a row counts for a point, the first of them `off`
// from it: a quadratic B-spline, the smoothest edge that three texels can make.
fn soft_weights(off: f32) -> vec2<f32> {
	let away = abs(vec2<f32>(off, off + 1.0));
	let rim = max(1.5 - away, vec2<f32>(0.0));
	return select(0.5 * rim * rim, 0.75 - away * away, away < vec2<f32>(0.5));
}

// What the four texels of a look add to such an edge for a point that the first of
// them is `off` from, and how much they count.
fn softened(shade: vec4<f32>, off: vec2<f32>) -> vec2<f32> {
	let across = soft_weights(off.x);
	let down = soft_weights(off.y);
	let weights = select(across.xyyx * down.yyxx, vec4<f32>(0.0), shade < vec4<f32>(0.0));
	return vec2<f32>(dot(weights, shade), dot(weights, vec4<f32>(1.0)));
}

// Looks for what stands far to one side of a point, in the map of a cascade and in
// the next two. Each is a third of the way further round, so that the looks of four
// pixels go twelve ways.
fn look_around(point: vec3<f32>, cascade: u32, last: u32, turn: vec2<f32>, off: f32) -> vec2<f32> {
	return look_beside(point, cascade, last, turn, off)
		+ look_beside(point, cascade + 1u, last, turned(vec2<f32>(0.8660254, 0.5), turn), off)
		+ look_beside(point, cascade + 2u, last, turned(vec2<f32>(0.5, 0.8660254), turn), off);
}

// What every read of the filter shares.
struct Filter {
	// The point in the map: its uv, and a depth that clears its own surface.
	at: vec3<f32>,
	layer: i32,
	// How the surface's own depth changes over a texel.
	lean: vec2<f32>,
	// How much nearer to the sun a blocker has to be for each texel off.
	cone: f32,
	// How far the filter reads, in texels, and which way it is turned.
	turn: vec2<f32>,
	radius: f32,
}

// One read of the filter, `share` of its radius off: the length of `offset`.
fn filter_read(reads: Filter, offset: vec2<f32>, share: f32) -> f32 {
	let off = turned(offset, reads.turn) * reads.radius;
	let nearer = min(dot(off, reads.lean), 0.0) + max(share * reads.radius - 1.5, 0.0) * reads.cone;
	return textureSampleCompareLevel(
		csm_shadow_map,
		shadow_cmp_sampler,
		reads.at.xy + off * lighting.shadow_extra.y,
		reads.layer,
		reads.at.z + nearer,
	);
}

// How much of the sun gets past what stands far, given its mean blur in metres:
// eight points of a Vogel disc, which shows no grid. `steepest` is the most that the
// surface comes nearer to the sun over a texel, for each metre.
fn filter_far(point: vec3<f32>, facing: vec3<f32>, steepest: f32, cascade: u32, last: u32, blur: f32, turn: vec2<f32>) -> f32 {
	let least = COARSE_BLUR * vec3<f32>(
		lighting.cascades[1].scale.w,
		lighting.cascades[2].scale.w,
		lighting.cascades[3].scale.w,
	);
	let coarser = select(
		vec3<u32>(0u),
		vec3<u32>(1u),
		(vec3<f32>(blur) >= least) & (vec3<u32>(last) >= vec3<u32>(1u, 2u, 3u)),
	);
	let layer = clamp(coarser.x + coarser.y + coarser.z, cascade, last);
	let map = lighting.cascades[layer];
	let texel = map.scale.w;
	let texels = blur / texel;

	var reads: Filter;
	let steep = min(1.0 / max(facing.z, LEAST_COSINE), FURTHEST_STEEP * steepest) * texel;
	reads.lean = facing.xy * vec2<f32>(-steep, steep) * map.scale.z;
	reads.at = point * map.scale.xyz + map.offset.xyz;
	reads.at.z -= abs(reads.lean.x) + abs(reads.lean.y);
	reads.layer = i32(layer);
	reads.cone = CONE * texel * map.scale.z / lighting.shadow_extra.z;
	reads.turn = turn;
	// A disc varies by a quarter of its radius squared, and the sampler's own blend
	// by 1/12 of a texel, which is taken off.
	reads.radius = sqrt(max(texels * texels - 1.0 / 3.0, 0.0));

	return (filter_read(reads, vec2<f32>(0.2500, 0.0000), 0.2500)
		+ filter_read(reads, vec2<f32>(-0.3193, 0.2925), 0.4330)
		+ filter_read(reads, vec2<f32>(0.0489, -0.5569), 0.5590)
		+ filter_read(reads, vec2<f32>(0.4024, 0.5249), 0.6614)
		+ filter_read(reads, vec2<f32>(-0.7385, -0.1306), 0.7500)
		+ filter_read(reads, vec2<f32>(0.6996, -0.4450), 0.8292)
		+ filter_read(reads, vec2<f32>(-0.2340, 0.8705), 0.9014)
		+ filter_read(reads, vec2<f32>(-0.4463, -0.8593), 0.9682)) * 0.125;
}

// A point of the world in the light's space, with the offsets that the app adds.
fn lit_point(world_position: vec3<f32>, facing: vec3<f32>) -> vec3<f32> {
	return (lighting.to_light * vec4<f32>(world_position, 1.0)).xyz
		+ facing * lighting.shadow_params.z
		+ vec3<f32>(0.0, 0.0, lighting.shadow_params.y);
}

// The first cascade that reaches a distance ahead of the main view. `sooner`, a
// share of a cascade's length, ends each one early.
fn cascade_at(view_depth: f32, last: u32, sooner: f32) -> u32 {
	let passed = select(
		vec4<f32>(0.0),
		vec4<f32>(1.0),
		vec4<f32>(view_depth) >= lighting.cascade_splits * (1.0 - sooner),
	);
	return min(u32(dot(passed, vec4<f32>(1.0))), last);
}

// Of `cascade` and the ones after it, the first whose map covers a point, or the
// last one. The main view's own points are always covered. Another view, such as a
// reflection, can see one that the map for its distance leaves out. Three maps are
// tried and not all in a loop, which cost 0.1 ms more on an M4.
fn covering(point: vec3<f32>, cascade: u32, last: u32) -> u32 {
	let next = min(cascade + 1u, last);
	let or_later = select(last, next, is_covered(in_cascade(point, next)));
	return select(or_later, cascade, is_covered(in_cascade(point, cascade)));
}

// How much of a shadow is left this far ahead: none where the last cascade ends.
fn shadow_left(view_depth: f32, last: u32) -> f32 {
	return clamp((1.0 - view_depth / lighting.cascade_splits[last]) / CASCADE_BLEND, 0.0, 1.0);
}

// The mean over the four pixels that are shaded together. `side` is half the way
// to the other pixel, along x and along y.
fn quad_mean(value: vec4<f32>, side: vec2<f32>) -> vec4<f32> {
	let row = value + dpdxFine(value) * side.x;
	return row + dpdyFine(row) * side.y;
}

// How much of the sun the looks of four pixels take away together, sixteen texels
// in a square. `off` is how far this pixel's own four lie from its point, and
// `corner` on which side of the others' they do.
fn softened_together(shade: vec4<f32>, off: vec2<f32>, corner: vec2<f32>, side: vec2<f32>) -> f32 {
	let beside = shade + dpdxFine(shade) * side.x * 2.0;
	let below = shade + dpdyFine(shade) * side.y * 2.0;
	let across = beside + dpdyFine(beside) * side.y * 2.0;
	let other = off - corner * 2.0;
	let sum = softened(shade, off)
		+ softened(beside, vec2<f32>(other.x, off.y))
		+ softened(below, vec2<f32>(off.x, other.y))
		+ softened(across, other);
	return sum.x / max(sum.y, 1.0e-4);
}

// `sun_visibility` for a surface that is drawn: the four pixels that are shaded
// together share the work, so each reads a quarter as much. `pixel` is the
// fragment's `@builtin(position)`, and `phase`, from 0 to 1, gives each frame
// another pattern where frames are mixed.
//
// It takes derivatives, so a fragment shader has to call it where all of its
// fragments go. Look the sun up before anything that need not come first, too:
// on an M4, after the material's textures, it cost 0.4 ms more at 1920×1080.
fn sun_visibility_at(
	pixel: vec2<f32>,
	phase: f32,
	world_position: vec3<f32>,
	normal: vec3<f32>,
	bend: f32,
	view_depth: f32,
) -> f32 {
	if (!SHADOW_MAPS || lighting.shadow_params.x < 0.5) {
		return 1.0;
	}
	if (REFLECTION) {
		let facing = (lighting.to_light * vec4<f32>(normal, 0.0)).xyz;
		if (facing.z < 0.0) {
			return 0.0;
		}
		let last = u32(lighting.shadow_extra.x + 0.5) - 1u;
		let left = shadow_left(view_depth, last);
		if (left <= 0.0) {
			return 1.0;
		}
		let point = lit_point(world_position, facing);
		let cascade = covering(point, cascade_at(view_depth, last, 0.0), last);
		let at = in_cascade(point, cascade);
		if (!is_covered(at)) {
			return 1.0;
		}
		let map = lighting.cascades[cascade];
		let bias = (facing.z * RAISE * map.scale.w + CLEAR) * map.scale.z;
		let lit = textureSampleCompareLevel(
			csm_shadow_map,
			shadow_cmp_sampler,
			at.xy,
			i32(cascade),
			at.z + bias,
		);
		return mix(1.0, lit, left);
	}
	let quad = floor(pixel * 0.5);
	let place = floor(pixel) - quad * 2.0;
	let side = (0.5 - place) * vec2<f32>(dpdxFine(place.x), dpdyFine(place.y));
	// Interleaved gradient noise: neighbours differ much, and a mean over a few
	// of them little.
	let noise = fract(52.9829189 * fract(dot(quad, vec2<f32>(0.06711056, 0.00583715))) + phase);
	// Up to a quarter turn more, without the sine and cosine, which are slow.
	let turn = turned(quarter_turn(place), vec2<f32>(1.0 - noise * noise, 2.0 * noise) / (1.0 + noise * noise));

	let facing = (lighting.to_light * vec4<f32>(normal, 0.0)).xyz;
	let point = lit_point(world_position, facing);
	let last = u32(lighting.shadow_extra.x + 0.5) - 1u;
	let left = shadow_left(view_depth, last);

	// The four pixels lie on one triangle, also at its edges, and read one map. The
	// noise mixes each cascade into the next one.
	let middle = quad_mean(vec4<f32>(point, view_depth), side);
	let cascade = covering(middle.xyz, cascade_at(middle.w, last, CASCADE_BLEND * noise), last);
	let map = lighting.cascades[cascade];
	let has_width = map.offset.w <= 0.0;

	// Close together, they read four texels each around their middle, against the
	// depth there: with one of its own for each, their marks would show.
	let facing_it = f32(facing.z >= 0.0);
	let spread = quad_mean(vec4<f32>(abs(point.xy - middle.xy), facing_it, 0.0), side);
	let together = has_width && max(spread.x, spread.y) < TOGETHER * map.scale.w;
	let own = in_texels(point.xy, cascade);
	let aimed = own + turned(vec2<f32>(0.7071068), turn) * map.offset.w;
	let center = floor(in_texels(middle.xy, cascade));
	let corner = place * 2.0 - 1.0;
	let base = select(floor(aimed), center + corner, together);

	// The far side of a surface is in its own shade, whatever the map says. But by the
	// edge of shade, a pixel that is on it still reads for the others of its four: their
	// own texels alone can all be too far off to count.
	let reads = spread.z > 0.0 && left > 0.0 && is_covered(in_cascade(point, cascade));
	let has_sun_width = !REFLECTION && lighting.shadow_extra.z > 0.0;
	let rise = rise_over(map.scale.w, bend);
	var found = Look(vec4<f32>(-1.0), 0.0, vec2<f32>(0.0));
	if (reads) {
		found = look_at(select(point, middle.xyz, together), facing, rise, cascade, base);
		if (has_sun_width) {
			found.far += look_around(point, cascade, last, turn, SEARCH * (1.0 + noise));
		}
	}
	let weight = f32(reads);
	let shared_look = quad_mean(vec4<f32>(found.far, found.contact, weight), side);
	var past = 1.0;
	if (has_sun_width && reads && shared_look.y > 0.0) {
		past = filter_far(point, facing, rise / map.scale.w, cascade, last, shared_look.x / shared_look.y, turn);
	}

	let sharp = blended(found.shade, raised(aimed, facing, found.contact) - base);
	let shared_past = quad_mean(vec4<f32>(past, sharp, 1.0, 0.0) * weight, side) / max(shared_look.w, 1.0e-4);
	let at = clamp(raised(own, facing, shared_look.z / max(shared_look.w, 1.0e-4)), center - 0.5, center + 1.5);
	let soft = softened_together(found.shade, base - at, corner, side);
	let shade = select(select(shared_past.y, sharp, has_width), soft, together);
	let lit = select(1.0, min(1.0 - shade, shared_past.x), reads);
	return select(mix(1.0, lit, left), 0.0, facing.z < 0.0);
}

// All that `sun_visibility` reads of one cascade: what four pixels find together,
// and what one of them filters. The looks are a loop because written out they took
// twice as long on an M4.
fn sun_past(point: vec3<f32>, facing: vec3<f32>, cascade: u32, last: u32) -> f32 {
	// Without a width, the sun needs four looks close by and none further off.
	let radius = lighting.cascades[cascade].offset.w;
	let has_width = radius <= 0.0;
	let own = in_texels(point.xy, cascade);
	var near = vec2<f32>(0.0);
	var far = vec2<f32>(0.0);
	for (var index = 0u; index < 4u; index += 1u) {
		let place = vec2<f32>(f32(index & 1u), f32(index >> 1u));
		let turn = quarter_turn(place);
		if (has_width) {
			let base = floor(own) + place * 2.0 - 1.0;
			let found = look_at(point, facing, UNBENT, cascade, base);
			near += softened(found.shade, base - raised(own, facing, found.contact));
			far += found.far + look_around(point, cascade, last, turn, SEARCH * 1.5);
		} else {
			let aimed = own + turned(vec2<f32>(0.7071068), turn) * radius;
			let found = look_at(point, facing, UNBENT, cascade, floor(aimed));
			near += vec2<f32>(blended(found.shade, raised(aimed, facing, found.contact) - floor(aimed)), 1.0);
			far += found.far;
		}
	}
	let lit = 1.0 - near.x / max(near.y, 1.0e-4);
	if (far.y <= 0.0) {
		return lit;
	}
	return min(lit, filter_far(point, facing, UNBENT, cascade, last, far.x / far.y, vec2<f32>(1.0, 0.0)));
}

// How much of the sun reaches a point, from 0 to 1. Takes no material or
// varyings, so anything drawn in the scene can ask, from any stage.
//
// `normal` is the surface's own, before any normal map: the maps know nothing of
// the bumps that one paints on. For a point in the air give it a length of zero,
// and for light through a leaf, the normal of the leaf's sunlit side.
// `view_depth` chooses the finest map for the main view; another view, such as a
// reflection, gets the first map that covers the point, and light past the last
// one.
fn sun_visibility(world_position: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	if (!SHADOW_MAPS || lighting.shadow_params.x < 0.5) {
		return 1.0;
	}
	let facing = (lighting.to_light * vec4<f32>(normal, 0.0)).xyz;
	if (facing.z < 0.0) {
		return 0.0;
	}
	let point = lit_point(world_position, facing);
	let last = u32(lighting.shadow_extra.x + 0.5) - 1u;
	let left = shadow_left(view_depth, last);
	if (left <= 0.0) {
		return 1.0;
	}
	let cascade = covering(point, cascade_at(view_depth, last, 0.0), last);
	if (!is_covered(in_cascade(point, cascade))) {
		return 1.0;
	}
	var lit = sun_past(point, facing, cascade, last);

	// Eases into the next map toward the end of this one.
	let into = (view_depth / lighting.cascade_splits[cascade] - 1.0) / CASCADE_BLEND + 1.0;
	if (into > 0.0 && cascade < last && is_covered(in_cascade(point, cascade + 1u))) {
		lit = mix(lit, sun_past(point, facing, cascade + 1u, last), min(into, 1.0));
	}
	return mix(1.0, lit, left);
}

fn local_sample(at: vec2<f32>, depth: f32) -> f32 {
	return textureSampleCompareLevel(local_shadow_atlas, shadow_cmp_sampler, at, depth);
}

fn sample_local_shadow(world_pos: vec3<f32>, normal: vec3<f32>, slot: u32) -> f32 {
	if (!SHADOW_MAPS) {
		return 1.0;
	}
	let away = (lighting.local_shadow_vp[slot] * vec4<f32>(world_pos, 1.0)).w;
	if (away <= 1.0e-4) {
		return 1.0;
	}
	let rect = lighting.local_shadow_rect[slot];
	// Raised as if the light always grazed it, since the slot does not say where
	// its lamp is. The texels are small this close.
	let raise = (lighting.shadow_params.w + 1.5) * rect.w * away + lighting.shadow_params.z;
	let clip = lighting.local_shadow_vp[slot] * vec4<f32>(world_pos + normal * raise, 1.0);
	let ndc = clip.xyz / max(clip.w, 1.0e-4);
	let local_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
	if (any(local_uv < vec2<f32>(0.002)) || any(local_uv > vec2<f32>(0.998)) || ndc.z <= 0.0 || ndc.z >= 1.0) {
		return 1.0;
	}
	let at = rect.xy + local_uv * rect.z;
	let radius = lighting.shadow_params.w * (1.0 / 2048.0);
	return (local_sample(at, ndc.z)
		+ local_sample(at + vec2<f32>(0.333, 0.0) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(-0.348, 0.324) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(0.049, -0.575) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(0.453, 0.491) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(-0.742, -0.072) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(0.506, -0.642) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(0.135, 0.871) * radius, ndc.z)
		+ local_sample(at + vec2<f32>(-0.785, -0.520) * radius, ndc.z)) * (1.0 / 9.0);
}
