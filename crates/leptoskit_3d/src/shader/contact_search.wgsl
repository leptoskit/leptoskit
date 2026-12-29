// Finds how much light what is close to each surface keeps from it: how much of
// the sky's, and whether it stands before the sun. It reads only the depth of the
// scene, which is drawn before anything is lit.
//
// Three passes, each one triangle over its target:
//
// 1. `fs_far` keeps the distance of one pixel in 4 x 4. Looks that go far read
//    those, close together in memory; read at full size they cost twice as much.
// 2. `fs_near` looks one way from one pixel in 2 x 2, and 4 x 4 of those look 16
//    ways.
// 3. `fs_even` takes the mean of the 16, and mixes it into the last frame's.
//
// In here x is to the right, y down, and z away from the viewer, in metres.

@group(0) @binding(0) var<uniform> contact: Contact;
@group(0) @binding(1) var depths: texture_depth_2d;
@group(0) @binding(2) var far_distances: texture_2d<f32>;
@group(0) @binding(3) var looks: texture_2d<u32>;
@group(0) @binding(4) var last_found: texture_2d<u32>;
@group(0) @binding(5) var nearest: sampler;

const PI: f32 = 3.14159265;
// How thick anything is taken to be, in metres: at least this,
const THICK: f32 = 0.08;
// and this many times as thick as what is seen of it is wide.
const THICK_FOR_WIDTH: f32 = 3.0;
// How steeply one surface goes away from the viewer between two looks at it.
const STEEPEST: f32 = 8.0;
// The most pixels that a look goes.
const FURTHEST_LOOK: f32 = 768.0;
// Where the shade fades out and where it ends, by how many pixels its reach is.
const FADES: vec2<f32> = vec2<f32>(3.0, 12.0);
// How thick what stands before the sun is taken to be, in metres.
const SUN_THICK: f32 = 0.04;
// How far off a plane through a pixel others are on the same surface, for each metre
// that they're away.
const SAME: f32 = 0.004;

@vertex
fn vs_whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return vec4<f32>(corner, 0.0, 1.0);
}

fn distances_of(depth: vec4<f32>) -> vec4<f32> {
	return (contact.distance.x - contact.distance.y * depth) / (contact.distance.z * depth - contact.distance.w);
}

// The depth of a pixel. Outside of the picture it's any at all.
fn depth_at(pixel: vec2<f32>) -> f32 {
	return textureLoad(depths, vec2<i32>(pixel), 0);
}

fn far_distance_at(texel: vec2<f32>) -> f32 {
	return textureLoad(far_distances, vec2<i32>(texel), 0).x;
}

// What a pixel shows at 1 m.
fn at_one(pixel: vec2<f32>) -> vec3<f32> {
	return vec3<f32>((pixel + 0.5) * contact.across.xy + contact.across.zw, 1.0);
}

fn is_seen(x: vec4<f32>, y: vec4<f32>) -> vec4<bool> {
	let zero = vec4<f32>(0.0);
	return (x >= zero) & (y >= zero) & (x < contact.size.xxxx) & (y < contact.size.yyyy);
}

// Four places, or ways, each a column of this.
struct Four {
	x: vec4<f32>,
	y: vec4<f32>,
	z: vec4<f32>,
}

// From `here` to what four pixels show at their distances.
fn offsets(x: vec4<f32>, y: vec4<f32>, distance: vec4<f32>, here: vec3<f32>) -> Four {
	return Four(
		((x + 0.5) * contact.across.x + contact.across.z) * distance - here.x,
		((y + 0.5) * contact.across.y + contact.across.w) * distance - here.y,
		distance - here.z,
	);
}

fn along(four: Four, way: vec3<f32>) -> vec4<f32> {
	return four.x * way.x + four.y * way.y + four.z * way.z;
}

@fragment
fn fs_far(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
	return min(distances_of(vec4<f32>(depth_at(floor(position.xy) * 4.0 + contact.places.zw))), vec4<f32>(FURTHEST));
}

// Everything from the way to the viewer down to the surface, on one side, in one
// plane through both.
struct Side {
	// The way to the viewer, and the one across it that is on this side.
	toward: vec3<f32>,
	out: vec3<f32>,
	// How the surface leans to this side: the angle of its normal.
	cosine: f32,
	sine: f32,
	// The angle where it ends, at the surface, and how much light comes from all of it.
	end: f32,
	light: f32,
}

// The angles with these cosines, within 0.0004.
fn angles_of(cosine: vec4<f32>) -> vec4<f32> {
	let x = abs(cosine);
	let angle = sqrt(max(1.0 - x, vec4<f32>(0.0))) * (1.5707288 + x * (-0.2121144 + x * (0.0742610 - 0.0187293 * x)));
	return select(angle, PI - angle, cosine < vec4<f32>(0.0));
}

fn side_of(normal: vec3<f32>, toward: vec3<f32>, way: vec2<f32>) -> Side {
	let through = normalize(cross(vec3<f32>(way, 0.0), toward));
	let out = cross(toward, through);
	// What of the normal lies in the plane. Light from there counts for as much.
	let flat = normal - through * dot(normal, through);
	let share = max(length(flat), 1.0e-4);
	let cosine = clamp(dot(flat, toward) / share, 0.0, 1.0);
	let sine = dot(flat, out) / share;
	let end = 0.5 * PI + sign(sine) * angles_of(vec4<f32>(cosine)).x;
	return Side(toward, out, cosine, sine, end, 0.5 * share * (cosine + end * sine));
}

// Which share of a side's light comes from between the viewer and these places,
// `near` along the way to the viewer and `beside` across it. A direction counts for
// the cosine to the normal, and for how much of the sky it has in all such planes.
fn light_before(side: Side, near: vec4<f32>, beside: vec4<f32>) -> vec4<f32> {
	let long = inverseSqrt(near * near + beside * beside);
	let x = near * long;
	let y = beside * long;
	let angle = angles_of(x);
	let part = y * (side.cosine * y - side.sine * x) + angle * side.sine;
	let whole = side.cosine + side.end * side.sine;
	return select(part / whole, vec4<f32>(1.0), angle >= vec4<f32>(side.end));
}

// A side's bits from one share of its light to another.
fn bits_between(low: f32, high: f32) -> u32 {
	let first = u32(round(low * 32.0));
	let count = u32(round(high * 32.0)) - first;
	return select((0xffffffffu >> (32u - count)) << first, 0u, count == 0u);
}

// Which share of a side's sky is hidden, by four looks that go out from `pixel`.
fn hidden_sky(pixel: vec2<f32>, here: vec3<f32>, way: vec2<f32>, side: Side, reach: f32, start: f32) -> f32 {
	let share = (vec4<f32>(0.0, 1.0, 2.0, 3.0) + start) * 0.25;
	let steps = 1.0 + share * share * min(reach, FURTHEST_LOOK);
	let close = floor(pixel + 0.5 + way * steps.x);
	let far_x = floor((pixel.x + 0.5 + way.x * steps.yzw - contact.places.z) * 0.25 + 0.5);
	let far_y = floor((pixel.y + 0.5 + way.y * steps.yzw - contact.places.w) * 0.25 + 0.5);
	let x = vec4<f32>(close.x, far_x * 4.0 + contact.places.z);
	let y = vec4<f32>(close.y, far_y * 4.0 + contact.places.w);
	let distance = vec4<f32>(
		distances_of(vec4<f32>(depth_at(close))).x,
		far_distance_at(vec2<f32>(far_x.x, far_y.x)),
		far_distance_at(vec2<f32>(far_x.y, far_y.y)),
		far_distance_at(vec2<f32>(far_x.z, far_y.z)),
	);
	let to = offsets(x, y, distance, here);
	let near = along(to, side.toward);
	let beside = along(to, side.out);
	let is_close = near * near + beside * beside < vec4<f32>(contact.size.z * contact.size.z);

	// Which looks see the same surface as the one before, and how wide it is so far.
	let gap = Four(
		to.x - vec4<f32>(0.0, to.x.xyz),
		to.y - vec4<f32>(0.0, to.y.xyz),
		to.z - vec4<f32>(0.0, to.z.xyz),
	);
	let across = gap.x * gap.x + gap.y * gap.y;
	let joined = gap.z * gap.z < STEEPEST * STEEPEST * across;
	let long = sqrt(across + gap.z * gap.z);
	var width: vec4<f32>;
	width.x = select(0.0, long.x, joined.x);
	width.y = select(0.0, width.x + long.y, joined.y);
	width.z = select(0.0, width.y + long.z, joined.z);
	width.w = select(0.0, width.z + long.w, joined.w);

	// Each hides what is between its front and its back, and all down to the look
	// before if they are one surface. The first one joins the surface itself.
	let front = select(vec4<f32>(1.0), light_before(side, near, beside), is_close);
	let back = light_before(side, near - max(vec4<f32>(THICK), width * THICK_FOR_WIDTH), beside);
	let before = vec4<f32>(1.0, front.xyz);
	let low = select(front, min(front, before), joined);
	let high = select(back, max(back, before), joined);
	let counts = is_close & is_seen(x, y);
	let hidden = select(0u, bits_between(low.x, high.x), counts.x)
		| select(0u, bits_between(low.y, high.y), counts.y)
		| select(0u, bits_between(low.z, high.z), counts.z)
		| select(0u, bits_between(low.w, high.w), counts.w);
	return f32(countOneBits(hidden)) / 32.0;
}

// How much of the sun is hidden, by what four looks along the way to it see before
// it. `share`s of the way are closer together near the surface.
fn hidden_sun(pixel: vec2<f32>, here: vec3<f32>, normal: vec3<f32>, facing: f32, share: vec4<f32>) -> f32 {
	let ray = contact.sun.xyz * contact.sun.w;
	let part = share * share;
	let over = 1.0 / (here.z + ray.z * part);
	let x = floor(((here.x + ray.x * part) * over - contact.across.z) / contact.across.x);
	let y = floor(((here.y + ray.y * part) * over - contact.across.w) / contact.across.y);
	let distance = distances_of(vec4<f32>(
		depth_at(vec2<f32>(x.x, y.x)),
		depth_at(vec2<f32>(x.y, y.y)),
		depth_at(vec2<f32>(x.z, y.z)),
		depth_at(vec2<f32>(x.w, y.w)),
	));
	// Both by how high they are over the surface, so that it never hides the sun from
	// itself, wherever in a pixel the ray goes through.
	let height = along(offsets(x, y, distance, here), normal) - dot(ray, normal) * part;
	let before = height / facing;
	let is_other = (x != pixel.xxxx) | (y != pixel.yyyy);
	let meets = is_other & is_seen(x, y) & (before > vec4<f32>(0.0005 * here.z)) & (before < vec4<f32>(SUN_THICK));
	let hidden = select(vec4<f32>(0.0), 1.0 - smoothstep(vec4<f32>(0.7), vec4<f32>(1.0), share), meets);
	return max(max(hidden.x, hidden.y), max(hidden.z, hidden.w));
}

// What one look finds: 10 bits for how much of the sky's light it hides, where 1 is
// what all sides together get and one of them gets up to 4; 6 bits for the sun's;
// and the distance.
fn look(sky: f32, sun: f32, distance: f32) -> u32 {
	return u32(round(clamp(sky * 0.25, 0.0, 1.0) * 1023.0))
		| (u32(round(clamp(sun, 0.0, 1.0) * 63.0)) << 10u)
		| pack2x16float(vec2<f32>(0.0, min(distance, FURTHEST)));
}

fn hidden_sky_in(looks: vec4<u32>) -> vec4<f32> {
	return vec4<f32>(looks & vec4<u32>(1023u)) * (4.0 / 1023.0);
}

fn hidden_sun_in(looks: vec4<u32>) -> vec4<f32> {
	return vec4<f32>((looks >> vec4<u32>(10u)) & vec4<u32>(63u)) / 63.0;
}

fn shorter(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
	return select(b, a, abs(a.z) < abs(b.z));
}

@fragment
fn fs_near(@builtin(position) position: vec4<f32>) -> @location(0) vec4<u32> {
	let texel = floor(position.xy);
	let pixel = min(texel * 2.0 + contact.places.xy, contact.size.xy - 1.0);
	let right = vec2<f32>(1.0, 0.0);
	let down = vec2<f32>(0.0, 1.0);
	// A gather begins below on the left and goes round. The first of these has the
	// pixel itself second, and what is on its left and over it around that.
	let before = textureGather(depths, nearest, pixel / contact.size.xy);
	let after = textureGather(depths, nearest, (pixel + 1.0) / contact.size.xy);
	let depth = before.y;
	let around = distances_of(vec4<f32>(after.z, before.x, after.x, before.z));
	let here = at_one(pixel) * distances_of(vec4<f32>(depth)).x;
	let reach = contact.size.z / (contact.across.x * here.z);
	if (depth >= 1.0 || max(reach, contact.sun.w / (contact.across.x * here.z)) < FADES.x) {
		return vec4<u32>(look(0.0, 0.0, here.z));
	}
	// Along the surface, on the side where it goes on.
	let across = shorter(at_one(pixel + right) * around.x - here, here - at_one(pixel - right) * around.y);
	let along = shorter(at_one(pixel + down) * around.z - here, here - at_one(pixel - down) * around.w);
	let normal = normalize(cross(along, across));

	// Four pixels that touch look all round, and four such fours in between.
	let place = vec2<u32>(texel) & vec2<u32>(3u);
	let corner = place & vec2<u32>(1u);
	let block = place >> vec2<u32>(1u);
	let turn = f32((corner.x ^ corner.y) * 2u + corner.y) + f32((block.x ^ block.y) * 2u + block.y) * 0.25;
	let angle = PI * 0.5 * turn + 2.0 * PI * contact.pattern.x;
	let way = vec2<f32>(cos(angle), sin(angle));
	let start = fract(f32(block.x * 8u + block.y * 4u + corner.x * 2u + corner.y) / 16.0 + contact.pattern.y);

	let toward = -normalize(here);
	let side = side_of(normal, toward, way);
	// All sides together get 1, and each half of that on average.
	let sky = hidden_sky(pixel, here, way, side, reach, start) * side.light * 2.0 * smoothstep(FADES.x, FADES.y, reach);
	// Where the surface faces away from the sun, there is none to hide.
	var sun = 0.0;
	if (contact.sun.w > 0.0 && dot(normal, contact.sun.xyz) > 0.0) {
		let facing = max(dot(normal, toward), 0.05);
		let shares = (vec4<f32>(0.0, 1.0, 2.0, 3.0) + start) * 0.125;
		sun = max(hidden_sun(pixel, here, normal, facing, shares), hidden_sun(pixel, here, normal, facing, shares + 0.5));
	}
	return vec4<u32>(look(sky, sun, here.z));
}

fn smaller(a: f32, b: f32) -> f32 {
	return select(b, a, abs(a) < abs(b));
}

// How much four texels count that are `off` a surface.
fn on_surface(off: vec4<f32>, room: f32) -> vec4<f32> {
	return clamp(2.0 - abs(off) / room, vec4<f32>(0.0), vec4<f32>(1.0));
}

@fragment
fn fs_even(@builtin(position) position: vec4<f32>) -> @location(0) vec4<u32> {
	let size = vec2<f32>(textureDimensions(looks));
	let texel = floor(position.xy);
	// The 4 x 4 around it, from one before to two after. A gather begins below on the
	// left and goes round, so the second of the first four is the texel itself.
	let four = array<vec4<u32>, 4>(
		textureGather(0, looks, nearest, texel / size),
		textureGather(0, looks, nearest, (texel + vec2<f32>(2.0, 0.0)) / size),
		textureGather(0, looks, nearest, (texel + vec2<f32>(0.0, 2.0)) / size),
		textureGather(0, looks, nearest, (texel + 2.0) / size),
	);
	let far_0 = distances_in(four[0]);
	let far_1 = distances_in(four[1]);
	let far_2 = distances_in(four[2]);
	let far_3 = distances_in(four[3]);
	let distance = far_0.y;
	let slope = vec2<f32>(
		smaller(far_1.x - distance, distance - far_0.x),
		smaller(far_2.z - distance, distance - far_0.z),
	);
	let left = slope.x * vec4<f32>(-1.0, 0.0, 0.0, -1.0) + distance;
	let right = slope.x * vec4<f32>(1.0, 2.0, 2.0, 1.0) + distance;
	let above = slope.y * vec4<f32>(0.0, 0.0, -1.0, -1.0);
	let below = slope.y * vec4<f32>(2.0, 2.0, 1.0, 1.0);
	let room = SAME * distance;
	let on_0 = on_surface(far_0 - left - above, room);
	let on_1 = on_surface(far_1 - right - above, room);
	let on_2 = on_surface(far_2 - left - below, room);
	let on_3 = on_surface(far_3 - right - below, room);
	let count = dot(on_0 + on_1 + on_2 + on_3, vec4<f32>(1.0));
	let sky_0 = hidden_sky_in(four[0]);
	let sky_1 = hidden_sky_in(four[1]);
	let sky_2 = hidden_sky_in(four[2]);
	let sky_3 = hidden_sky_in(four[3]);
	let mean = (dot(sky_0, on_0) + dot(sky_1, on_1) + dot(sky_2, on_2) + dot(sky_3, on_3)) / count;
	let squares = (dot(sky_0 * sky_0, on_0) + dot(sky_1 * sky_1, on_1) + dot(sky_2 * sky_2, on_2) + dot(sky_3 * sky_3, on_3)) / count;
	let sun = (dot(hidden_sun_in(four[0]), on_0) + dot(hidden_sun_in(four[1]), on_1) + dot(hidden_sun_in(four[2]), on_2) + dot(hidden_sun_in(four[3]), on_3)) / count;

	// The same place in the last frame, if it was seen.
	let here = vec4<f32>(at_one(texel * 2.0 + contact.places.xy) * distance, 1.0);
	let last_distance = dot(contact.last_z, here);
	let last_pixel = vec2<f32>(dot(contact.last_x, here), dot(contact.last_y, here)) / last_distance;
	let at = (last_pixel - 0.5 - contact.last.xy) * 0.5;
	let base = floor(at);
	let last = textureGather(0, last_found, nearest, (base + 1.0) / size);
	let last_room = 0.01 * last_distance + abs(slope.x) + abs(slope.y);
	let shares = gather_shares(at - base) * on_surface(distances_in(last) - last_distance, last_room);
	let share = dot(shares, vec4<f32>(1.0));
	let was_seen = contact.last.z > 0.0
		&& share > 0.1
		&& all(last_pixel >= vec2<f32>(0.0))
		&& all(last_pixel < contact.size.xy);

	// It's kept as far as this frame's looks differ. Where they don't, something has
	// come close or gone, and so it has if what was kept is off.
	let open = clamp(1.0 - mean, 0.0, 1.0);
	let spread = sqrt(max(squares - mean * mean, 0.0));
	let last_open = dot(sky_in(last), shares) / max(share, 1.0e-4);
	let held = clamp(last_open, open - spread, open + spread);
	let last_frames = dot(frames_in(last), shares) / max(share, 1.0e-4);
	let frames = select(0.0, select(last_frames, min(last_frames, 2.0), abs(held - last_open) > 0.02), was_seen);
	let sky = mix(held, open, 1.0 / (frames + 1.0));

	// Rounded up or down in turns, or the mean would stop short of where it goes.
	let turn = fract(52.9829189 * fract(dot(texel, vec2<f32>(0.06711056, 0.00583715))) + contact.pattern.x);
	let bits = u32(clamp(sky, 0.0, 1.0) * 255.0 + turn)
		| (u32(min(frames + 1.5, 7.0)) << 8u)
		| (u32((1.0 - min(sun, 1.0)) * 31.0 + turn) << 11u);
	return vec4<u32>(bits | pack2x16float(vec2<f32>(0.0, distance)));
}
