// Local exposure: lifts shade and holds back bright parts, by how bright what is
// around them is. Goes after `post.wgsl`.
//
// Brightness is in stops from middle grey. A guided filter of it with itself (He,
// Sun, and Tang, 2010) says how bright a pixel's surroundings are: `a` times its
// own brightness, plus `b`. Where little differs, `a` is near 0, and that is the
// mean of a large box. Where a roof meets the sky, `a` is near 1, and each side
// keeps its own brightness, so there is no halo.
//
// `a` and `b` are means over that box and change slowly, so they are worked out on a
// grid of few cells. The pixel's own brightness never comes from the grid, so edges
// stay as sharp as the picture is.

struct LocalExposure {
	// xy: the size of a cell, in uv; zw: half of the box, in cells.
	grid: vec4<f32>,
	// x: the square of how many stops make an edge; y: how much small contrasts
	// grow; zw: the least and the most stops to change anything by.
	amounts: vec4<f32>,
	// The curve, as eight stretches: the stop where each starts, how many it is
	// long, and how much more it lifts with each.
	starts: array<vec4<f32>, 2>,
	lengths: array<vec4<f32>, 2>,
	slopes: array<vec4<f32>, 2>,
	// x: the lift where the curve starts; y: the stop from which on small contrasts
	// stay as they are; z: by how much more they grow with each stop below it.
	ends: vec4<f32>,
}

@group(1) @binding(0) var<uniform> local: LocalExposure;
@group(1) @binding(1) var grid: texture_2d<f32>;
// Past its edges it shows the picture mirrored.
@group(1) @binding(2) var mirrored: sampler;

fn stops(color: vec3<f32>) -> f32 {
	return log2(clamp(luminance(color), 1.0e-6, 1.0e6) / 0.18);
}

// The stops of the pixel at `place`, and their square.
fn light_at(place: vec2<f32>) -> vec2<f32> {
	let hdr = textureLoad(src_tex, vec2<i32>(place), 0).rgb;
	let own = stops(max(hdr, vec3<f32>(0.0)) * exposure());
	return vec2<f32>(own, own * own);
}

// How bright each sixteenth of a cell is: the mean of four of its pixels, and that
// of their squares.
@fragment
fn fs_light(in: FullscreenOut) -> @location(0) vec4<f32> {
	let size = vec2<f32>(textureDimensions(src_tex));
	let place = in.uv * size;
	let off = local.grid.xy * size * 0.0625;
	let other = vec2<f32>(off.x, -off.y);
	let sum = light_at(place - off) + light_at(place + off) + light_at(place - other) + light_at(place + other);
	return vec4<f32>(sum * 0.25, 0.0, 1.0);
}

// The mean of a cell's sixteen parts. One read between four of them gives those.
@fragment
fn fs_gather(in: FullscreenOut) -> @location(0) vec4<f32> {
	let off = local.grid.xy * 0.25;
	let other = vec2<f32>(off.x, -off.y);
	let sum = textureSampleLevel(grid, mirrored, in.uv - off, 0.0) + textureSampleLevel(grid, mirrored, in.uv + off, 0.0)
		+ textureSampleLevel(grid, mirrored, in.uv - other, 0.0) + textureSampleLevel(grid, mirrored, in.uv + other, 0.0);
	return sum * 0.25;
}

// The two cells on each side of the middle that are `near` and one more away, as far
// as the box reaches. One read between two cells gives both.
fn pair(uv: vec2<f32>, along: vec2<f32>, half_box: f32, near: f32) -> vec3<f32> {
	let share = clamp(vec2<f32>(half_box + 0.5) - vec2<f32>(near, near + 1.0), vec2<f32>(0.0), vec2<f32>(1.0));
	let weight = share.x + share.y;
	let off = along * (near + share.y / max(weight, 1.0e-6));
	let sum = textureSampleLevel(grid, mirrored, uv - off, 0.0).xy + textureSampleLevel(grid, mirrored, uv + off, 0.0).xy;
	return vec3<f32>(sum, 2.0) * weight;
}

// The mean of the grid over the box around `uv`, `along` one axis. A box never
// reaches further than eight cells.
fn mean_along(uv: vec2<f32>, along: vec2<f32>, half_box: f32) -> vec2<f32> {
	let middle = vec3<f32>(textureSampleLevel(grid, mirrored, uv, 0.0).xy, 1.0) * min(2.0 * half_box, 1.0);
	let sum = middle + pair(uv, along, half_box, 1.0) + pair(uv, along, half_box, 3.0)
		+ pair(uv, along, half_box, 5.0) + pair(uv, along, half_box, 7.0);
	return sum.xy / sum.z;
}

@fragment
fn fs_mean_across(in: FullscreenOut) -> @location(0) vec4<f32> {
	return vec4<f32>(mean_along(in.uv, vec2<f32>(local.grid.x, 0.0), local.grid.z), 0.0, 1.0);
}

@fragment
fn fs_mean_down(in: FullscreenOut) -> @location(0) vec4<f32> {
	return vec4<f32>(mean_along(in.uv, vec2<f32>(0.0, local.grid.y), local.grid.w), 0.0, 1.0);
}

// The same, and then `a` and `b` from how much the brightness varies in the box.
@fragment
fn fs_fit(in: FullscreenOut) -> @location(0) vec4<f32> {
	let mean = mean_along(in.uv, vec2<f32>(0.0, local.grid.y), local.grid.w);
	let varies = max(mean.y - mean.x * mean.x, 0.0);
	let a = varies / (varies + local.amounts.x);
	return vec4<f32>(a, (1.0 - a) * mean.x, 0.0, 1.0);
}

// How many stops things with these surroundings are lifted by.
fn lift(around: f32) -> f32 {
	let zero = vec4<f32>(0.0);
	return local.ends.x
		+ dot(local.slopes[0], clamp(vec4<f32>(around) - local.starts[0], zero, local.lengths[0]))
		+ dot(local.slopes[1], clamp(vec4<f32>(around) - local.starts[1], zero, local.lengths[1]));
}

@fragment
fn fs_composite_local(in: FullscreenOut) -> @location(0) vec4<f32> {
	let hdr = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0);
	let color = max(hdr.rgb, vec3<f32>(0.0)) * exposure();
	let own = stops(color);
	let fit = textureSampleLevel(grid, linear_sampler, in.uv, 0.0).xy;
	let around = fit.x * own + fit.y;
	let detail = local.amounts.y * saturate((local.ends.y - around) * local.ends.z);
	let gain = clamp(lift(around) + detail * (own - around), local.amounts.z, local.amounts.w);
	// Bloom is added as it is. Lifted with the shade it lies on, it would be a halo.
	return finished(color * exp2(gain), hdr.a, in.uv);
}
