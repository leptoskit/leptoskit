// Exposure that follows the light: a meter that looks at the picture, and a step
// towards what it asks for. Only fragments, no compute, so that WebGL2 can do it, and
// both in one pass, since a pass costs more than what happens in it.
//
// What must be exact is passed on as the bits of floats, in textures that every GPU
// can draw to.

struct Adapting {
	// xy: how dark and how bright the picture may be, in stops from middle grey; zw:
	// how far down and up the exposure may go.
	range: vec4<f32>,
	// x: how much of what lies outside is made up for; yz: how much of the way to go
	// in this frame when opening and when closing; w: the scene's own exposure.
	pace: vec4<f32>,
	// xy: where the point is in the picture; z: how much it counts; w: the picture's
	// width for a height of 1.
	place: vec4<f32>,
	// What the picture has: LIGHT, SHOWN, or ENCODED.
	holds: u32,
}

// The picture has the scene's light itself.
const LIGHT: u32 = 0u;
// It has colours for a screen, and here also in sRGB's own steps.
const ENCODED: u32 = 2u;

// Of the cells in a texel, there are 2 by 2.
const TEXELS: vec2<u32> = vec2<u32>(8u, 5u);
const CELLS: vec2<f32> = vec2<f32>(16.0, 10.0);
// How many looks a cell takes across and down.
const LOOKS: u32 = 2u;

// Middle grey, and the darkest and the brightest that count, in stops from there.
const GREY: f32 = 0.18;
const FARTHEST: f32 = 16.0;
const BINS: u32 = 33u;
// The share of the darkest and of the brightest cells that is left out.
const LEFT_OUT: f32 = 0.2;

// How wide the middle and the point are, in heights of the picture, and what the
// edges count for next to the middle.
const MIDDLE: f32 = 0.25;
const POINT: f32 = 0.12;
const EDGES: f32 = 0.05;
const PI: f32 = 3.14159265;

// A cell has changed when it is this many stops from what it was, and the view has
// when this share of the cells has. Between the two of each, both count in part.
const CHANGED: vec2<f32> = vec2<f32>(0.5, 1.5);
const ALL_CHANGED: vec2<f32> = vec2<f32>(0.4, 0.7);

// Closer than this, the exposure has arrived.
const ARRIVED: f32 = 0.002;

@group(0) @binding(0) var<uniform> adapting: Adapting;
// The last exposure, as `next_exposure` returns it.
@group(0) @binding(1) var last: texture_2d<u32>;
// The cells of the last picture, and of those that the meter remembers.
@group(0) @binding(2) var cells: texture_2d<u32>;
@group(0) @binding(3) var cells_1: texture_2d<u32>;
@group(0) @binding(4) var cells_2: texture_2d<u32>;
@group(0) @binding(5) var cells_3: texture_2d<u32>;
@group(0) @binding(6) var cells_4: texture_2d<u32>;
@group(0) @binding(7) var cells_5: texture_2d<u32>;
@group(0) @binding(8) var picture: texture_2d<f32>;
@group(0) @binding(9) var linear_sampler: sampler;

@vertex
fn vs_whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return vec4<f32>(corner, 0.0, 1.0);
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
	let high = pow((color + 0.055) / 1.055, vec3<f32>(2.4));
	return select(high, color / 12.92, color <= vec3<f32>(0.04045));
}

// The light that `tonemap` in shader/output.wgsl turns into `color`.
fn light_behind(color: vec3<f32>) -> vec3<f32> {
	let start = 0.76;
	let d = 1.0 - start;
	let shown = max(color.r, max(color.g, color.b));
	var light = color;
	if (shown >= start) {
		let held = min(shown, 0.999);
		let peak = d * d / (1.0 - held) - d + start;
		let grey = 1.0 - 1.0 / (0.15 * (peak - held) + 1.0);
		light = max(color - held * grey, vec3<f32>(0.0)) / (1.0 - grey) * (peak / held);
	}
	let least = min(light.r, min(light.g, light.b));
	return light + select(0.04, 0.4 * sqrt(max(least, 0.0)) - least, least < 0.04);
}

// How many stops the light at `place` is above middle grey, at the scene's own
// exposure.
fn stops_at(place: vec2<f32>, gain: f32) -> f32 {
	var color = max(textureSampleLevel(picture, linear_sampler, place, 0.0).rgb, vec3<f32>(0.0));
	if (adapting.holds == ENCODED) {
		color = srgb_to_linear(color);
	}
	if (adapting.holds != LIGHT) {
		color = light_behind(color);
	}
	let bright = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)) * gain;
	return clamp(log2(max(bright, 1.0e-9) / GREY), -FARTHEST, FARTHEST);
}

// Four cells of the picture.
fn look_at(texel: vec2<f32>) -> vec4<u32> {
	// What the light was multiplied by to get into the picture is taken out again,
	// but for the scene's own exposure.
	var gain = adapting.pace.w;
	if (adapting.holds != LIGHT) {
		gain = 1.0 / bitcast<f32>(textureLoad(last, vec2<u32>(0u), 0).x);
	}
	let first = texel * 2.0;
	var sums = vec4<f32>(0.0);
	for (var y = 0u; y < LOOKS; y += 1u) {
		for (var x = 0u; x < LOOKS; x += 1u) {
			let look = first + (vec2<f32>(f32(x), f32(y)) + 0.5) / f32(LOOKS);
			sums += vec4<f32>(
				stops_at(look / CELLS, gain),
				stops_at((look + vec2<f32>(1.0, 0.0)) / CELLS, gain),
				stops_at((look + vec2<f32>(0.0, 1.0)) / CELLS, gain),
				stops_at((look + vec2<f32>(1.0, 1.0)) / CELLS, gain),
			);
		}
	}
	return bitcast<vec4<u32>>(sums / f32(LOOKS * LOOKS));
}

// How near four places are to a fifth: 1 there, and less by a bell this `wide`.
fn near(across: vec4<f32>, down: vec4<f32>, place: vec2<f32>, wide: f32) -> vec4<f32> {
	let x = (across - place.x) * adapting.place.w;
	let y = down - place.y;
	return exp(-0.5 * (x * x + y * y) / (wide * wide));
}

fn median(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, e: vec4<f32>) -> vec4<f32> {
	let low = max(min(a, b), min(c, d));
	let high = min(max(a, b), max(c, d));
	return max(min(low, high), min(max(low, high), e));
}

// Of a stop's worth of cells, how much they count and what that adds up to: xy as they
// usually are, zw as they are now.
var<private> bins: array<vec4<f32>, BINS>;

// The mean of what is in `bins`, without the darkest and the brightest.
fn mean(all: f32) -> vec2<f32> {
	let from_dark = all * LEFT_OUT;
	let to_bright = all - from_dark;
	var passed = vec2<f32>(0.0);
	var sum = vec2<f32>(0.0);
	for (var bin = 0u; bin < BINS; bin += 1u) {
		let counts = bins[bin].xz;
		let next = passed + counts;
		let within = max(min(next, vec2<f32>(to_bright)) - max(passed, vec2<f32>(from_dark)), vec2<f32>(0.0));
		sum += bins[bin].yw * within / max(counts, vec2<f32>(1.0e-9));
		passed = next;
	}
	return sum / (to_bright - from_dark);
}

// What the meter reads: the mean of the cells, without the darkest and the brightest.
//
// Somebody who walks by covers a cell for a moment only, so a cell counts as what it
// was for most of the last second and a half. When most of the view has changed, it is the
// camera that moved, or the light, and then it counts as it is now.
//
// One pixel does all of this, so what waits for the memory should be little.
fn reading() -> f32 {
	let wide = adapting.place.w;
	let middle = (1.0 - adapting.place.z) / (2.0 * PI * MIDDLE * MIDDLE + EDGES * wide);
	let point = adapting.place.z / (2.0 * PI * POINT * POINT);
	var changed = 0.0;
	var all = 0.0;
	for (var index = 0u; index < TEXELS.x * TEXELS.y; index += 1u) {
		let texel = vec2<u32>(index % TEXELS.x, index / TEXELS.x);
		let now = bitcast<vec4<f32>>(textureLoad(cells, texel, 0));
		let usual = median(
			bitcast<vec4<f32>>(textureLoad(cells_1, texel, 0)),
			bitcast<vec4<f32>>(textureLoad(cells_2, texel, 0)),
			bitcast<vec4<f32>>(textureLoad(cells_3, texel, 0)),
			bitcast<vec4<f32>>(textureLoad(cells_4, texel, 0)),
			bitcast<vec4<f32>>(textureLoad(cells_5, texel, 0)),
		);
		let far = vec4<f32>(CHANGED.x);
		changed += dot(smoothstep(far, vec4<f32>(CHANGED.y), abs(now - usual)), vec4<f32>(0.25));

		let first = vec2<f32>(texel) * 2.0 + 0.5;
		let across = (first.x + vec4<f32>(0.0, 1.0, 0.0, 1.0)) / CELLS.x;
		let down = (first.y + vec4<f32>(0.0, 0.0, 1.0, 1.0)) / CELLS.y;
		let counts = middle * (near(across, down, vec2<f32>(0.5), MIDDLE) + EDGES)
			+ point * near(across, down, adapting.place.xy, POINT);
		all += dot(counts, vec4<f32>(1.0));
		let usual_bins = vec4<u32>(usual + FARTHEST);
		let now_bins = vec4<u32>(now + FARTHEST);
		for (var cell = 0u; cell < 4u; cell += 1u) {
			let count = counts[cell];
			bins[usual_bins[cell]] += vec4<f32>(count, count * usual[cell], 0.0, 0.0);
			bins[now_bins[cell]] += vec4<f32>(0.0, 0.0, count, count * now[cell]);
		}
	}

	let read = mean(all);
	let share = changed / f32(TEXELS.x * TEXELS.y);
	return mix(read.x, read.y, smoothstep(ALL_CHANGED.x, ALL_CHANGED.y, share));
}

// What to multiply the picture by, that times the scene's own exposure, how many
// stops it is, and what the meter read.
fn next_exposure() -> vec4<u32> {
	let read = reading();
	let outside = max(adapting.range.x - read, 0.0) - max(read - adapting.range.y, 0.0);
	let wanted = clamp(outside * adapting.pace.x, adapting.range.z, adapting.range.w);
	var stops = bitcast<f32>(textureLoad(last, vec2<u32>(0u), 0).z);
	stops += (wanted - stops) * select(adapting.pace.z, adapting.pace.y, wanted > stops);
	if (abs(wanted - stops) < ARRIVED) {
		stops = wanted;
	}
	// A GPU need not get 1 out of `exp2(0.0)`.
	let times = select(exp2(stops), 1.0, stops == 0.0);
	return bitcast<vec4<u32>>(vec4<f32>(times, adapting.pace.w * times, stops, read));
}

@fragment
fn fs_step() -> @location(0) vec4<u32> {
	return next_exposure();
}

struct Metered {
	@location(0) cells: vec4<u32>,
	// In the first texel only.
	@location(1) exposure: vec4<u32>,
}

// Looks at the picture, and takes a step towards what the one before it asked for.
@fragment
fn fs_meter(@builtin(position) at: vec4<f32>) -> Metered {
	let texel = floor(at.xy);
	var metered: Metered;
	metered.cells = look_at(texel);
	if (texel.x + texel.y == 0.0) {
		metered.exposure = next_exposure();
	}
	return metered;
}

// The picture as it is.
@fragment
fn fs_show(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
	return textureLoad(picture, vec2<u32>(at.xy), 0);
}
