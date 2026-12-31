//! What is irregular about a character, worked out from its seed and the game's
//! clock alone: the same two always give the same, whenever it was made.

/// A number from 0 to 1 that is always the same for the same `seed` and `count`,
/// and has nothing to do with the one for the next. The method is `SplitMix64`.
fn chance(seed: u64, count: u64) -> f64 {
	const STEP: u64 = 0x9e37_79b9_7f4a_7c15;
	let mut bits = seed
		.wrapping_mul(STEP)
		.wrapping_add(count)
		.wrapping_mul(STEP);
	bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);

	((bits ^ (bits >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

/// Something that happens once in every stretch of time, at any moment of it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rhythm {
	/// How long a stretch is, in seconds.
	pub every: f64,
	/// How long it takes. It is over before the next stretch begins.
	pub takes: f64,
	/// Tells the chances of one rhythm from those of another.
	pub stream: u64,
}

impl Rhythm {
	/// Which stretch it is `now`, and how many seconds ago the moment in it came.
	/// That is less than 0 while it is still to come.
	pub fn at(&self, seed: u64, now: f64) -> (u64, f64) {
		let stretch = (now / self.every).floor();
		let count = stretch as u64;
		let moment = f64::from(self.chance(seed, count, 0)) * (self.every - self.takes);

		(count, now - stretch * self.every - moment)
	}

	/// The chance, from 0 to 1, of the stretch at `count`. Each `of` is another
	/// one; the moment it happens at is the first.
	pub fn chance(&self, seed: u64, count: u64, of: u64) -> f32 {
		chance(seed, (self.stream << 56) | (of << 48) | count) as f32
	}
}
