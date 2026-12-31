//! Bakes the probes of a place.

use std::collections::HashMap;
use std::collections::HashSet;

use glam::IVec3;
use glam::Vec3;

use super::ProbeSettings;
use super::Standing;
use super::directions::SKY;
use super::file::Basis;
use super::file::Layer;
use super::file::PART_STEP;
use super::file::PARTS;
use super::file::SKY_STEP;
use super::file::Stored;
use super::fit::Line;
use super::fit::fit;
use super::grid::Grid;
use super::grid::SIZES;
use super::grid::cube;
use super::grid::neighbours;
use super::grid::together;
use super::modes::MODES;
use super::modes::add;
use super::modes::dot;
use super::modes::principal;
use super::obstacles::Obstacles;
use super::obstacles::Spot;
use super::patches::Patches;
use super::patches::SUNS;
use super::patches::Wanted;
use super::samples::Sample;
use super::sum_at;
use super::work::Random;
use super::work::Threads;

/// The widest a place can be, in metres: as far as the renderer's index goes.
const WIDEST: f32 = 500.0;
/// The most points on surfaces that light bounces off.
const SPOTS: f32 = 600_000.0;
/// The most samples of the first look around.
const FIRST: f32 = 300_000.0;
/// The most samples on a square metre in the first look around where people get
/// to.
const CLOSE: f32 = 10.0;
/// Samples on a square metre in bricks whose probes are a metre apart. Those of
/// other sizes get as many for each cell between probes.
const EACH_CELL: f32 = 10.0;
/// Samples in the air of a brick.
const IN_AIR: usize = 60;
/// How much more a sample in the air counts than one on a surface. There are
/// fewer of them, but people and what they carry are lit there.
const AIR_COUNTS: f32 = 4.0;
/// How much more it matters what is off where people get to.
const NEAR_COUNTS: f32 = 10.0;
/// How the bricks that are left after the largest are shared out, by size. What
/// one size doesn't need, the next can have.
const SHARES: [f32; 4] = [0.15, 0.35, 0.85, 1.0];

/// What light from other things comes to, for each way of the normal: from all
/// around, and more on the side of +X, +Y, and +Z.
type Bounced = [[f32; MODES]; 4];

/// What samples miss by that lie close together and face the same way. Taken
/// together, it should be nothing.
#[derive(Clone, Copy, Default)]
struct Missed {
	count: f32,
	sum: f32,
	squares: f32,
}

impl Missed {
	fn add(&mut self, miss: f32, counts: f32) {
		self.count += counts;
		self.sum += miss * counts;
		self.squares += miss * miss * counts;
	}

	/// How much there is to gain where the samples are. It is nothing if they
	/// miss by too little to see, or by no more than chance.
	fn gain(self) -> f32 {
		const MISS: f32 = 0.015;
		const FEWEST: f32 = 3.0;

		let Self {
			count,
			sum,
			squares,
		} = self;
		let mean = sum / count;
		let spread = (squares / count - mean * mean).max(1.0e-4) * count / (count - 1.0);
		let shows = count >= FEWEST && mean.abs() > MISS && mean * mean > 3.0 * spread / count;
		f32::from(shows) * count * mean * mean
	}
}

/// The bricks of one size, and what their probes add.
struct Level {
	layer: Layer,
	bounced: Vec<Bounced>,
}

pub(super) struct Bake<'a> {
	scene: Obstacles<'a>,
	patches: Patches,
	/// Where the sun can stand.
	suns: Vec<Vec3>,
	/// Where people get to.
	near: [Vec3; 2],
	/// Where the grids start. Everything but the scene and its patches is
	/// measured from there.
	origin: Vec3,
	samples: Vec<Sample>,
	levels: Vec<Level>,
	bricks: usize,
	seed: u32,
	threads: Threads,
}

impl<'a> Bake<'a> {
	pub fn new(things: &[Standing<'a>], settings: &ProbeSettings) -> Self {
		let threads = Threads::new(settings.threads);
		let [a, b] = settings.near;
		let near = [a.min(b), a.max(b)];
		let scene = Obstacles::new(things);
		let area = scene.area().max(1.0);
		let each = (SPOTS / area).min(1.0);
		let mut spots = spots(&scene, each, 1, |_| true);

		// Closer together where people get to.
		let inside = |place: Vec3| place.cmpge(near[0]).all() && place.cmple(near[1]).all();
		let close = spots.iter().filter(|spot| inside(spot.place));
		let close = close.count().max(1) as f32;
		let more = (SPOTS / close).min(10.0);
		spots.extend(self::spots(&scene, more * each, 2, inside));
		let suns = suns(settings);
		let wanted = Wanted {
			near,
			suns: &suns,
			water: settings.water,
		};
		let patches = Patches::new(&scene, &spots, &wanted, threads, 3);

		let mut bake = Self {
			scene,
			patches,
			suns,
			near,
			origin: Vec3::ZERO,
			samples: Vec::new(),
			levels: Vec::new(),
			bricks: settings.bricks,
			seed: 4,
			threads,
		};
		bake.look_from_surfaces((FIRST / area).min(1.5), |_| true);

		let left_out = spots.iter().filter(|spot| !bake.reaches(spot.place));
		let left_out = left_out.count() as f32 / spots.len().max(1) as f32;

		if left_out > 0.0 {
			log::warn!(
				target: leptoskit_log::target::GPU,
				"light probes: {:.1}% of the surfaces get none, as they are more than {} m from the \
				 middle of `ProbeSettings::near`",
				left_out * 100.0,
				WIDEST * 0.5,
			);
		}

		// Where people get to, small things count too.
		let each = FIRST / (area.max(SPOTS) * (close / SPOTS));
		bake.look_from_surfaces(each.min(CLOSE), inside);
		bake.choose_origin();

		// And in the air around them.
		let touched = bake.used(2);
		bake.look_from_air(&touched, 2, 2);
		bake
	}

	pub fn run(mut self) -> Stored {
		for index in 0..SIZES.len() {
			self.refine(index);
		}

		self.finish()
	}

	/// Moves the grids so that as few of the largest bricks as can be have
	/// something in them.
	fn choose_origin(&mut self) {
		const STEP: i32 = 2;

		let cubes = self.used(STEP);
		let mut origin = IVec3::ZERO;

		for axis in [1, 0, 2] {
			let bricks = |start: i32| {
				let mut origin = origin;
				origin[axis] = start;
				let origin = origin.as_vec3();
				let middles = cubes
					.iter()
					.map(|cube| (cube.as_vec3() + 0.5) * STEP as f32);
				let bricks = middles.flat_map(|middle| with_margin(middle - origin));
				bricks.collect::<HashSet<_>>().len()
			};
			let starts = (0..SIZES[0]).step_by(STEP as usize);
			origin[axis] = starts.min_by_key(|start| bricks(*start)).unwrap_or(0);
		}

		self.origin = origin.as_vec3();
		self.near = self.near.map(|corner| corner - self.origin);

		for sample in &mut self.samples {
			sample.place -= self.origin;
		}
	}

	/// The cubes that have samples in them.
	fn used(&self, size: i32) -> HashSet<IVec3> {
		self.samples
			.iter()
			.map(|sample| cube(sample.place, size))
			.collect()
	}

	/// Adds samples on the surfaces that lie where it is `wanted`, `each` of them
	/// on a square metre.
	fn look_from_surfaces(&mut self, each: f32, wanted: impl Fn(Vec3) -> bool) {
		let origin = self.origin;
		let seed = self.next_seed();
		let spots = spots(&self.scene, each, seed, |place| {
			self.reaches(place) && wanted(place - origin)
		});
		let seed = self.next_seed();
		let found = self.threads.map(&spots, |index, spot| {
			self.look_from(spot, &mut Random::new(index as u32 ^ seed))
		});
		self.keep(found.into_iter().flatten().flatten());
	}

	/// Looks around from the sides of a surface that can be seen, and through it
	/// where light gets through.
	fn look_from(&self, spot: &Spot, random: &mut Random) -> [Option<Sample>; 4] {
		let mut look = |normal| {
			let sample = Sample::look(&self.scene, &self.patches, spot.place, normal, random);
			let has_dark_back = !spot.thin && sample.open > 0.0;

			if has_dark_back {
				sample.look_behind(&self.scene, random)
			} else {
				sample
			}
		};
		let front = look(spot.normal);

		if !spot.double_sided && !spot.thin {
			return [Some(front), None, None, None];
		}

		let back = look(-spot.normal);
		// Whoever looks at one side sees some of the other's light.
		let through = |light: Sample, side| spot.thin.then(|| light.through(side));
		[
			Some(front),
			Some(back),
			through(back, &front),
			through(front, &back),
		]
	}

	/// Adds `each` samples in the air of each of the `cubes` of `size`.
	fn look_from_air(&mut self, cubes: &HashSet<IVec3>, size: i32, each: usize) {
		let mut random = Random::new(self.next_seed());
		let mut cubes: Vec<IVec3> = cubes.iter().copied().collect();
		cubes.sort_unstable_by_key(IVec3::to_array);
		let corners = cubes
			.into_iter()
			.flat_map(|cube| std::iter::repeat_n(cube.as_vec3(), each));
		let places = corners.map(|corner| {
			let within = Vec3::new(random.next(), random.next(), random.next());
			(corner + within) * size as f32 + self.origin
		});
		let places: Vec<Vec3> = places.filter(|place| self.reaches(*place)).collect();
		let seed = self.next_seed();
		let found = self.threads.map(&places, |index, place| {
			let random = &mut Random::new(index as u32 ^ seed);
			Sample::look(&self.scene, &self.patches, *place, Vec3::ZERO, random)
		});
		self.keep(found.into_iter());
	}

	/// Whether `place` is in the area that can have probes.
	fn reaches(&self, place: Vec3) -> bool {
		let middle = (self.near[0] + self.near[1]) * 0.5 + self.origin;
		(place - middle).abs().max_element() < WIDEST * 0.5
	}

	fn keep(&mut self, found: impl Iterator<Item = Sample>) {
		let found = found.filter(|sample| sample.open > 0.0);
		self.samples.extend(found.map(|sample| Sample {
			place: sample.place - self.origin,
			..sample
		}));
	}

	fn next_seed(&mut self) -> u32 {
		self.seed += 0x0100_0000;
		self.seed
	}

	/// Adds the bricks of one size where they help.
	fn refine(&mut self, index: usize) {
		let size = SIZES[index];
		let places = if index == 0 {
			// Some way around everything, so that the light can turn into the
			// open sky's. No one looks from below.
			let places = self.samples.iter().map(|sample| sample.place);
			places.flat_map(with_margin).collect()
		} else {
			let grids = self.levels.iter().map(|level| &level.layer.grid);
			let have: usize = grids.map(|grid| grid.bricks.len()).sum();
			let left = self.bricks.saturating_sub(have) as f32;
			let places = self.worth(size, (left * SHARES[index - 1]) as usize);
			let each = EACH_CELL * (4.0 / size as f32).powi(2);
			self.look_from_surfaces(each, |place| places.contains(&cube(place, size)));
			self.look_from_air(&places, size, IN_AIR);
			places
		};

		let grid = Grid::new(size, places);
		let used = self.used(size);
		let still = if index == 0 {
			// Below the lowest bricks nothing has to fit.
			grid.edges(|brick| !grid.has(brick + IVec3::Y))
		} else {
			grid.edges(|brick| used.contains(&brick))
		};

		let lines = self.lines(&grid, Self::sky_line);
		let sky = fit(&grid, &still, lines, self.threads);
		let lines = self.lines(&grid, Self::bounced_line);
		let bounced = fit(&grid, &still, lines, self.threads);

		// The next size makes up for what is rounded off here.
		let sky = sky
			.iter()
			.map(|[sky]| sky.map(|added| (added / SKY_STEP).round() as i8))
			.collect();

		log::info!(
			target: leptoskit_log::target::GPU,
			"light probes: {} bricks of {size} m, {} probes, after {} looks around",
			grid.bricks.len(),
			grid.count,
			self.samples.len(),
		);
		self.levels.push(Level {
			layer: Layer::new(grid, sky, Vec::new()),
			bounced,
		});
	}

	/// The lines that the samples in `grid` give.
	fn lines<const J: usize>(
		&self,
		grid: &Grid,
		line: impl Fn(&Self, &Grid, usize, &Sample) -> Line<J, 32> + Sync,
	) -> Vec<Line<J, 32>> {
		let lines = self.threads.map(&self.samples, |_, sample| {
			let brick = grid.brick_at(sample.place)?;
			Some(line(self, grid, brick, sample))
		});
		lines.into_iter().flatten().collect()
	}

	fn sky_line(&self, grid: &Grid, brick: usize, sample: &Sample) -> Line<1, SKY> {
		let counts = if sample.normal == Vec3::ZERO {
			AIR_COUNTS
		} else {
			1.0
		};

		// So that each direction counts as one sample, where it counts at all.
		let times = SKY as f32 * sample.open * counts;
		Line {
			brick,
			between: grid.between(brick, sample.place),
			ways: [1.0],
			weights: sample.asks().map(|weight| weight * times),
			wanted: self.missed(sample),
		}
	}

	fn bounced_line(&self, grid: &Grid, brick: usize, sample: &Sample) -> Line<4, MODES> {
		let by = self.bounced_at(sample.place, sample.facing);
		Line {
			brick,
			between: grid.between(brick, sample.place),
			ways: ways(sample.facing),
			weights: [sample.open; MODES],
			wanted: std::array::from_fn(|mode| sample.bounced[mode] - by[mode]),
		}
	}

	/// How much more of the sky `sample` sees in each direction than the probes
	/// say so far.
	fn missed(&self, sample: &Sample) -> [f32; SKY] {
		let layers = self.levels.iter();
		let layers = layers.map(|Level { layer, .. }| (&layer.grid, &layer.sky));
		let by = sum_at([1.0; SKY], layers, sample.place, sample.place);
		let seen = sample.sky();
		std::array::from_fn(|bin| seen[bin] - by[bin])
	}

	/// What comes from other things at `place`, on a side that faces `facing`,
	/// by the probes so far.
	fn bounced_at(&self, place: Vec3, facing: Vec3) -> [f32; MODES] {
		// Without any, open ground lies below.
		let below = (1.0 - facing.y) * 0.5;
		let mut sum = self.patches.ground.map(|light| light * below);

		for Level { layer, bounced } in &self.levels {
			let grid = &layer.grid;
			let Some(brick) = grid.brick_at(place) else {
				continue;
			};
			let between = grid.between(brick, place);

			for (corner, part) in between.corners.into_iter().zip(between.parts) {
				let probe = grid.probes[brick][usize::from(corner)];
				let ways = ways(facing).into_iter().zip(&bounced[probe as usize]);
				ways.for_each(|(way, added)| add(&mut sum, added, part * way));
			}
		}

		sum
	}

	/// The bricks of `size` that could get the light more right, about `most` of
	/// them: those where it would show the most, and those beside them that have
	/// something close to them.
	fn worth(&self, size: i32, most: usize) -> HashSet<IVec3> {
		let beside = self.beside(size);
		let mut found = HashSet::new();

		for place in self.gains(size) {
			if found.len() >= most {
				break;
			}

			let bricks = together(place, size);
			let others = bricks.filter_map(|brick| beside.get(&brick)).flatten();
			let all = others.copied().chain([place]);
			found.extend(all.flat_map(|brick| together(brick, size)));
		}

		found
	}

	/// The bricks of `size` in which the light would get more right, from the
	/// one with the most to gain. Of those that come together, only the first.
	fn gains(&self, size: i32) -> Vec<IVec3> {
		let misses = self.threads.map(&self.samples, |_, sample| {
			dot(&sample.weights(), &self.missed(sample))
		});
		// Of each eighth of a brick, for each way that samples face.
		let mut groups: HashMap<(IVec3, usize), Missed> = HashMap::new();

		for (sample, miss) in self.samples.iter().zip(misses) {
			let eighth = (sample.place / size as f32 * 2.0).floor().as_ivec3();
			let group = groups.entry((eighth, side(sample.normal))).or_default();
			group.add(miss, sample.open);
		}

		let mut groups: Vec<_> = groups.into_iter().collect();
		groups.sort_unstable_by_key(|((eighth, side), _)| (eighth.to_array(), *side));
		let mut gains: HashMap<IVec3, f32> = HashMap::new();

		for ((eighth, _), missed) in groups {
			let middle = (eighth.as_vec3() + 0.5) * size as f32 * 0.5;
			let is_near = self.is_near(middle, middle);
			let counts = if is_near { NEAR_COUNTS } else { 1.0 };

			let first = together(eighth.div_euclid(IVec3::splat(2)), size).next();
			*gains.entry(first.unwrap_or_default()).or_default() += missed.gain() * counts;
		}

		let mut gains: Vec<(IVec3, f32)> = gains.into_iter().collect();
		gains.retain(|(first, gain)| *gain > 0.0 && self.can_have(*first, size));
		gains.sort_unstable_by(|(one, gain), (other, more)| {
			let places = one.to_array().cmp(&other.to_array());
			more.total_cmp(gain).then(places)
		});
		gains.into_iter().map(|(first, _)| first).collect()
	}

	/// Whether people get to somewhere between `low` and `high`.
	fn is_near(&self, low: Vec3, high: Vec3) -> bool {
		let [first, last] = self.near;
		high.cmpgt(first).all() && low.cmplt(last).all()
	}

	/// Whether there can be bricks of `size` at `first`: small ones are only
	/// where people get to.
	fn can_have(&self, first: IVec3, size: i32) -> bool {
		/// The largest that are small.
		const SMALL: i32 = 2;

		let low = (first * size).as_vec3();
		size > SMALL || self.is_near(low, low + SMALL as f32)
	}

	/// For each cube of `size`, its neighbours that have something close to
	/// them. Without a neighbour, the probes between the two could add nothing.
	fn beside(&self, size: i32) -> HashMap<IVec3, HashSet<IVec3>> {
		const CLOSE: f32 = 0.2;

		let used = self.used(size);
		let mut beside: HashMap<IVec3, HashSet<IVec3>> = HashMap::new();

		for sample in &self.samples {
			let cube = cube(sample.place, size);
			let part = sample.place / size as f32 - cube.as_vec3();
			// Neighbours on the sides that the sample is close to.
			let low = Vec3::select(part.cmplt(Vec3::splat(CLOSE)), Vec3::NEG_ONE, Vec3::ZERO);
			let high = Vec3::select(part.cmpgt(Vec3::splat(1.0 - CLOSE)), Vec3::ONE, Vec3::ZERO);
			let (low, high) = (low.as_ivec3(), high.as_ivec3());
			let close = neighbours().filter(|step| step.cmpge(low).all() && step.cmple(high).all());
			let others = close.map(|step| cube + step);
			let others = others.filter(|other| *other != cube && used.contains(other));

			for other in others {
				beside.entry(cube).or_default().insert(other);
			}
		}

		beside
	}

	/// How much each probe of `grid` shows: on how many surfaces, and most where
	/// people get to.
	fn shows(&self, grid: &Grid) -> Vec<f32> {
		const ELSEWHERE: f32 = 0.1;

		let mut shows = vec![0.0; grid.count];

		for sample in &self.samples {
			let Some(brick) = grid.brick_at(sample.place) else {
				continue;
			};
			let is_near = self.is_near(sample.place, sample.place);
			let counts = sample.open * if is_near { 1.0 } else { ELSEWHERE };
			let between = grid.between(brick, sample.place);

			for (corner, part) in between.corners.into_iter().zip(between.parts) {
				let probe = grid.probes[brick][usize::from(corner)];
				shows[probe as usize] += part * counts;
			}
		}

		shows
	}

	/// Puts everything in as few numbers as a file needs.
	fn finish(self) -> Stored {
		let flat: Vec<[f32; MODES * 4]> = self
			.levels
			.iter()
			.flat_map(|level| &level.bounced)
			.map(|bounced| {
				let mut flat = [0.0; MODES * 4];
				flat.copy_from_slice(bounced.as_flattened());
				flat
			})
			.collect();
		let counts: Vec<f32> = self
			.levels
			.iter()
			.flat_map(|level| self.shows(&level.layer.grid))
			.collect();
		let parts = principal(&flat, &counts, PARTS, self.threads);
		let stored: Vec<[i16; PARTS]> = self.threads.map(&flat, |_, bounced| {
			std::array::from_fn(|part| (dot(&parts[part], bounced) / PART_STEP).round() as i16)
		});
		let mut stored = stored.into_iter();
		let layers = self.levels.into_iter().map(|level| {
			let grid = level.layer.grid;
			let parts = stored.by_ref().take(grid.count).collect();
			Layer::new(grid, level.layer.sky_steps, parts)
		});
		Stored {
			origin: self.origin.as_ivec3(),
			layers: layers.collect(),
			basis: Basis {
				modes: self.patches.modes.sent,
				parts,
				suns: self.suns,
			},
		}
	}
}

/// The directions of the sun that `settings` asks for.
fn suns(settings: &ProbeSettings) -> Vec<Vec3> {
	let suns = settings.suns.iter().filter_map(|sun| sun.try_normalize());
	let suns: Vec<Vec3> = suns.collect();

	if suns.len() > SUNS {
		log::warn!(
			target: leptoskit_log::target::GPU,
			"light probes: only the first {SUNS} of {} in `ProbeSettings::suns` count",
			suns.len(),
		);
	}

	suns.into_iter().take(SUNS).collect()
}

/// Points spread over the surfaces of `scene`, `each` of them for a square
/// metre.
fn spots(scene: &Obstacles<'_>, each: f32, seed: u32, wanted: impl Fn(Vec3) -> bool) -> Vec<Spot> {
	let mut random = Random::new(seed);
	let mut spots = Vec::new();
	scene.spots(
		each,
		|| random.next(),
		|spot| {
			if wanted(spot.place) {
				spots.push(spot);
			}
		},
	);
	spots
}

/// Which way `normal` faces the most, out of six. In the air, without one, it is
/// a seventh.
fn side(normal: Vec3) -> usize {
	if normal == Vec3::ZERO {
		return 6;
	}

	let axis = normal.abs().max_position();
	axis * 2 + usize::from(normal[axis] < 0.0)
}

/// The largest bricks at `place` and close to it, but for those below.
fn with_margin(place: Vec3) -> impl Iterator<Item = IVec3> {
	/// Two cells between probes.
	const MARGIN: f32 = SIZES[0] as f32 / 2.0;

	(0..18).map(move |step| {
		let step = Vec3::new(
			(step % 3 - 1) as f32,
			(step / 9) as f32,
			(step / 3 % 3 - 1) as f32,
		);
		cube(place + step * MARGIN, SIZES[0])
	})
}

/// How much each of a probe's four numbers counts on a side that faces
/// `facing`.
fn ways(facing: Vec3) -> [f32; 4] {
	[1.0, facing.x, facing.y, facing.z]
}
