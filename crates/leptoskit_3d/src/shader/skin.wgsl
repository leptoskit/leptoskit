// Skin, and other bodies that light gets into. It spreads under the surface and
// leaves again close by, red light the furthest. So the edge of shade is soft and
// warm, bumps show less in the colour than in the shine, and thin parts glow where
// the sun is behind them.
//
// Nothing here adds light: over all the ways that light can come from, what comes
// out is as much as from a plain surface of that colour.

// How wide the edge of shade gets, next to how far light spreads on a ball with a
// radius of 1. This and the curve in `lit_under` are fitted to Burley's profile on
// balls, and at most 0.02 off it where light spreads up to 0.08 of the radius.
const EDGE_WIDTH: f32 = 3.2;
// How flat bumps get, for each metre that light spreads. Pores are 1 to 2 mm apart.
const BUMPS_FADE: f32 = 4200.0;
// The furthest that light can spread, and how thick a body is that it no longer shines
// through, next to how far it goes before it turns.
const FURTHEST_SPREAD: f32 = 1.12;
const OPAQUE: f32 = 15.0;
// How far it can be to where light came in, next to how thick the body is there. It
// may come at a slant, and a map calls a part thinner if light goes further in it
// than in the rest. Much more would skip what stands close by, as a nose does before
// a lip.
const FURTHEST_WAY: f32 = 9.0;

// How far light spreads under the surface, in metres, if it comes out in `color`
// (Christensen and Burley, "Approximate Reflectance Profiles for Efficient
// Subsurface Scattering"). Theirs is 1 / (1.85 - c + 7 |c - 0.8|^3), and this at most
// 1.4% off it.
fn spread_under(color: vec3<f32>) -> vec3<f32> {
	return material.body.rgb * (0.186 + color * (0.38 + color * (1.601 - 1.073 * color)));
}

// How much a surface turns along each metre, in radians. It takes derivatives, so
// all fragments have to call it.
fn bend_of(normal: vec3<f32>, position: vec3<f32>) -> f32 {
	return length(fwidth(normal)) / max(length(fwidth(position)), 1.0e-6);
}

// How much of the light that gets into a slab leaves by the other side, if a thick
// one brings back `color`. Some of it hits nothing on the way, so dark skin lets
// through more than it brings back, and in the colour that goes furthest. Fitted to a
// simulation, without a square root or an exponential, which cost too much here. It is
// at most 0.07 off it for dark colours, and 0.1 for white.
fn share_across(color: vec3<f32>, thickness: f32) -> vec3<f32> {
	let paths = thickness / material.body.rgb;
	let lost = max(0.976 - color * (2.069 - 1.067 * color), vec3<f32>(0.0));
	let root = 1.0 + paths * (0.375 + lost * (0.5 + 0.35 * lost * paths));
	return 1.0 / (root * root);
}

// Whether any light shines through where a body is that thick.
fn shines_through(thickness: f32) -> bool {
	return thickness < OPAQUE * longest_path();
}

// What happens to the light that skin lets in. For red, green, and blue each.
struct Under {
	// The colour of what comes out on the side that the light fell on, and on the other.
	near: vec3<f32>,
	across: vec3<f32>,
	// How wide the edge of its shade is, as the cosine of the light's angle, and how
	// much of the bumps is left in it.
	edge_width: vec3<f32>,
	bumps: vec3<f32>,
}

fn under_skin(surface: Surface) -> Under {
	let color = surface.thin.rgb;
	let let_in = surface.thin.w * (1.0 - surface.metallic);
	let spread = spread_under(color);
	let across = share_across(color, surface.thickness) * select(0.0, 1.0, shines_through(surface.thickness));
	return Under(
		// Both together are never more than what got in, whatever the colour.
		let_in * color * (1.0 - across) * (1.0 + across * (1.0 - color)),
		let_in * across,
		clamp(EDGE_WIDTH * surface.bend * spread, vec3<f32>(1.0e-4), vec3<f32>(1.0)),
		1.0 / (1.0 + BUMPS_FADE * spread),
	);
}

// How much of a light comes out from under skin, where a plain surface has the cosine
// of its angle: `own` without bumps, and `bumpy` with them.
fn lit_under(under: Under, own: f32, bumpy: f32) -> vec3<f32> {
	let cosine = own + select(0.0, bumpy - own, own > 0.0) * under.bumps;
	// The corner of a cosine that ends at 0, rounded off. What that adds, the last
	// factor takes away again: it is near 1 / (1 + width^2 / 3).
	let width = under.edge_width;
	let round = clamp(cosine + width, vec3<f32>(0.0), 2.0 * width);
	return max(cosine, round * round / (4.0 * width)) * (1.0 - 0.26 * width * width);
}

// The light that the sun and the lamps send to skin, added up. Doing in the lamps'
// loop what comes after it would make every frame slower, with lamps or without.
struct Sent {
	// What falls on this side, and the mean of its cosines times how bright it is. Bumps
	// face a light less than a smooth surface does, and `own` is as much less, or skin
	// would turn red where its bumps fade.
	front: vec3<f32>,
	own: f32,
	bumpy: f32,
	// What gets in by the other side.
	back: vec3<f32>,
	// How far towards a lamp behind the skin to look for what shades it.
	past: f32,
}

var<private> sent: Sent;

// `fresnel` is what the surface reflects of this light, so that it does not get in.
fn send(light: vec3<f32>, fresnel: vec3<f32>, own: f32, bumpy: f32) {
	// A light that is far round the edge of shade counts less, or it would darken
	// what another one lights.
	let front = light * (1.0 - fresnel) * clamp(1.0 + 2.0 * own, 0.0, 1.0);
	let bright = front.r + front.g + front.b;
	sent.front += front;
	sent.own += bright * own;
	sent.bumpy += bright * bumpy;
	// Nothing says how the other side faces, only that it is not much like this one: the
	// rim of an ear is seen edge-on where its back has the sun full on it. So this is a
	// cosine as broad as can be, which lets in as much over all the ways light can come.
	let away = 0.5 - 0.5 * own;
	sent.back += light * (0.75 * away * away);
}

// All light that skin scatters of the sky's, and what comes out from under it of the
// sun's and the lamps'. `diffuse` is the colour of what does not get in. `fresnel` is
// what the surface reflects of the sun, and `mirrored` of the sky. `probed` is the
// light at this place.
fn light_from_skin(
	surface: Surface,
	diffuse: vec3<f32>,
	fresnel: vec3<f32>,
	mirrored: vec3<f32>,
	sun: f32,
	probed: Probed,
) -> vec3<f32> {
	let l = globals.light_direction.xyz;
	send(
		globals.light_color.rgb * (globals.light_direction.w * sun),
		fresnel,
		dot(surface.geo_n, l) * dot(surface.geo_n, surface.n),
		max(dot(surface.n, l), 0.0) * bump_light(surface.n, surface.geo_n, l),
	);
	let under = under_skin(surface);
	let bright = max(sent.front.r + sent.front.g + sent.front.b, 1.0e-6);
	let lit = lit_under(under, sent.own / bright, sent.bumpy / bright) * sent.front;
	let facing = mix(surface.geo_n, surface.n, under.bumps.g);
	let around = scattered_around(probed, facing, vec3<f32>(1.0), surface.ao);
	let sky = in_place(probed, around) * globals.light_color.w;
	// Behind an ear is a head, so what the sky sends to its back comes off skin first.
	return (under.near * lit + under.across * sent.back) / PI
		+ (diffuse + under.near + under.across * surface.thin.rgb) * sky * (1.0 - mirrored);
}

// Where the sun gets into skin that faces `own`, to look up whether anything is in its
// way. xyz: how the surface there faces; w: how far to go towards the sun first. That
// skips the body itself, whether it is an ear or the round of a cheek: past the edge of
// shade, light only comes out where it goes through less than that. `edge_width` is how
// far past the edge that is.
fn way_in(own: vec3<f32>, l: vec3<f32>, thickness: f32, edge_width: f32) -> vec4<f32> {
	let facing = dot(own, l);
	// The far side of a thick body is dark, and nothing is looked up for it.
	let is_lit = facing < 0.0 && (facing > -edge_width || shines_through(thickness));
	return vec4<f32>(own, 0.0) + select(0.0, 1.0, is_lit) * vec4<f32>(-2.0 * facing * l, way_past(thickness));
}

// How far to go towards a light behind skin that is so thick, so that it doesn't stand
// in its own light.
fn way_past(thickness: f32) -> f32 {
	return min(FURTHEST_WAY * thickness, OPAQUE * longest_path());
}

fn longest_path() -> f32 {
	return max(material.body.r, max(material.body.g, material.body.b));
}

// The most that `Under.edge_width` can be, before the colour is known.
fn widest_edge(bend: f32) -> f32 {
	return EDGE_WIDTH * FURTHEST_SPREAD * longest_path() * bend;
}
