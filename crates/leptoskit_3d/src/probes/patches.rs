//! The light that the surfaces of a place send on.
//!
//! Surfaces are taken together in patches: all that lies in one cube and faces
//! the same way. How much light a patch sends on, for light from each direction
//! of the sky, holds for every hour. Few of these numbers are independent, so
//! [`Modes`] keep what matters of them.

use std::collections::HashMap;

use glam::IVec3;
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

/// Where light comes from: each direction of the sky, and the ground beyond the
/// place.
pub(super) const SOURCES: usize = LIGHTS + 1;
/// The last of them.
pub(super) const GROUND: usize = LIGHTS;
/// The light that something sends on, for one unit from each source: red from
/// all of them, then green, then blue.
pub(super) type Sent = [f32; SOURCES * 3];

/// How far from its surface a ray starts, in metres.
pub(super) const LIFT: f32 = 0.004;

/// The edge of a patch's cube where people get to, and elsewhere.
const NEAR: f32 = 1.0;
const FAR: f32 = 4.0;
/// Where the cubes start. Floors and walls stand at round numbers. On the border
/// between two cubes, a ray would find the empty one as often as not.
const START: Vec3 = Vec3::new(-0.271, -0.339, -0.313);
/// Points on a patch that stand for all of it.
const SPOTS: usize = 12;
/// Rays from each of them, to find what light it gets from other patches.
const RAYS: usize = 24;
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

/// A cube, its size, and the side that a patch faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key([i32; 3], bool, u8);

impl Key {
	/// The patch on the other side of the same surfaces.
	fn behind(self) -> Self {
		let Self(cube, is_near, side) = self;
		Self(cube, is_near, side ^ 1)
	}
}

/// A point on a patch.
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

fn key(near: &[Vec3; 2], place: Vec3, normal: Vec3) -> Key {
	let cube = |size: f32| ((place - START) / size).floor();
	let small = cube(NEAR);
	let middle = START + (small + 0.5) * NEAR;
	let is_near = middle.cmpge(near[0]).all() && middle.cmple(near[1]).all();
	let cube: IVec3 = if is_near { small } else { cube(FAR) }.as_ivec3();
	let axis = normal.abs().max_position();
	let faces = axis as u8 * 2 + u8::from(normal[axis] < 0.0);
	Key(cube.to_array(), is_near, faces)
}

/// The cosine-weighted share of what a surface gets, over pi, from one unit of
/// light from each source.
type Got = [f32; SOURCES];

impl Patches {
	/// The light that `scene` sends on, whose surfaces `spots` cover evenly.
	pub fn new(
		scene: &Obstacles<'_>,
		spots: &[Spot],
		near: [Vec3; 2],
		threads: Threads,
		seed: u32,
	) -> Self {
		let patches = gather(scene, spots, &near, seed);
		let ids: HashMap<Key, u32> = (0..)
			.zip(&patches)
			.map(|(id, (key, _))| (*key, id))
			.collect();

		let looked = threads.map(&patches, |index, (_, points)| {
			let random = &mut Random::new(index as u32 ^ seed);
			look(scene, points, random, |place, normal| {
				ids.get(&key(&near, place, normal)).copied()
			})
		});
		let behind: Vec<Option<usize>> = patches
			.iter()
			.map(|(key, _)| ids.get(&key.behind()).map(|id| *id as usize))
			.collect();
		let sent = send_on(&patches, &behind, &looked, threads);
		log::debug!(
			target: leptoskit_log::target::GPU,
			"light bounces between {} patches",
			patches.len(),
		);

		// Close by it counts more.
		let counts: Vec<f32> = patches
			.iter()
			.map(|(Key(_, is_near, _), _)| if *is_near { 1.0 } else { 0.2 })
			.collect();
		let mut ground = [0.0; SOURCES * 3];
		add_ground(&mut ground);
		let modes = Modes::new(&sent, &counts, &ground, threads);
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
				let key = key(&self.near, from + toward * hit.distance, hit.normal);
				let id = self.ids.get(&key);
				id.map_or(NOTHING, |id| &self.sent[*id as usize])
			}
			None if toward.y <= 0.0 => &self.ground,
			None => NOTHING,
		}
	}
}

/// The patches that `spots` make, in an order of their own.
fn gather(
	scene: &Obstacles<'_>,
	spots: &[Spot],
	near: &[Vec3; 2],
	seed: u32,
) -> Vec<(Key, Vec<Point>)> {
	let mut patches: HashMap<Key, Vec<Point>> = HashMap::new();
	let mut random = Random::new(seed);

	for spot in spots {
		let color = scene.color(spot);

		// Both sides, even of what is only drawn from one. The inside of a thing
		// gets no light, and sends none on.
		for normal in [spot.normal, -spot.normal] {
			let points = patches.entry(key(near, spot.place, normal)).or_default();
			let point = Point {
				place: spot.place + normal * LIFT,
				normal,
				color,
			};
			keep(points, point, &mut random);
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

/// Adds one unit of light from the ground beyond the place.
fn add_ground(light: &mut Sent) {
	for channel in 0..3 {
		light[channel * SOURCES + GROUND] += 1.0;
	}
}

/// What a patch gets from the sources, and what else it sees.
fn look(
	scene: &Obstacles<'_>,
	points: &[Point],
	random: &mut Random,
	patch: impl Fn(Vec3, Vec3) -> Option<u32>,
) -> (Got, Vec<Met>) {
	let mut got = [0.0; SOURCES];
	let mut met = Vec::with_capacity(points.len() * RAYS);

	for point in points {
		for (bin, got) in got.iter_mut().take(LIGHTS).enumerate() {
			let toward = directions::light(bin, random.next(), random.next());
			let facing = toward.dot(point.normal);
			let arrives = facing > 0.0 && !scene.blocks(point.place, toward);
			*got += f32::from(arrives) * facing / std::f32::consts::PI;
		}

		met.extend((0..RAYS).map(|_| {
			let toward = random.in_front(point.normal);
			let hit = scene.hit(point.place, toward);
			let ground = if toward.y < 0.0 {
				Met::Ground
			} else {
				Met::Nothing
			};
			hit.map_or(ground, |hit| {
				let id = patch(point.place + toward * hit.distance, hit.normal);
				id.map_or(Met::Nothing, Met::Patch)
			})
		}));
	}

	(got.map(|got| got / points.len() as f32), met)
}

/// Sends the light on from patch to patch. `behind` has the other side of each.
fn send_on(
	patches: &[(Key, Vec<Point>)],
	behind: &[Option<usize>],
	looked: &[(Got, Vec<Met>)],
	threads: Threads,
) -> Vec<Sent> {
	let nothing = [0.0; SOURCES * 3];
	let mut sent = vec![nothing; patches.len()];

	for _ in 0..BOUNCES {
		let got = threads.map(looked, |_, looked| all_light(looked, &sent));
		sent = threads.map(patches, |index, (_, points)| {
			let other = behind[index].map_or(&nothing, |behind| &got[behind]);
			passed_on(points, &got[index], other)
		});
	}

	sent
}

/// What a patch with these points sends on of the light it `got`, and of what
/// its other side got.
fn passed_on(points: &[Point], got: &Sent, other: &Sent) -> Sent {
	let mean = |of: fn(&Color) -> Vec3| {
		points.iter().map(|point| of(&point.color)).sum::<Vec3>() / points.len() as f32
	};
	let (back, through) = (mean(|color| color.back), mean(|color| color.through));
	std::array::from_fn(|index| {
		let channel = index / SOURCES;
		got[index] * back[channel] + other[index] * through[channel]
	})
}

/// All the light that a patch gets: from the sources, and from the other
/// patches it has `met`, which have `sent` it on.
fn all_light((got, met): &(Got, Vec<Met>), sent: &[Sent]) -> Sent {
	let mut light = [0.0_f32; SOURCES * 3];

	for met in met {
		match met {
			Met::Patch(id) => add(&mut light, &sent[*id as usize], 1.0),
			Met::Ground => add_ground(&mut light),
			Met::Nothing => {}
		}
	}

	let rays = met.len().max(1) as f32;

	for (index, light) in light.iter_mut().enumerate() {
		*light = *light / rays + got[index % SOURCES];
	}

	light
}
