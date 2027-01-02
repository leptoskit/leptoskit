//! Looks around from places in the scene.

use glam::Vec3;

use super::directions;
use super::directions::LOOKS;
use super::directions::SKY;
use super::modes::MODES;
use super::modes::add;
use super::obstacles::Hit;
use super::obstacles::Obstacles;
use super::patches::LIFT;
use super::patches::Patches;
use super::work::Random;

/// How far off a surface its light is looked up, in metres. The same number is
/// in `shader/probes.wgsl`. It keeps the two sides of a thin roof apart.
pub(super) const OFF: f32 = 0.12;

/// The least room for the head of someone who looks at a place, in metres. No
/// one sees what is under a low floor, and it is dark there. The probes nearby
/// should be right for those who stand on the floor.
const HEADROOM: f32 = 0.5;

/// What a place in the scene sees.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sample {
	/// Where its light is looked up.
	pub place: Vec3,
	/// Zero in the air.
	pub normal: Vec3,
	/// The side whose light from other things it knows: a surface's own, or any
	/// in the air.
	pub facing: Vec3,
	/// One bit for each direction of the sky: whether it was looked at from in
	/// front of the surface, whether it was looked at past its back, and whether
	/// it is seen.
	pub looked: u32,
	pub behind: u32,
	pub seen: u32,
	/// How much of what it sees is further up or down than `HEADROOM`: from how
	/// many sides someone could see it. This is how much it matters. Nothing
	/// inside things.
	pub open: f32,
	/// What comes from other things, over pi.
	pub bounced: [f32; MODES],
}

impl Sample {
	/// Looks around from `place`. Inside things, where no one can be, it sees
	/// nothing and doesn't matter.
	pub fn look(
		scene: &Obstacles<'_>,
		patches: &Patches,
		place: Vec3,
		normal: Vec3,
		random: &mut Random,
	) -> Self {
		let facing = if normal == Vec3::ZERO {
			random.anywhere()
		} else {
			normal
		};

		let mut sample = Self {
			place: place + normal * OFF,
			normal,
			facing,
			looked: 0,
			behind: 0,
			seen: 0,
			open: 0.0,
			bounced: [0.0; MODES],
		};

		let from = place + normal * LIFT;
		let weights = directions::weights(facing);
		let mut around = Around::default();
		let mut counted = 0.0;

		for (bin, weight) in weights.into_iter().enumerate() {
			let Some(toward) = direction(bin, normal, random) else {
				continue;
			};
			let hit = scene.hit(from, toward);
			let is_sky = bin < SKY;
			sample.looked |= u32::from(is_sky) << (bin % SKY);
			sample.seen |= u32::from(is_sky && hit.is_none()) << (bin % SKY);

			// What light comes from there counts where it reaches the side that
			// faces `facing`.
			let weight = weight * f32::from(toward.dot(facing) > 0.0);
			let light = patches.along(from, toward, hit.as_ref());
			add(&mut sample.bounced, light, weight);
			counted += weight;
			around.add(toward, hit.as_ref());
		}

		if around.is_inside() {
			sample.seen = 0;
			sample.bounced = [0.0; MODES];

			return sample;
		}

		let times = 1.0 / f32::max(counted, 1.0e-6);
		sample.bounced.iter_mut().for_each(|light| *light *= times);
		sample.open = around.open();
		sample
	}

	/// Also looks at the sky on the side that the surface turns its back to. None
	/// of it reaches the surface, but the probes around it should know.
	pub fn look_behind(mut self, scene: &Obstacles<'_>, random: &mut Random) -> Self {
		for bin in (0..SKY).filter(|bin| self.looked >> bin & 1 == 0) {
			let toward = directions::look(bin, random.next(), random.next());
			self.behind |= 1 << bin;
			self.seen |= u32::from(!scene.blocks(self.place, toward)) << bin;
		}

		self
	}

	/// The same light, as someone in front of `other` gets to see it: through
	/// the thin surface that the two are on either side of.
	pub fn through(&self, other: &Self) -> Self {
		Self {
			place: other.place,
			open: other.open,
			..*self
		}
	}

	/// How much each direction of the sky counts for the light that reaches it.
	pub fn weights(&self) -> [f32; SKY] {
		let weights = directions::weights(self.normal);
		std::array::from_fn(|bin| {
			let looked = self.looked >> bin & 1;
			looked as f32 * weights[bin]
		})
	}

	/// How much the probes should know of each direction of the sky.
	pub fn asks(&self) -> [f32; SKY] {
		let weights = self.weights();
		std::array::from_fn(|bin| {
			let behind = self.behind >> bin & 1;
			weights[bin] + behind as f32 / LOOKS as f32
		})
	}

	/// 1 for each direction of the sky that is seen.
	pub fn sky(&self) -> [f32; SKY] {
		std::array::from_fn(|bin| (self.seen >> bin & 1) as f32)
	}
}

/// What the rays from a place meet.
#[derive(Default)]
struct Around {
	rays: usize,
	/// How many go further up or down than `HEADROOM`.
	far: usize,
	/// How many meet the back of something, and how many do so close by.
	backs: usize,
	close_backs: usize,
	/// How many go down, and how many of those meet the front of something.
	down: usize,
	ground: usize,
}

impl Around {
	fn add(&mut self, toward: Vec3, hit: Option<&Hit>) {
		/// How close a thing's walls are to those inside it, in metres.
		const CLOSE: f32 = 0.5;

		let is_down = toward.y <= 0.0;
		let is_back = hit.is_some_and(|hit| hit.is_back);
		let is_within = |most: f32| hit.is_some_and(|hit| hit.distance < most);
		let is_low = hit.is_some_and(|hit| hit.distance * toward.y.abs() <= HEADROOM);

		self.rays += 1;
		self.far += usize::from(!is_low);
		self.backs += usize::from(is_back);
		self.close_backs += usize::from(is_back && is_within(CLOSE));
		self.down += usize::from(is_down);
		self.ground += usize::from(is_down && hit.is_some() && !is_back);
	}

	/// Whether the place is under the ground or inside a thing. Rays that go down
	/// from there meet the front of nothing. A surface that faces up has too few
	/// of them to tell by.
	fn is_inside(&self) -> bool {
		if self.down >= 8 {
			self.ground * 2 < self.down
		} else {
			self.backs * 10 >= self.rays * 9 && self.close_backs * 2 >= self.rays
		}
	}

	/// From how many sides someone could see the place.
	fn open(&self) -> f32 {
		(self.far as f32 / self.rays as f32).max(0.02)
	}
}

/// A direction in `bin` that is in front of `normal`, if there is any.
fn direction(bin: usize, normal: Vec3, random: &mut Random) -> Option<Vec3> {
	const TRIES: usize = 6;

	(0..TRIES)
		.map(|_| directions::look(bin, random.next(), random.next()))
		.find(|toward| normal == Vec3::ZERO || toward.dot(normal) > 0.0)
}

const _: () = assert!(LOOKS == SKY * 2 && SKY == 32);
