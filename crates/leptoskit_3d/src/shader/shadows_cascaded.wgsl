// Real shadow maps: the sun's cascades and the spot lights' shared atlas,
// both filtered. The maps themselves are drawn with `shadow_csm.wgsl`.

// Where one cascade's map lies in the light's space.
struct Cascade {
	// xyz: from metres to the map's uv and depth; w: how far a surface that the
	// light grazes is raised for this map, in metres.
	scale: vec4<f32>,
	// xyz: where the light space's origin falls in the map; w: how far the
	// filter reads, in uv.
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
	// x: cascade_count; y: inv_csm_resolution; z: unused; w: light_count.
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

@group(3) @binding(0) var<uniform> lighting: LightingHeader;
@group(3) @binding(4) var csm_shadow_map: texture_depth_2d_array;
@group(3) @binding(5) var shadow_cmp_sampler: sampler_comparison;
@group(3) @binding(6) var local_shadow_atlas: texture_depth_2d;

// Both filters read nine points of a Vogel disk, which shows no grid. They are
// written out, not looped over a table: measured on an M4, looking the points up
// in a constant array took more than half of what reading a shadow cost.

// How a surface is kept from shading itself.
//
// A map holds one depth for each texel. Where light grazes a surface, the
// surface climbs far toward the light within the texels a filter reads. Raised
// along its normal by as far as the filter reaches, a point clears all of them
// at any slope. A map with bigger texels raises it by more, so this one offset
// does for every map, and it never moves a shadow off its foot: level ground is
// only raised.
//
// The normal must be the surface's own, not a normal map's: the maps know
// nothing of the bumps that one paints on.

fn sun_sample(at: vec2<f32>, cascade: u32, depth: f32) -> f32 {
	return textureSampleCompareLevel(csm_shadow_map, shadow_cmp_sampler, at, i32(cascade), depth);
}

// How much of the sun one cascade says reaches a place in its map.
fn sun_filtered(at: vec3<f32>, cascade: u32) -> f32 {
	let radius = lighting.cascades[cascade].offset.w;
	// What stands nearer to the sun than the map begins is drawn at its start.
	let depth = max(at.z, 0.0);
	// The outermost samples come first. Where they agree the point is wholly
	// in light or wholly in shade, as most are, and the rest would only say so
	// again.
	let outer = sun_sample(at.xy + vec2<f32>(-0.742, -0.072) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(0.506, -0.642) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(0.135, 0.871) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(-0.785, -0.520) * radius, cascade, depth);
	if (outer <= 0.0 || outer >= 4.0) {
		return outer * 0.25;
	}
	let inner = sun_sample(at.xy, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(0.333, 0.0) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(-0.348, 0.324) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(0.049, -0.575) * radius, cascade, depth)
		+ sun_sample(at.xy + vec2<f32>(0.453, 0.491) * radius, cascade, depth);
	return (outer + inner) * (1.0 / 9.0);
}

// The uv and depth of a point in a cascade's map. `raise` is which way, and by
// how much of the map's own offset, the point is moved off its surface.
fn in_cascade(point: vec3<f32>, raise: vec3<f32>, cascade: u32) -> vec3<f32> {
	let map = lighting.cascades[cascade];
	return (point + raise * map.scale.w) * map.scale.xyz + map.offset.xyz;
}

// Whether a cascade's map covers a place, with all that the filter reads.
fn is_covered(at: vec3<f32>, cascade: u32) -> bool {
	let border = lighting.cascades[cascade].offset.w + lighting.shadow_extra.y;
	return all(abs(at.xy - 0.5) <= vec2<f32>(0.5 - border)) && at.z < 1.0;
}

// The share of each cascade, at its far end, that eases into the next one:
// `CASCADE_BLEND` in lighting.rs.
const CASCADE_BLEND: f32 = 0.1;

// How much of the sun reaches a point, from 0 to 1. Takes no material or
// varyings, so anything drawn in the scene can ask.
//
// `normal` is the surface's own, before any normal map. For a point in the air
// give it a length of zero, and for light through a leaf, the normal of the
// leaf's sunlit side. `view_depth` chooses the finest map for the main view;
// another view, such as a reflection, gets the first map that covers the point,
// and light past the last one.
fn sun_visibility(world_position: vec3<f32>, normal: vec3<f32>, view_depth: f32) -> f32 {
	if (!SHADOW_MAPS || lighting.shadow_params.x < 0.5) {
		return 1.0;
	}
	let facing = (lighting.to_light * vec4<f32>(normal, 0.0)).xyz;
	// The far side of a surface is in its own shade, whatever the map says.
	if (facing.z < 0.0) {
		return 0.0;
	}
	// The more the light grazes a surface, the more it has to be raised.
	let raise = facing * max(length(facing.xy), 0.3);
	let point = (lighting.to_light * vec4<f32>(world_position, 1.0)).xyz
		+ facing * lighting.shadow_params.z
		+ vec3<f32>(0.0, 0.0, lighting.shadow_params.y);

	let last = u32(lighting.shadow_extra.x + 0.5) - 1u;
	let passed = select(vec4<f32>(0.0), vec4<f32>(1.0), vec4<f32>(view_depth) >= lighting.cascade_splits);
	var cascade = min(u32(dot(passed, vec4<f32>(1.0))), last);
	var at = in_cascade(point, raise, cascade);
	while (!is_covered(at, cascade)) {
		if (cascade == last) {
			return 1.0;
		}
		cascade += 1u;
		at = in_cascade(point, raise, cascade);
	}
	let lit = sun_filtered(at, cascade);

	// Eases into the next map toward the end of this one.
	let past = (view_depth / lighting.cascade_splits[cascade] - 1.0) / CASCADE_BLEND + 1.0;
	if (past <= 0.0 || cascade == last) {
		return lit;
	}
	let beyond = in_cascade(point, raise, cascade + 1u);
	if (!is_covered(beyond, cascade + 1u)) {
		return lit;
	}
	return mix(lit, sun_filtered(beyond, cascade + 1u), min(past, 1.0));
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
