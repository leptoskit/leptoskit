//! The directions a probe tells apart, and those that light comes from.

use std::f32::consts::TAU;
use std::sync::LazyLock;

use glam::Vec3;
use glam::Vec4;

/// Directions all around, each with the same solid angle.
pub(super) const LOOKS: usize = 64;
/// The first of them that are above the horizon.
pub(super) const SKY: usize = LOOKS / 2;
/// Directions above the horizon that light comes from. There are more of them,
/// so that the light of a low sun moves on in small steps.
pub(super) const LIGHTS: usize = LIGHT_BANDS * LIGHT_SECTORS;

const BANDS: usize = 8;
const SECTORS: usize = LOOKS / BANDS;
const LIGHT_BANDS: usize = 8;
const LIGHT_SECTORS: usize = 16;

/// The direction at the height `y`, and `turn` of a whole turn around.
fn toward(y: f32, turn: f32) -> Vec3 {
	let wide = (1.0 - y * y).max(0.0).sqrt();
	let (sin, cos) = (turn * TAU).sin_cos();
	Vec3::new(wide * cos, y, wide * sin)
}

/// A direction in `bin` of all around, for `u` and `v` from 0 to 1.
pub(super) fn look(bin: usize, u: f32, v: f32) -> Vec3 {
	// Bands of the same height have the same area.
	let down = ((bin / SECTORS) as f32 + u) / BANDS as f32;
	let turn = ((bin % SECTORS) as f32 + v) / SECTORS as f32;
	toward(1.0 - 2.0 * down, turn)
}

/// A direction in `bin` of those that light comes from.
pub(super) fn light(bin: usize, u: f32, v: f32) -> Vec3 {
	let down = ((bin / LIGHT_SECTORS) as f32 + u) / LIGHT_BANDS as f32;
	let turn = ((bin % LIGHT_SECTORS) as f32 + v) / LIGHT_SECTORS as f32;
	toward(1.0 - down, turn)
}

/// The mean of `of` over a bin whose directions `within` gives.
pub(super) fn mean<T>(within: impl Fn(f32, f32) -> Vec3, of: impl Fn(Vec3) -> T) -> T
where
	T: std::iter::Sum + std::ops::Mul<f32, Output = T>,
{
	const ACROSS: usize = 4;
	let step = |index: usize| (index as f32 + 0.5) / ACROSS as f32;
	(0..ACROSS * ACROSS)
		.map(|index| of(within(step(index / ACROSS), step(index % ACROSS))))
		.sum::<T>()
		* (1.0 / (ACROSS * ACROSS) as f32)
}

/// How much each direction counts on a surface that faces `normal`, or in the
/// air where `normal` is zero. They add up to 1.
pub(super) fn weights(normal: Vec3) -> [f32; LOOKS] {
	/// Four directions in each bin, which stand for all of it.
	static POINTS: LazyLock<[[Vec3; 4]; LOOKS]> = LazyLock::new(|| {
		std::array::from_fn(|bin| {
			[(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)].map(|(u, v)| look(bin, u, v))
		})
	});

	if normal == Vec3::ZERO {
		return [1.0 / LOOKS as f32; LOOKS];
	}

	let each = POINTS.map(|points| {
		points
			.iter()
			.map(|point| point.dot(normal).max(0.0))
			.sum::<f32>()
	});
	let sum: f32 = each.iter().sum();
	each.map(|value| value / sum)
}

/// What light from `direction` adds to a probe's four numbers, whose dot product
/// with `(1, normal)` is what a surface gets of it.
///
/// A surface gets most from in front of it and nothing from behind, which such
/// a sum can only come near to. This is the one that is nearest for all ways a
/// surface can face, where a way counts `(1 + normal.y)²`: the sky lights the
/// ground and walls, and little that faces down. With each way alike, the ground
/// under a roof would get a third too much from the low sky around it.
pub(super) fn light_from(direction: Vec3) -> Vec4 {
	let y = direction.y;
	let around = 0.5 + y * 5.0 / 16.0;
	Vec4::new(
		(5.0 - 3.0 * y * y) / 16.0,
		direction.x * around,
		(15.0 * y * y + 16.0 * y - 5.0) / 32.0,
		direction.z * around,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_first_half_of_all_directions_is_the_sky() {
		for bin in 0..LOOKS {
			let up = look(bin, 0.5, 0.5).y > 0.0;
			assert_eq!(up, bin < SKY, "{bin}");
		}

		assert!((0..LIGHTS).all(|bin| light(bin, 0.5, 0.5).y > 0.0));
	}

	#[test]
	fn a_wall_counts_what_is_in_front_of_it() {
		let weights = weights(Vec3::X);
		assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1.0e-5);

		for (bin, weight) in weights.iter().enumerate() {
			if look(bin, 0.5, 0.5).x < -0.4 {
				assert!(*weight < 1.0e-6, "{bin} is behind it, but counts {weight}");
			}
		}
	}

	/// What the four numbers say of the light in bins that `from` picks, next to
	/// what a surface gets of it that turns to each of them.
	fn found_and_right(from: impl Fn(Vec3) -> bool, normal: Vec3) -> (f32, f32) {
		let lights = || (0..LIGHTS).map(|bin| light(bin, 0.5, 0.5));
		let found = |of: &dyn Fn(Vec3) -> bool| {
			let sum: Vec4 = lights().filter(|light| of(*light)).map(light_from).sum();
			sum.dot((1.0, normal).into())
		};
		let right = |of: &dyn Fn(Vec3) -> bool| {
			let each = lights().filter(|light| of(*light));
			each.map(|light| light.dot(normal).max(0.0)).sum::<f32>()
		};
		let all = |_: Vec3| true;
		let share = (found(&from) / found(&all)).clamp(0.0, 1.0);
		(share, right(&from) / right(&all))
	}

	#[test]
	fn four_numbers_come_near_to_what_a_surface_gets() {
		let low = |light: Vec3| light.y < 0.6;
		let beside = |light: Vec3| light.x > 0.0;

		for (found, right) in [
			found_and_right(low, Vec3::Y),
			found_and_right(low, Vec3::X),
			found_and_right(beside, Vec3::Y),
			found_and_right(beside, Vec3::X),
			found_and_right(beside, Vec3::NEG_X),
			found_and_right(beside, Vec3::Z),
		] {
			assert!((found - right).abs() < 0.06, "{found}, not {right}");
		}
	}
}
