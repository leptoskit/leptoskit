// Finds how much light what is close to each surface keeps from it: how much of
// the sky's, how much of what the surface mirrors, and whether it stands before the
// sun. It reads only the depth of the scene, which is drawn before anything is lit.
//
// Three passes, each one triangle over its target:
//
// 1. `fs_far` keeps how near one pixel in 4 x 4 is. Looks that go far read those,
//    close together in memory; read at full size they cost twice as much.
// 2. `fs_near` looks one way from one pixel in 2 x 2, and 4 x 4 of those look 16
//    ways.
// 3. `fs_even` takes the mean of the 16, and mixes it into the last frame's.
//
// In here x is to the right, y down, and z away from the viewer, in metres. How near
// something is means one over its distance. That changes evenly across a plane, and
// so does a place in the plane times how near it is.

@group(0) @binding(0) var<uniform> contact: Contact;
@group(0) @binding(1) var depths: texture_depth_2d;
@group(0) @binding(2) var coarse: texture_2d<f32>;
@group(0) @binding(3) var looks: texture_2d<f32>;
@group(0) @binding(4) var last_found: texture_2d<f32>;
@group(0) @binding(5) var nearest: sampler;

const PI: f32 = 3.14159265;
// How thick anything is taken to be, in metres: this, and as much more as the part
// of a way is long that the look at it stands for.
const THICK: f32 = 0.06;
// How far what a look sees goes on, to where its part of the way begins and ends: 1
// is all the way there. More would close gaps, and less would open what is solid.
const GOES_ON: f32 = 0.4;
// How steeply what a look sees goes on away from the viewer, at most. A look at a
// thing of a few pixels takes its edge for a surface that goes far back.
const STEEPEST: f32 = 4.0;
// The most pixels that a look goes.
const FURTHEST_LOOK: f32 = 768.0;
// Where the shade fades out and where it ends, by how many pixels its reach is.
const FADES: vec2<f32> = vec2<f32>(3.0, 12.0);
// How thick what stands before the sun is taken to be, in metres.
const SUN_THICK: f32 = 0.04;
// How closely what a surface mirrors lies around one way, seen straight on: light that is
// `x` off that way, as a cosine, counts for `exp(LOBE * (x - 1))`. This is for a roughness
// of about 0.45, which wet things, eyes and skin are near enough to.
const LOBE: f32 = 8.0;
// How far off a plane through a pixel others are on the same surface, for each metre
// that they're away.
const SAME: f32 = 0.004;

@vertex
fn vs_whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return vec4<f32>(corner, 0.0, 1.0);
}

fn nearness_of(depth: vec4<f32>) -> vec4<f32> {
	return contact.nearness.x * depth + contact.nearness.y;
}

// The depth of a pixel. Outside of the picture it's any at all.
fn depth_at(pixel: vec2<f32>) -> f32 {
	return textureLoad(depths, vec2<i32>(pixel), 0);
}

// What a pixel shows at 1 m.
fn at_one(pixel: vec2<f32>) -> vec3<f32> {
	return vec3<f32>((pixel + 0.5) * contact.across.xy + contact.across.zw, 1.0);
}

fn is_seen(x: vec4<f32>, y: vec4<f32>) -> vec4<bool> {
	let zero = vec4<f32>(0.0);
	return (x >= zero) & (y >= zero) & (x < contact.size.xxxx) & (y < contact.size.yyyy);
}

fn smaller(a: f32, b: f32) -> f32 {
	return select(b, a, abs(a) < abs(b));
}

@fragment
fn fs_far(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
	return nearness_of(vec4<f32>(depth_at(floor(position.xy) * 4.0 + contact.places.zw)));
}

// All the ways from a surface between the one to the viewer and the surface, on one
// side, in one plane through both.
struct Side {
	// The surface's normal in that plane: how far it is to the viewer, and to the side.
	cosine: f32,
	sine: f32,
	// The angle where it ends, at the surface, and how much light comes from all of it.
	end: f32,
	whole: f32,
}

// The angles with these cosines, within 0.01.
fn angles_of(cosine: vec4<f32>) -> vec4<f32> {
	let x = abs(cosine);
	let angle = sqrt(max(1.0 - x, vec4<f32>(0.0))) * (0.5 * PI - 0.156583 * x);
	return select(angle, PI - angle, cosine < vec4<f32>(0.0));
}

// The side where a surface goes `along`, to the viewer (x) and to the side (y).
fn side_of(along: vec2<f32>) -> Side {
	let flat = normalize(along);
	let sine = -flat.x;
	let end = 0.5 * PI + sign(sine) * angles_of(vec4<f32>(flat.y)).x;
	return Side(flat.y, sine, end, flat.y + end * sine);
}

// Which share of a side's light comes from between the viewer and the ways to these
// places, `near` along the one to the viewer and `beside` across it. A direction
// counts for the cosine to the normal, and for how much of the sky it has in all such
// planes.
fn light_before(side: Side, near: vec4<f32>, beside: vec4<f32>) -> vec4<f32> {
	let long = inverseSqrt(near * near + beside * beside);
	let x = near * long;
	let y = beside * long;
	let angle = angles_of(x);
	let part = y * (side.cosine * y - side.sine * x) + angle * side.sine;
	return select(part / side.whole, vec4<f32>(1.0), angle >= vec4<f32>(side.end));
}

// Which of the 31 parts of a side's light come from no further than `wide`, in radians,
// off a way in its plane: a bit for each. `way` is to the viewer (x) and to the side (y).
fn parts_around(side: Side, way: vec2<f32>, wide: f32) -> u32 {
	let middle = angles_of(way.xxxx).x * sign(way.y);
	let angle = vec2<f32>(middle - wide, middle + wide);
	// The way turned by as much, which is close enough for a small turn.
	let less = 1.0 - 0.5 * wide * wide;
	let x = way.x * less + vec2<f32>(way.y, -way.y) * wide;
	let y = way.y * less + vec2<f32>(-way.x, way.x) * wide;
	let share = (y * (side.cosine * y - side.sine * x) + angle * side.sine) / side.whole;
	let ends = select(select(share, vec2<f32>(1.0), angle >= vec2<f32>(side.end)), vec2<f32>(0.0), angle <= vec2<f32>(0.0));
	// One of them at least.
	let first = u32(round(clamp(ends.x, 0.0, 30.0 / 31.0) * 31.0));
	let last = max(u32(round(clamp(ends.y, 0.0, 1.0) * 31.0)), first + 1u);
	return (1u << last) - (1u << first);
}

// How much of what a surface mirrors is behind the `hidden` parts of a side's light, where
// all sides together have it once. `normal` is the surface's, to the viewer (x) and to the
// side (y).
fn hidden_mirrored(side: Side, hidden: u32, normal: vec2<f32>) -> f32 {
	// Which way a flat mirror would show, and how much of that lies in this plane.
	let way = 2.0 * normal.x * normal - vec2<f32>(1.0, 0.0);
	let within = length(way);
	// At a glancing angle a rough surface mirrors from fewer ways.
	let lobe = LOBE / max(normal.x, 0.1);
	let parts = parts_around(side, way / within, 1.5 * inverseSqrt(lobe * within));

	// Where the way is on the other side, or below the surface, the closest one that isn't
	// counts: the one to the viewer, or the one along the surface.
	let is_here = way.y > 0.0 && way.x * side.cosine + way.y * side.sine > 0.0;
	let closest = select(max(way.x, way.y * side.cosine - way.x * side.sine), within, is_here);
	// There's more around a surface the further it is off the viewer. The mean of all sides
	// comes close to the last line.
	let had = exp(lobe * (closest - 1.0)) * (max(way.y, 0.0) + 0.1)
		/ (0.056 + 0.103 * normal.x);
	return had * f32(countOneBits(hidden & parts)) / f32(countOneBits(parts));
}

// What a look far from its pixel sees at `place`, between the pixels that `fs_far`
// kept: how near it is, and how much nearer for each pixel along the way. It may
// lean as `own` does, the surface that looks.
fn far_look(place: vec2<f32>, way: vec2<f32>, own: vec2<f32>) -> vec2<f32> {
	let spot = (place - contact.places.zw) * 0.25;
	let size = vec2<f32>(textureDimensions(coarse));
	let texel = clamp(floor(spot + 0.5), vec2<f32>(0.0), size - 2.0);
	// This one and what is on its right and below.
	let four = textureGather(0, coarse, nearest, (texel + 1.0) / size);
	let lean = vec2<f32>(smaller(four.z - four.w, four.y - four.x), smaller(four.x - four.w, four.y - four.z));
	let most = 4.0 * max(STEEPEST * contact.across.xy * four.w, abs(own));
	let nearer = clamp(lean, -most, most);
	return vec2<f32>(four.w + dot(nearer, spot - texel), dot(nearer, way) * 0.25);
}

// How much of the sky is hidden on one side (x), and of what the surface mirrors (y), by
// four looks that go out from `pixel`. Each stands for a part of the way, and those get
// longer as they go.
fn hidden_sky(pixel: vec2<f32>, here: vec3<f32>, normal: vec3<f32>, lean: vec2<f32>, way: vec2<f32>, reach: f32, start: f32) -> vec2<f32> {
	let begin = vec4<f32>(0.0, 0.25, 0.5, 0.75);
	let end = begin + 0.25;
	let share = begin + 0.25 * start;
	let most = min(reach, FURTHEST_LOOK);
	let steps = 1.0 + share * share * most;
	let first = pixel + way * steps.x;
	let first_pixel = floor(first + 0.5);
	let look_1 = far_look(pixel + way * steps.y, way, lean);
	let look_2 = far_look(pixel + way * steps.z, way, lean);
	let look_3 = far_look(pixel + way * steps.w, way, lean);
	let rise = dot(lean, way);
	let nearness = vec4<f32>(nearness_of(vec4<f32>(depth_at(first_pixel))).x + dot(lean, first - first_pixel), look_1.x, look_2.x, look_3.x);
	let nearer = vec4<f32>(rise, look_1.y, look_2.y, look_3.y);

	// The plane through the way and the viewer. Everything in it is times how near it
	// is, which leaves the ways to it as they are.
	let away = length(here);
	let toward = -here / away;
	let across = way * contact.across.xy;
	let to_near = dot(across, toward.xy);
	let to_side = sqrt(dot(across, across) - to_near * to_near);
	let along = vec2<f32>(to_near + away * rise, to_side);
	let side = side_of(along);

	// What a look sees goes on as it leans.
	let to_low = (GOES_ON * most) * (share * share - begin * begin);
	let to_high = (GOES_ON * most) * (end * end - share * share);
	let low = steps - to_low;
	let high = steps + to_high;
	let low_nearness = max(nearness - nearer * to_low, 0.5 * nearness);
	let high_nearness = max(nearness + nearer * to_high, 0.5 * nearness);
	let away_at_one = away / here.z;
	let low_near = away * low_nearness + low * to_near - away_at_one;
	let high_near = away * high_nearness + high * to_near - away_at_one;

	// The middle of it has to be within reach, and the look in the picture.
	let thick = THICK + (most * contact.across.x * here.z) * (end * end - begin * begin);
	let near = away * nearness + steps * to_near - away_at_one;
	let middle = max(near - 0.5 * thick * nearness, min(near, vec4<f32>(0.0)));
	let beside = steps * to_side;
	let furthest = contact.size.z * nearness;
	let room = select(contact.size.xy - 1.0 - pixel, pixel, way < vec2<f32>(0.0)) / max(abs(way), vec2<f32>(1.0e-4));
	let counts = (middle * middle + beside * beside < furthest * furthest) & (steps <= vec4<f32>(min(room.x, room.y)));

	// Where nothing within reach rises over the surface by enough to count, that's all.
	let flat = 0.1 * length(along);
	let rises = (low_near * side.cosine + low * (to_side * side.sine - flat) > vec4<f32>(0.0))
		| (high_near * side.cosine + high * (to_side * side.sine - flat) > vec4<f32>(0.0));
	if (!any(counts & rises)) {
		return vec2<f32>(0.0);
	}

	// It hides what is between the end that comes first on the way from the viewer to
	// the surface, and the back of the other one.
	let is_high = high_near * low > low_near * high;
	let front = light_before(side, select(low_near, high_near, is_high), select(low, high, is_high) * to_side);
	let back = light_before(side, select(high_near - thick * high_nearness, low_near - thick * low_nearness, is_high), select(high, low, is_high) * to_side);

	// A bit for each of 31 parts of the side's light, or things behind each other would
	// count twice.
	let begins = vec4<u32>(1u) << vec4<u32>(round(front * 31.0));
	let ends = vec4<u32>(1u) << vec4<u32>(round(max(front, back) * 31.0));
	let bits = select(vec4<u32>(0u), ends - begins, counts);
	let hidden = bits.x | bits.y | bits.z | bits.w;
	// Light from there counts for as much of the normal as lies in the plane.
	let through = vec3<f32>(across.y * toward.z, -across.x * toward.z, across.x * toward.y - across.y * toward.x) / to_side;
	let off = dot(normal, through);
	let sky = f32(countOneBits(hidden)) / 31.0 * 0.5 * side.whole * sqrt(max(1.0 - off * off, 0.0));
	let facing = dot(normal, toward);
	let sideways = (dot(across, normal.xy) - to_near * facing) / to_side;
	return vec2<f32>(sky, hidden_mirrored(side, hidden, vec2<f32>(facing, sideways)));
}

// Which of four looks along the way to the sun see something before it. `share`s of
// the way are closer together near the surface.
fn before_sun(pixel: vec2<f32>, here: vec3<f32>, normal: vec3<f32>, facing: f32, share: vec4<f32>) -> vec4<bool> {
	let ray = contact.sun.xyz * contact.sun.w;
	let part = share * share;
	let over = 1.0 / (here.z + ray.z * part);
	let x = floor(((here.x + ray.x * part) * over - contact.across.z) / contact.across.x);
	let y = floor(((here.y + ray.y * part) * over - contact.across.w) / contact.across.y);
	let nearness = nearness_of(vec4<f32>(
		depth_at(vec2<f32>(x.x, y.x)),
		depth_at(vec2<f32>(x.y, y.y)),
		depth_at(vec2<f32>(x.z, y.z)),
		depth_at(vec2<f32>(x.w, y.w)),
	));
	// Both by how high they are over the surface, so that it never hides the sun from
	// itself, wherever in a pixel the ray goes through. All times how near it is.
	let flat = normal.xy * contact.across.xy;
	let height = flat.x * x + flat.y * y + dot(normal, at_one(vec2<f32>(0.0))) - nearness * (dot(here, normal) + dot(ray, normal) * part);
	return is_seen(x, y) & (height > 0.0005 * here.z * facing * nearness) & (height < SUN_THICK * facing * nearness);
}

// What one look finds. x is how far away the surface is, below 0 where something is before
// the sun. y is how much of the sky is hidden, where all sides together have 1 and one of
// them up to 4, and z is how much of what the surface mirrors.
@fragment
fn fs_near(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
	let texel = floor(position.xy);
	let pixel = min(texel * 2.0 + contact.places.xy, contact.size.xy - 1.0);
	// A gather begins below on the left and goes round. The first of these has the
	// pixel itself second, and what is on its left and over it around that.
	let before = textureGather(depths, nearest, pixel / contact.size.xy);
	let after = textureGather(depths, nearest, (pixel + 1.0) / contact.size.xy);
	let near = nearness_of(before);
	let near_after = nearness_of(after);
	let distance = 1.0 / near.y;
	let reach = contact.size.z * near.y / contact.across.x;
	if (before.y >= 1.0 || max(reach, contact.sun.w * near.y / contact.across.x) < FADES.x) {
		return vec4<f32>(min(distance, FURTHEST), 0.0, 0.0, 0.0);
	}
	// How much nearer the surface is for each pixel to the right and down, on the side
	// where it goes on.
	let lean = vec2<f32>(smaller(near_after.z - near.y, near.y - near.x), smaller(near_after.x - near.y, near.y - near.z));
	let ahead = at_one(pixel);
	let here = ahead * distance;
	let slope = lean / contact.across.xy;
	let normal = normalize(vec3<f32>(-slope, dot(slope, ahead.xy) - near.y));

	// Four pixels that touch look all round, and four such fours in between.
	let place = vec2<u32>(texel) & vec2<u32>(3u);
	let corner = place & vec2<u32>(1u);
	let block = place >> vec2<u32>(1u);
	let turn = f32((corner.x ^ corner.y) * 2u + corner.y) + f32((block.x ^ block.y) * 2u + block.y) * 0.25;
	let angle = PI * 0.5 * turn + 2.0 * PI * contact.pattern.x;
	let way = vec2<f32>(cos(angle), sin(angle));
	let start = fract(f32(block.x * 8u + block.y * 4u + corner.x * 2u + corner.y) / 16.0 + contact.pattern.y);

	// All sides together get 1, and each half of that on average.
	let hidden = hidden_sky(pixel, here, normal, lean, way, reach, start) * vec2<f32>(2.0, 1.0) * smoothstep(FADES.x, FADES.y, reach);
	// Where the surface faces away from the sun, there is none to hide.
	var sun = 0.0;
	if (contact.sun.w > 0.0 && dot(normal, contact.sun.xyz) > 0.0) {
		let facing = max(-dot(normal, here) / length(here), 0.05);
		let shares = (vec4<f32>(0.0, 1.0, 2.0, 3.0) + start) * 0.125;
		let near_hidden = before_sun(pixel, here, normal, facing, shares);
		let far_hidden = before_sun(pixel, here, normal, facing, shares + 0.5);
		let fading = select(vec4<f32>(0.0), 1.0 - smoothstep(vec4<f32>(0.7), vec4<f32>(1.0), shares + 0.5), far_hidden);
		sun = select(max(max(fading.x, fading.y), max(fading.z, fading.w)), 1.0, any(near_hidden));
	}
	return vec4<f32>(select(distance, -distance, sun > start), hidden, 0.0);
}

// How much four texels count that are `off` a surface.
fn on_surface(off: vec4<f32>, room: f32) -> vec4<f32> {
	return clamp(2.0 - abs(off) / room, vec4<f32>(0.0), vec4<f32>(1.0));
}

// The mean of 16 texels, by how much each of them counts.
fn mean_of(values: mat4x4<f32>, counts: mat4x4<f32>, count: f32) -> f32 {
	return (dot(values[0], counts[0]) + dot(values[1], counts[1]) + dot(values[2], counts[2]) + dot(values[3], counts[3])) / count;
}

@fragment
fn fs_even(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
	let size = vec2<f32>(textureDimensions(looks));
	let texel = floor(position.xy);
	// The 4 x 4 around it, from one before to two after. A gather begins below on the
	// left and goes round, so the second of the first four is the texel itself.
	let at_0 = texel / size;
	let at_1 = (texel + vec2<f32>(2.0, 0.0)) / size;
	let at_2 = (texel + vec2<f32>(0.0, 2.0)) / size;
	let at_3 = (texel + 2.0) / size;
	let seen_0 = textureGather(0, looks, nearest, at_0);
	let far_0 = abs(seen_0);
	let distance = far_0.y;
	// Sky / out-of-range pixels have no surface to filter or temporally reproject;
	// skip the remaining 15 textureGathers and 4x4 bilateral math immediately.
	if (distance >= FURTHEST) {
		return vec4<f32>(FURTHEST, 1.0, 1.0, 1.5);
	}
	let seen_1 = textureGather(0, looks, nearest, at_1);
	let seen_2 = textureGather(0, looks, nearest, at_2);
	let seen_3 = textureGather(0, looks, nearest, at_3);
	let far_1 = abs(seen_1);
	let far_2 = abs(seen_2);
	let far_3 = abs(seen_3);
	let slope = vec2<f32>(
		smaller(far_1.x - distance, distance - far_0.x),
		smaller(far_2.z - distance, distance - far_0.z),
	);
	let left = slope.x * vec4<f32>(-1.0, 0.0, 0.0, -1.0) + distance;
	let right = slope.x * vec4<f32>(1.0, 2.0, 2.0, 1.0) + distance;
	let above = slope.y * vec4<f32>(0.0, 0.0, -1.0, -1.0);
	let below = slope.y * vec4<f32>(2.0, 2.0, 1.0, 1.0);
	let room = SAME * distance;
	let on = mat4x4<f32>(
		on_surface(far_0 - left - above, room),
		on_surface(far_1 - right - above, room),
		on_surface(far_2 - left - below, room),
		on_surface(far_3 - right - below, room),
	);
	let count = dot(on[0] + on[1] + on[2] + on[3], vec4<f32>(1.0));
	let sky_0 = textureGather(1, looks, nearest, at_0);
	let sky_1 = textureGather(1, looks, nearest, at_1);
	let sky_2 = textureGather(1, looks, nearest, at_2);
	let sky_3 = textureGather(1, looks, nearest, at_3);
	let mean = mean_of(mat4x4<f32>(sky_0, sky_1, sky_2, sky_3), on, count);
	let squares = mean_of(mat4x4<f32>(sky_0 * sky_0, sky_1 * sky_1, sky_2 * sky_2, sky_3 * sky_3), on, count);
	let zero = vec4<f32>(0.0);
	let sun = mean_of(mat4x4<f32>(step(zero, seen_0), step(zero, seen_1), step(zero, seen_2), step(zero, seen_3)), on, count);
	let mirrored = 1.0 - mean_of(
		mat4x4<f32>(
			textureGather(2, looks, nearest, at_0),
			textureGather(2, looks, nearest, at_1),
			textureGather(2, looks, nearest, at_2),
			textureGather(2, looks, nearest, at_3),
		),
		on,
		count,
	);

	// The same place in the last frame, if it was seen.
	let here = vec4<f32>(at_one(texel * 2.0 + contact.places.xy) * distance, 1.0);
	let last_distance = dot(contact.last_z, here);
	let last_pixel = vec2<f32>(dot(contact.last_x, here), dot(contact.last_y, here)) / last_distance;
	let at = (last_pixel - 0.5 - contact.last.xy) * 0.5;
	let base = floor(at);
	let last_at = (base + 1.0) / size;
	let last_room = 0.01 * last_distance + abs(slope.x) + abs(slope.y);
	let last_off = textureGather(0, last_found, nearest, last_at) - last_distance;
	let all_shares = gather_shares(at - base) * on_surface(last_off, last_room);
	let share = dot(all_shares, vec4<f32>(1.0));
	let shares = all_shares / max(share, 1.0e-4);
	let was_seen = contact.last.z > 0.0
		&& share > 0.1
		&& all(last_pixel >= vec2<f32>(0.0))
		&& all(last_pixel < contact.size.xy);

	// It's kept as far as this frame's looks differ. Where they don't, something has
	// come close or gone, and so it has if what was kept is off.
	let open = clamp(1.0 - mean, 0.0, 1.0);
	let spread = sqrt(max(squares - mean * mean, 0.0));
	let last_open = dot(textureGather(1, last_found, nearest, last_at), shares);
	let held = clamp(last_open, open - spread, open + spread);
	let last_frames = dot(floor(textureGather(3, last_found, nearest, last_at)), shares);
	let frames = select(0.0, select(last_frames, min(last_frames, 2.0), abs(held - last_open) > 0.02), was_seen);
	let new_share = 1.0 / (frames + 1.0);
	let last_mirrored = dot(textureGather(2, last_found, nearest, last_at), shares);
	return vec4<f32>(
		distance,
		mix(held, open, new_share),
		mix(last_mirrored, clamp(mirrored, 0.0, 1.0), new_share),
		floor(min(frames + 1.5, 7.0)) + 0.5 * sun,
	);
}
