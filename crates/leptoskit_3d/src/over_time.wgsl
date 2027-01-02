// Mixes a frame with the ones before it.
//
// Each frame is shifted by part of a pixel, and by another part than the last.
// So a pixel's frames together see it at many places, as many samples in one
// frame would.
//
// It is written out where it could loop: a loop here costs as much as all the
// rest, because each of its rounds is checked.

struct OverTime {
	// xy: the picture's size; zw: one divided by it.
	size: vec4<f32>,
	// x: what the picture is multiplied by to be shown; y: how many frames the
	// history may count for; z: 1 when nothing changed since the last frame; w: 1
	// when something changed that no motion tells of.
	params: vec4<f32>,
}

// How many times as far from the mean as the colours around it the history may be.
const CLOSE: f32 = 1.25;
// How sharp the history stays where it is read between pixels. Catmull and Rom's 0.5
// lets thin lines fade, and more than this makes edges rough.
const SHARP: f32 = 0.7;
// How much farther away than the middle of its neighbours a pixel is at a step, as
// a share of its distance.
const STEP: f32 = 0.001;
// How many frames a pixel that saw a step knows of it, a power of two.
const THIN_FRAMES: f32 = 16.0;

@group(0) @binding(0) var<uniform> over_time: OverTime;
@group(0) @binding(1) var frame: texture_2d<f32>;
@group(0) @binding(2) var depths: texture_depth_2d;
@group(0) @binding(3) var motions: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
@group(0) @binding(6) var nearest_sampler: sampler;

@vertex
fn vs_whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return vec4<f32>(corner, 0.0, 1.0);
}

// Colours are mixed as brightness, orange against blue, and green against both,
// where the colours around a pixel lie close to a box. Bright light is held back
// too, or one glint would outweigh all the other frames, and flicker.
fn held(color: vec3<f32>) -> vec3<f32> {
	let orange = color.r - color.b;
	let rest = color.b + 0.5 * orange;
	let green = color.g - rest;
	let bright = rest + 0.5 * green;
	return vec3<f32>(bright, orange, green) / (1.0 + bright * over_time.params.x);
}

fn let_go(color: vec3<f32>) -> vec3<f32> {
	let free = color / max(1.0 - color.x * over_time.params.x, 1.0e-4);
	let rest = free.x - 0.5 * free.z;
	let blue = rest - 0.5 * free.y;
	return max(vec3<f32>(blue + free.y, free.z + rest, blue), vec3<f32>(0.0));
}

// The history between its pixels, kept sharp: a cubic filter without its four
// corners, which hardly count. On a pixel it is that pixel.
//
// Light has to be held back before it is blended, not after. Halfway between a
// bright sky and a dark twig, the sampler finds almost the sky, and each frame
// would take a little more of the twig. So the four pixels in the middle are read
// one by one. The pairs at the sides count for so little that the sampler may blend
// them.
fn sharp_history(place: vec2<f32>) -> vec4<f32> {
	let middle = floor(place - 0.5) + 0.5;
	let f = place - middle;
	let w0 = SHARP * f * (-1.0 + f * (2.0 - f));
	let w2 = f * (SHARP + f * (3.0 - 2.0 * SHARP + f * (SHARP - 2.0)));
	let w3 = SHARP * f * f * (f - 1.0);
	let w1 = 1.0 - w0 - w2 - w3;
	let w12 = w1 + w2;
	let nearest = middle * over_time.size.zw;
	let a = textureSampleLevel(history, nearest_sampler, nearest, 0.0);
	let b = textureSampleLevel(history, nearest_sampler, nearest, 0.0, vec2<i32>(1, 0));
	let c = textureSampleLevel(history, nearest_sampler, nearest, 0.0, vec2<i32>(0, 1));
	let d = textureSampleLevel(history, nearest_sampler, nearest, 0.0, vec2<i32>(1, 1));

	let before = (middle - 1.0) * over_time.size.zw;
	let here = (middle + w2 / w12) * over_time.size.zw;
	let after = (middle + 2.0) * over_time.size.zw;
	let color = held(a.rgb) * (w1.x * w1.y)
		+ held(b.rgb) * (w2.x * w1.y)
		+ held(c.rgb) * (w1.x * w2.y)
		+ held(d.rgb) * (w2.x * w2.y)
		+ held(textureSampleLevel(history, linear_sampler, vec2<f32>(here.x, before.y), 0.0).rgb) * (w12.x * w0.y)
		+ held(textureSampleLevel(history, linear_sampler, vec2<f32>(before.x, here.y), 0.0).rgb) * (w0.x * w12.y)
		+ held(textureSampleLevel(history, linear_sampler, vec2<f32>(after.x, here.y), 0.0).rgb) * (w3.x * w12.y)
		+ held(textureSampleLevel(history, linear_sampler, vec2<f32>(here.x, after.y), 0.0).rgb) * (w12.x * w3.y);
	let weight = w12.x * w12.y + w12.x * (w0.y + w3.y) + w12.y * (w0.x + w3.x);

	// Each read between pixels blurs a little, and the blur adds up. So such a
	// history counts for less, by half in the middle of four pixels.
	let across = w2 / w12;
	let count = mix(mix(a.a, b.a, across.x), mix(c.a, d.a, across.x), across.y);
	let between = f * (1.0 - f);
	return vec4<f32>(color / weight, count * (1.0 - between.x - between.y));
}

@fragment
fn fs_resolve(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
	let place = position.xy * over_time.size.zw;
	let pixel = over_time.size.zw;

	// The colours around it. History that is far from all of them is of something
	// else, which was here or is no longer hidden. The alpha is what water says of
	// its own past: see `water.wgsl`.
	let drawn = textureSampleLevel(frame, nearest_sampler, place, 0.0);
	let now = held(drawn.rgb);
	let still = over_time.params.z > 0.5;
	var mean = now;
	var spread = vec3<f32>(0.0);
	if (!still) {
		let up = held(textureSampleLevel(frame, nearest_sampler, place, 0.0, vec2<i32>(0, -1)).rgb);
		let left = held(textureSampleLevel(frame, nearest_sampler, place, 0.0, vec2<i32>(-1, 0)).rgb);
		let right = held(textureSampleLevel(frame, nearest_sampler, place, 0.0, vec2<i32>(1, 0)).rgb);
		let down = held(textureSampleLevel(frame, nearest_sampler, place, 0.0, vec2<i32>(0, 1)).rgb);
		mean = (now + up + left + right + down) / 5.0;
		let square = (now * now + up * up + left * left + right * right + down * down) / 5.0;
		spread = sqrt(max(square - mean * mean, vec3<f32>(0.0)));
	}

	// It moves with what is nearest around it, because the smooth edge of a thing
	// reaches into the pixels behind it. Two groups of four, which both hold this
	// pixel, are seven of the nine.
	let above = textureGather(depths, nearest_sampler, place - 0.5 * pixel);
	let below = textureGather(depths, nearest_sampler, place + 0.5 * pixel);
	var nearest = vec3<f32>(0.0, 0.0, above.y);
	nearest = select(nearest, vec3<f32>(-1.0, 0.0, above.x), above.x < nearest.z);
	nearest = select(nearest, vec3<f32>(0.0, -1.0, above.z), above.z < nearest.z);
	nearest = select(nearest, vec3<f32>(-1.0, -1.0, above.w), above.w < nearest.z);
	nearest = select(nearest, vec3<f32>(0.0, 1.0, below.x), below.x < nearest.z);
	nearest = select(nearest, vec3<f32>(1.0, 1.0, below.y), below.y < nearest.z);
	nearest = select(nearest, vec3<f32>(1.0, 0.0, below.z), below.z < nearest.z);
	let motion = textureSampleLevel(motions, nearest_sampler, place + nearest.xy * pixel, 0.0).xy;

	// A hundredth of a pixel is not motion, but what rounding leaves of none.
	// On an exact pixel center (`rests`), `sharp_history`'s cubic kernel evaluates
	// to the center texel alone with weight 1.0, so skip the 7 zero-weight reads.
	let rests = dot(motion, motion) < 1.0e-4;
	let before = position.xy + select(motion, vec2<f32>(0.0), rests);
	var kept: vec4<f32>;
	if (rests) {
		let hist = textureLoad(history, vec2<i32>(position.xy), 0);
		kept = vec4<f32>(held(hist.rgb), hist.a);
	} else {
		kept = sharp_history(before);
	}
	let inside = all(before >= vec2<f32>(0.0)) && all(before <= over_time.size.xy);

	// Drops in the air have no past. Water has some of it.
	let marks = pack2x16float(motion);
	let own = (marks & 1u) != 0u;
	let moves = (marks & 0x10000u) != 0u;
	let holds = select(select(2.0 - drawn.a, 0.0, drawn.a < 0.99), 1.0, still);

	// The count is negative where something moved by itself. What is here now and
	// didn't has only just come out from behind it.
	let is_new = kept.a < 0.0 && !own && !still;
	let count = min(select(0.0, abs(kept.a), inside && !is_new), over_time.params.y * holds);

	// All of a frame's places here may miss a hair that others hit, and then
	// nothing around tells of it. But whatever is that thin stands in front of
	// something, so its depth is a step, where a surface's is level. Such a pixel
	// keeps its history, and the count's fraction says for how long: a shadow that
	// passes over level ground has to go at once.
	let bend = abs(above.x + below.z - 2.0 * above.y) + abs(above.z + below.x - 2.0 * above.y);
	let was_thin = select(0.0, fract(abs(kept.a)), count > 0.0);
	let is_step = bend > STEP * (1.0 - above.y);
	let thin = select(max(was_thin - 1.0 / THIN_FRAMES, 0.0), 1.0 - 1.0 / THIN_FRAMES, is_step);

	let keeps = thin > 0.0 && rests && !own && over_time.params.w < 0.5;
	let far = spread * CLOSE;
	let past = select(clamp(kept.rgb, mean - far, mean + far), kept.rgb, still || keeps);
	let mixed = let_go(mix(past, now, 1.0 / (count + 1.0)));
	let next = select(count, floor(count) + thin, rests) + 1.0;
	return vec4<f32>(mixed, select(next, -next, moves));
}
