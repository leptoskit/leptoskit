//! The probes of a place as bytes, to keep in a file.
//!
//! After a mark and a version come, all packed together: where the grids start,
//! the bricks of each size, what their probes add for each direction of the sky
//! and of each part of the light that comes from other things, and what those
//! parts are.

use std::io::Read;
use std::io::Write;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use glam::IVec3;
use glam::Vec3;
use half::f16;

use super::ProbesError;
use super::directions::SKY;
use super::grid::Grid;
use super::grid::SIZES;
use super::modes::MODES;
use super::patches::SUNS;
use super::patches::Sent;

/// The first bytes of a file.
const MARK: [u8; 8] = *b"LKPROBES";
/// Counts up when a file means something else.
const VERSION: u32 = 2;
/// More than any place needs, unpacked.
const MOST_BYTES: u64 = 256 << 20;

/// How many numbers say what light a probe gets from other things.
pub(super) const PARTS: usize = 32;
/// The steps that numbers are kept in: how much of a direction of the sky is
/// seen, and each part of the other light.
pub(super) const SKY_STEP: f32 = 1.0 / 16.0;
pub(super) const PART_STEP: f32 = 1.0 / 1024.0;

/// What a file holds.
pub(super) struct Stored {
	/// Where the grids start, in metres.
	pub origin: IVec3,
	/// From large bricks to small ones.
	pub layers: Vec<Layer>,
	pub basis: Basis,
}

/// The bricks of one size, and what each of their probes adds.
pub(super) struct Layer {
	pub grid: Grid,
	/// How much of the sky is seen in each direction.
	pub sky: Vec<[f32; SKY]>,
	pub sky_steps: Vec<[i8; SKY]>,
	/// How much there is of each part of the light from other things.
	pub parts: Vec<[f32; PARTS]>,
	pub part_steps: Vec<[i16; PARTS]>,
}

/// What the parts of the light from other things are.
#[derive(Clone, Debug)]
pub(super) struct Basis {
	/// The light that each mode is of what all sources send, in each colour.
	pub modes: Vec<Sent>,
	/// How much of each mode a part has: from all around, and more on the side
	/// of +X, +Y, and +Z.
	pub parts: Vec<[f32; MODES * 4]>,
	/// Where the sun stands that the last sources are the light of.
	pub suns: Vec<Vec3>,
}

impl Layer {
	pub fn new(grid: Grid, sky_steps: Vec<[i8; SKY]>, part_steps: Vec<[i16; PARTS]>) -> Self {
		Self {
			grid,
			sky: sky_steps
				.iter()
				.map(|sky| sky.map(|steps| f32::from(steps) * SKY_STEP))
				.collect(),
			parts: part_steps
				.iter()
				.map(|parts| parts.map(|steps| f32::from(steps) * PART_STEP))
				.collect(),
			sky_steps,
			part_steps,
		}
	}

	/// Adds the bricks to `body`, and then what their probes say. All numbers of
	/// one kind follow each other, because they are alike.
	fn write(&self, body: &mut Vec<u8>) {
		let bricks = &self.grid.bricks;
		body.extend((bricks.len() as u32).to_le_bytes());

		for axis in 0..3 {
			let along = bricks.iter().map(|brick| brick[axis] as i16);
			body.extend(along.flat_map(i16::to_le_bytes));
		}

		for bin in 0..SKY {
			let steps = self.sky_steps.iter().map(|sky| sky[bin]);
			body.extend(steps.flat_map(i8::to_le_bytes));
		}

		for part in 0..PARTS {
			let steps = self.part_steps.iter().map(|parts| fold(parts[part]));
			let (low, high): (Vec<u8>, Vec<u8>) =
				steps.map(u16::to_le_bytes).map(<(u8, u8)>::from).unzip();
			body.extend(low);
			body.extend(high);
		}
	}

	/// The bricks of `size` that come next in `body`, as [`Self::write`] puts
	/// them there.
	fn read(size: i32, body: &mut Body<'_>) -> Option<Self> {
		let count = u32::from_le_bytes(body.number()?) as usize;
		let mut bricks = vec![IVec3::ZERO; count.min(body.0.len())];

		for axis in 0..3 {
			for brick in &mut bricks {
				brick[axis] = i32::from(i16::from_le_bytes(body.number()?));
			}
		}

		let grid = Grid::new(size, bricks);

		// Each brick once.
		if grid.bricks.len() != count {
			return None;
		}

		let mut sky = vec![[0_i8; SKY]; grid.count];
		let mut parts = vec![[0_i16; PARTS]; grid.count];

		for bin in 0..SKY {
			for (sky, steps) in sky.iter_mut().zip(body.take(grid.count)?) {
				sky[bin] = i8::from_le_bytes([*steps]);
			}
		}

		for part in 0..PARTS {
			let low = body.take(grid.count)?;
			let high = body.take(grid.count)?;

			for (parts, bytes) in parts.iter_mut().zip(low.iter().zip(high)) {
				parts[part] = unfold(u16::from_le_bytes([*bytes.0, *bytes.1]));
			}
		}

		Some(Self::new(grid, sky, parts))
	}
}

/// Numbers around zero without a sign, so that small ones have an empty upper
/// byte.
fn fold(steps: i16) -> u16 {
	((steps << 1) ^ (steps >> 15)) as u16
}

/// What [`fold`] made `folded` from.
fn unfold(folded: u16) -> i16 {
	(folded >> 1) as i16 ^ -((folded & 1) as i16)
}

impl Stored {
	pub fn to_bytes(&self) -> Vec<u8> {
		let mut body = Vec::new();
		let origin = self.origin.to_array();
		body.extend(origin.iter().flat_map(|value| value.to_le_bytes()));
		self.layers.iter().for_each(|layer| layer.write(&mut body));

		let modes = self.basis.modes.iter().flatten();
		let values = modes.chain(self.basis.parts.iter().flatten());
		body.extend(values.flat_map(|value| f16::from_f32(*value).to_le_bytes()));
		let suns = self.basis.suns.iter().flat_map(Vec3::to_array);
		body.extend(suns.flat_map(f32::to_le_bytes));

		let mut bytes = MARK.to_vec();
		bytes.extend(VERSION.to_le_bytes());
		let mut packer = ZlibEncoder::new(bytes, Compression::best());
		packer
			.write_all(&body)
			.and_then(|()| packer.finish())
			.expect("a `Vec` takes all that is written to it")
	}

	pub fn from_bytes(bytes: &[u8]) -> Result<Self, ProbesError> {
		let packed = bytes.strip_prefix(&MARK).ok_or(ProbesError::NotProbes)?;
		let (version, packed) = packed
			.split_first_chunk::<4>()
			.ok_or(ProbesError::NotProbes)?;
		let version = u32::from_le_bytes(*version);

		if version != VERSION {
			return Err(ProbesError::Version(version));
		}

		let mut body = Vec::new();
		ZlibDecoder::new(packed)
			.take(MOST_BYTES)
			.read_to_end(&mut body)
			.map_err(|_| ProbesError::Broken)?;
		read(&body).ok_or(ProbesError::Broken)
	}
}

/// What the unpacked bytes of a file say, unless some are missing or left over.
fn read(body: &[u8]) -> Option<Stored> {
	let mut body = Body(body);
	let origin = [body.number()?, body.number()?, body.number()?].map(i32::from_le_bytes);
	let mut layers = Vec::with_capacity(SIZES.len());

	for size in SIZES {
		layers.push(Layer::read(size, &mut body)?);
	}

	let mut basis = Basis {
		modes: vec![[0.0; _]; MODES],
		parts: vec![[0.0; _]; PARTS],
		suns: Vec::new(),
	};
	let modes = basis.modes.iter_mut().flatten();
	let parts = basis.parts.iter_mut().flatten();

	for value in modes.chain(parts) {
		let read = f16::from_le_bytes(body.number()?).to_f32();
		*value = Some(read).filter(|value| value.is_finite())?;
	}

	while !body.0.is_empty() {
		let sun = [body.number()?, body.number()?, body.number()?].map(f32::from_le_bytes);
		basis.suns.push(Vec3::from(sun));
	}

	let suns = basis.suns.iter();
	let is_right = basis.suns.len() <= SUNS && suns.copied().all(Vec3::is_normalized);
	is_right.then_some(Stored {
		origin: origin.into(),
		layers,
		basis,
	})
}

/// Bytes that are still to be read.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
	fn take(&mut self, count: usize) -> Option<&'a [u8]> {
		let (bytes, rest) = self.0.split_at_checked(count)?;
		self.0 = rest;
		Some(bytes)
	}

	fn number<const N: usize>(&mut self) -> Option<[u8; N]> {
		self.take(N)?.try_into().ok()
	}
}
