//! Repeatable random choices for tests that try many scenes.

pub(crate) struct Dice(u64);

impl Dice {
	pub(crate) const fn new(seed: u64) -> Self {
		Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
	}

	/// A number below `sides`.
	pub(crate) fn roll(&mut self, sides: u32) -> u32 {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		(self.0 >> 20) as u32 % sides
	}
}
