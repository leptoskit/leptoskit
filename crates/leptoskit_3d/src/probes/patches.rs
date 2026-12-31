//! The light that the surfaces of a place send on.
//!
//! Surfaces are taken together in patches: all that lies in one cube and faces
//! the same way. How much light a patch sends on, for light from each direction
//! of the sky, holds for every hour. Few of these numbers are independent, so
//! [`Modes`] keep what matters of them.

use std::collections::HashMap;

use glam::Vec3;

use super::colors::Color;
use super::directions;
use super::directions::LIGHTS;
use super::modes::MODES;
use super::modes::Modes;
use super::modes::add;
use super::obstacles::Hit;
use super::obstacles::Obstacles;
use super::obstacles::Spot;
use super::work::Random;
use super::work::Threads;

/// Where light comes from: each direction of the sky, the ground beyond the
/// place, and places of the sun.
pub(super) const SOURCES: usize = FIRST_SUN + SUNS;
/// The ground among them.
pub(super) const GROUND: usize = LIGHTS;
/// And the first place of the sun.
pub(super) const FIRST_SUN: usize = GROUND + 1;
/// The most places of the sun that there can be.
pub(super) const SUNS: usize = 24;
/// The light that something sends on, for one unit from each source: red from
/// all of them, then green, then blue.
pub(super) type Sent = [f32; SOURCES * 3];

/// How far from its surface a ray starts, in metres.
pub(super) const LIFT: f32 = 0.004;

/// The edge of a patch's cube where people get to, and elsewhere.
const NEAR: f32 = 0.5;
const FAR: f32 = 4.0;
/// How deep a patch is where people get to, on the way it faces. The undersides of
/// the outer straws of a roof are lit by the day, and close to a dark ceiling.
const DEEP: f32 = 0.125;
/// Where the cubes start. Floors and walls stand at round numbers. On the border
/// between two cubes, a ray would find the empty one as often as not.
const START: Vec3 = Vec3::new(-0.271, -0.339, -0.313);
/// Points on a patch that stand for all of it.
const SPOTS: usize = 12;
/// Rays from each of them, to find what light it gets from other patches.
const RAYS: usize = 24;
/// How far a point must see, in metres, to be seen from there. One that sees
/// nothing, or only the backs of things because it is inside one, counts a little
/// too, for patches that have no other.
const SEEN: f32 = 0.4;
const LEAST_SEEN: f32 = 0.02;
/// How often light goes on from one patch to the next.
const BOUNCES: usize = 5;

pub(super) struct Patches {
	near: [Vec3; 2],
	ids: HashMap<Key, u32>,
	/// What each patch sends on.
	sent: Vec<[f32; MODES]>,
	/// What the ground beyond the place sends on, for its own light.
	pub ground: [f32; MODES],
	pub modes: Modes,
}

/// A cube, what it is for, and the side that a patch faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key([i32; 3], Kind, u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
	/// A small cube, where people get to.
	Near,
	/// All that lies in the small ones of a large cube, for a ray that ends in one
	/// without a patch: a surface can be too small for any spot to be on it.
	Around,
	/// A large cube, elsewhere.
	Far,
}

impl Key {
	/// The patch on the other side of the same surfaces.
	fn behind(self) -> Self {
		let Self(cube, kind, side) = self;
		Self(cube, kind, side ^ 1)
	}
}

/// A point on a patch.
#[derive(Clone, Copy)]
struct Point {
	place: Vec3,
	normal: Vec3,
	color: Color,
}

/// What a ray from a patch meets.
#[derive(Clone, Copy)]
enum Met {
	Patch(u32),
	Ground,
	/// The sky, whose light is counted by itself, or something no one sees.
	Nothing,
}

/// The patches that a surface at `place` belongs to, from the one that fits it best.
fn keys(near: &[Vec3; 2], place: Vec3, normal: Vec3) -> impl Iterator<Item = Key> {
	let axis = normal.abs().max_position();
	let side = axis as u8 * 2 + u8::from(normal[axis] < 0.0);
	let cube = |size: f32| ((place - START) / size).floor();
	let (mut small, large) = (cube(NEAR), cube(FAR));
	let low = START + small * NEAR;
	let is_near = (low + NEAR).cmpge(near[0]).all() && low.cmple(near[1]).all();
	small[axis] = cube(DEEP)[axis];
	let kinds = if is_near {
		[Some((small, Kind::Near)), Some((large, Kind::Around))]
	} else {
		[Some((large, Kind::Far)), None]
	};
	let kinds = kinds.into_iter().flatten();
	kinds.map(move |(cube, kind)| Key(cube.as_ivec3().to_array(), kind, side))
}

/// The number of the patch at `place`.
fn find(ids: &HashMap<Key, u32>, near: &[Vec3; 2], place: Vec3, normal: Vec3) -> Option<u32> {
	keys(near, place, normal).find_map(|key| ids.get(&key).copied())
}

/// What the points of a patch see of the place. Each counts as much as it is seen
/// from elsewhere: it is always dark inside a wall and between two layers of
/// thatch, and nobody looks there.
struct Looked {
	/// The cosine-weighted share of what a surface gets, over pi, from one unit
	/// of light from each source.
	got: [f32; SOURCES],
	/// What else there is around, and how much of all around it is.
	met: Vec<(Met, f32)>,
	color: Color,
}

/// What patches are made for.
pub(super) struct Wanted<'a> {
	/// Where people get to.
	pub near: [Vec3; 2],
	/// Where the sun can stand.
	pub suns: &'a [Vec3],
	/// How high the water is.
	pub water: Option<f32>,
}

impl Patches {
	/// The light that `scene` sends on, whose surfaces `spots` cover evenly.
	pub fn new(
		scene: &Obstacles<'_>,
		spots: &[Spot],
		wanted: &Wanted<'_>,
		threads: Threads,
		seed: u32,
	) -> Self {
		let near = wanted.near;
		let patches = gather(scene, spots, wanted, seed);
		let ids: HashMap<Key, u32> = (0..)
			.zip(&patches)
			.map(|(id, (key, _))| (*key, id))
			.collect();

		let looked = threads.map(&patches, |index, (_, points)| {
			let random = &mut Random::new(index as u32 ^ seed);
			look(scene, points, wanted.suns, random, |place, normal| {
				find(&ids, &near, place, normal)
			})
		});
		let behind: Vec<Option<usize>> = patches
			.iter()
			.map(|(key, _)| ids.get(&key.behind()).map(|id| *id as usize))
			.collect();
		let sent = send_on(&looked, &behind, threads);
		log::debug!(
			target: leptoskit_log::target::GPU,
			"light bounces between {} patches",
			patches.len(),
		);

		// Close by it counts more.
		let counts: Vec<f32> = patches
			.iter()
			.map(|(Key(_, kind, _), _)| if *kind == Kind::Near { 1.0 } else { 0.2 })
			.collect();
		let mut ground = [0.0; SOURCES * 3];
		add_ground(&mut ground, 1.0);
		let modes = Modes::new(&sent, &counts, &matters(wanted.suns), &ground, threads);
		Self {
			near,
			ids,
			sent: threads.map(&sent, |_, sent| modes.of(sent)),
			ground: modes.of(&ground),
			modes,
		}
	}

	/// What comes back along a ray that ends at `hit`, or at nothing. The sky's
	/// own light is not in it.
	pub fn along(&self, from: Vec3, toward: Vec3, hit: Option<&Hit>) -> &[f32; MODES] {
		const NOTHING: &[f32; MODES] = &[0.0; MODES];

		match hit {
			Some(hit) => {
				let place = from + toward * hit.distance;
				let id = find(&self.ids, &self.near, place, hit.normal);
				id.map_or(NOTHING, |id| &self.sent[id as usize])
			}
			None if toward.y <= 0.0 => &self.ground,
			None => NOTHING,
		}
	}
}

/// How right the light of each source should be, next to the others.
///
/// The sun is as bright as all the sky, from a single place. Where that is known,
/// each part of the sky matters less, because many of them add up.
fn matters(suns: &[Vec3]) -> [f32; SOURCES] {
	const SKY: f32 = 0.25;

	let mut matters = [1.0; SOURCES];

	if !suns.is_empty() {
		matters[..LIGHTS].fill(SKY);
	}

	matters
}

/// The patches that `spots` make, in an order of their own.
fn gather(
	scene: &Obstacles<'_>,
	spots: &[Spot],
	wanted: &Wanted<'_>,
	seed: u32,
) -> Vec<(Key, Vec<Point>)> {
	let mut patches: HashMap<Key, Vec<Point>> = HashMap::new();
	let mut random = Random::new(seed);

	for spot in spots {
		// Water keeps nearly all of the light that goes into it.
		let is_wet = wanted.water.is_some_and(|height| spot.place.y < height);
		let color = if is_wet {
			Color::default()
		} else {
			scene.color(spot)
		};

		// Both sides, even of what is only drawn from one. The inside of a thing
		// gets no light, and sends none on.
		for normal in [spot.normal, -spot.normal] {
			let point = Point {
				place: spot.place + normal * LIFT,
				normal,
				color,
			};

			for key in keys(&wanted.near, spot.place, normal) {
				keep(patches.entry(key).or_default(), point, &mut random);
			}
		}
	}

	let mut patches: Vec<_> = patches.into_iter().collect();
	patches.sort_unstable_by_key(|(key, _)| *key);
	patches
}

/// Keeps the first points of a patch, and then some in place of others.
fn keep(points: &mut Vec<Point>, point: Point, random: &mut Random) {
	if points.len() < SPOTS {
		points.push(point);
	} else if random.next() < 0.5 {
		let other = (random.next() * SPOTS as f32) as usize;
		points[other] = point;
	}
}

/// Adds `much` light from the ground beyond the place.
fn add_ground(light: &mut Sent, much: f32) {
	for channel in 0..3 {
		light[channel * SOURCES + GROUND] += much;
	}
}

/// What a patch gets from the sources, and what else it sees.
fn look(
	scene: &Obstacles<'_>,
	points: &[Point],
	suns: &[Vec3],
	random: &mut Random,
	patch: impl Fn(Vec3, Vec3) -> Option<u32>,
) -> Looked {
	let mut looked = Looked {
		got: [0.0; SOURCES],
		met: Vec::with_capacity(points.len() * RAYS),
		color: Color::default(),
	};
	let mut all = 0.0;

	for point in points {
		let mut met = [Met::Nothing; RAYS];
		let mut far = 0;

		for met in &mut met {
			let toward = random.in_front(point.normal);
			let hit = scene.hit(point.place, toward);
			let sees = |hit: &Hit| hit.distance > SEEN && !hit.is_back;
			far += u8::from(hit.as_ref().is_none_or(sees));
			*met = match hit {
				Some(hit) => {
					let id = patch(point.place + toward * hit.distance, hit.normal);
					id.map_or(Met::Nothing, Met::Patch)
				}
				None if toward.y < 0.0 => Met::Ground,
				None => Met::Nothing,
			};
		}

		let counts = (f32::from(far) * 2.0 / RAYS as f32).clamp(LEAST_SEEN, 1.0);
		let arrives = |toward: Vec3| {
			let facing = toward.dot(point.normal);
			let arrives = facing > 0.0 && !scene.blocks(point.place, toward);
			f32::from(arrives) * facing * counts / std::f32::consts::PI
		};
		let (sky, others) = looked.got.split_at_mut(LIGHTS);

		for (bin, got) in sky.iter_mut().enumerate() {
			*got += arrives(directions::light(bin, random.next(), random.next()));
		}

		for (sun, got) in suns.iter().zip(&mut others[FIRST_SUN - LIGHTS..]) {
			*got += arrives(*sun);
		}

		looked.color.back += point.color.back * counts;
		looked.color.through += point.color.through * counts;
		looked.met.extend(met.map(|met| (met, counts)));
		all += counts;
	}

	looked.got = looked.got.map(|got| got / all);
	looked.color.back /= all;
	looked.color.through /= all;

	for (_, share) in &mut looked.met {
		*share /= all * RAYS as f32;
	}

	looked
}

/// Sends the light on from patch to patch. `behind` has the other side of each.
fn send_on(looked: &[Looked], behind: &[Option<usize>], threads: Threads) -> Vec<Sent> {
	let nothing = [0.0; SOURCES * 3];
	let mut sent = vec![nothing; looked.len()];

	for _ in 0..BOUNCES {
		let got = threads.map(looked, |_, looked| looked.all_light(&sent));
		sent = threads.map(looked, |index, looked| {
			let other = behind[index].map_or(&nothing, |behind| &got[behind]);
			looked.passed_on(&got[index], other)
		});
	}

	sent
}

impl Looked {
	/// What the patch sends on of the light it `got`, and of what its other side
	/// got.
	fn passed_on(&self, got: &Sent, other: &Sent) -> Sent {
		let Color { back, through } = self.color;
		std::array::from_fn(|index| {
			let channel = index / SOURCES;
			got[index] * back[channel] + other[index] * through[channel]
		})
	}

	/// All the light that the patch gets: from the sources, and from the other
	/// patches, which have `sent` it on.
	fn all_light(&self, sent: &[Sent]) -> Sent {
		let mut light: Sent = std::array::from_fn(|index| self.got[index % SOURCES]);

		for (met, share) in &self.met {
			match met {
				Met::Patch(id) => add(&mut light, &sent[*id as usize], *share),
				Met::Ground => add_ground(&mut light, *share),
				Met::Nothing => {}
			}
		}

		light
	}
}
