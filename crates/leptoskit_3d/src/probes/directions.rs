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

/// The bins of light around `direction`, and how much of its light each stands
/// for. They add up to 1, so that a sun which moves lights things evenly.
pub(super) fn lights_around(direction: Vec3) -> [(usize, f32); 4] {
	let down = (1.0 - direction.y) * LIGHT_BANDS as f32 - 0.5;
	let down = down.clamp(0.0, (LIGHT_BANDS - 1) as f32);
	let turn = direction.z.atan2(direction.x) / TAU * LIGHT_SECTORS as f32 - 0.5;
	let (band, sector) = (down.floor(), turn.floor());
	let (lower, further) = (down - band, turn - sector);
	let parts = [
		(0, 0, (1.0 - lower) * (1.0 - further)),
		(0, 1, (1.0 - lower) * further),
		(1, 0, lower * (1.0 - further)),
		(1, 1, lower * further),
	];
	parts.map(|(below, beside, part)| {
		let band = (band as usize + below).min(LIGHT_BANDS - 1);
		let sector = (sector as i32 + beside).rem_euclid(LIGHT_SECTORS as i32);
		(band * LIGHT_SECTORS + sector as usize, part)
	})
}

/// How a sun in the direction `toward` is shared between the ones in `suns`, which
/// follow each other on its way, and how much of it is none of theirs because it
/// is too far off.
pub(super) fn suns_around(toward: Vec3, suns: &[Vec3]) -> ([(usize, f32); 2], f32) {
	/// How far off it still is one of theirs, and how far off it no longer is at
	/// all, in radians.
	const CLOSE: f32 = 0.1;
	const FAR: f32 = 0.2;

	let ways = suns.iter().enumerate().map(|(index, sun)| {
		let next = (index + 1).min(suns.len() - 1);
		let way = suns[next] - sun;
		let along = (toward - sun).dot(way) / way.length_squared().max(1.0e-9);
		let along = along.clamp(0.0, 1.0);
		let off = (sun + way * along).angle_between(toward);
		(off, [(index, 1.0 - along), (next, along)])
	});
	let nearest = ways.min_by(|(one, _), (other, _)| one.total_cmp(other));
	let (off, shares) = nearest.unwrap_or((FAR, [(0, 0.0); 2]));
	let theirs = 1.0 - ((off - CLOSE) / (FAR - CLOSE)).clamp(0.0, 1.0);
	(
		shares.map(|(sun, share)| (sun, share * theirs)),
		1.0 - theirs,
	)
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

/// What light from `direction` adds to a probe's four numbers. Their dot product
/// with `(1, normal)`, next to the open sky's, is how much a surface has left of
/// the open sky's light.
///
/// A surface gets most from in front of it and nothing from behind, which a sum
/// of four can only come near to. All of this light comes from above, so none of
/// it reaches a surface that faces straight down, and what the others get of it is
/// close to `1 + normal.y` times such a sum. These are the nearest four for all
/// ways a surface can face. The open sky's have the same factor, so it is not in
/// what a probe says. A sum that comes near to the light itself, without the
/// factor, is off by twice as much, and by half on what faces down.
pub(super) fn light_from(direction: Vec3) -> Vec4 {
	let y = direction.y;
	let level = 40.0 + 15.0 * y;
	Vec4::new(
		33.0 - (8.0 + 15.0 * y) * y,
		direction.x * level,
		(40.0 + 30.0 * y) * y - 30.0,
		direction.z * level,
	) / 96.0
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

	/// What the four numbers say that a surface gets of the light in bins that
	/// `from` picks, next to what it gets if it turns to each of them. Open ground
	/// gets 1 from all.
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
		let open: f32 = lights().map(|light| light.y).sum();
		(share * right(&all) / open, right(&from) / open)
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
			found_and_right(low, Vec3::new(0.7, -0.7, 0.0)),
			found_and_right(beside, Vec3::new(0.7, -0.7, 0.0)),
			found_and_right(beside, Vec3::new(-0.7, 0.7, 0.0)),
		] {
			assert!((found - right).abs() < 0.03, "{found}, not {right}");
		}
	}

	/// A sun on its way is between two of the places it passes. One far off is
	/// none of them, and in between it is some of both, without a step.
	#[test]
	fn a_sun_is_shared_between_the_places_it_passes() {
		let suns = [0.1, 0.3, 0.7].map(|height| toward(height, 0.1));

		for (index, sun) in suns.iter().enumerate() {
			let (shares, rest) = suns_around(*sun, &suns);
			assert!(rest < 1.0e-6);
			let here = shares.iter().filter(|(near, _)| *near == index);
			assert!(here.map(|(_, share)| share).sum::<f32>() > 0.999);
		}

		let (shares, _) = suns_around((suns[0] + suns[1]).normalize(), &suns);
		assert!(
			shares.iter().all(|(_, share)| (share - 0.5).abs() < 0.01),
			"{shares:?}"
		);
		assert_eq!(suns_around(Vec3::NEG_X, &suns).1, 1.0);
		assert_eq!(suns_around(Vec3::X, &[]).1, 1.0);

		let mut last = 0.0;

		for step in 0..100 {
			let (shares, rest) = suns_around(toward(0.1, 0.1 + step as f32 * 0.0005), &suns);
			let all = shares.iter().map(|(_, share)| share).sum::<f32>() + rest;
			assert!((all - 1.0).abs() < 1.0e-5);
			assert!(rest >= last && rest - last < 0.05);
			last = rest;
		}

		assert_eq!(last, 1.0);
	}

	/// A sun between two bins lights things from between them.
	#[test]
	fn a_sun_that_moves_is_shared_between_the_lights_around_it() {
		for step in 0..100 {
			let sun = toward(0.15 + step as f32 * 0.007, step as f32 * 0.037);
			let around = lights_around(sun);
			assert!((around.iter().map(|(_, part)| part).sum::<f32>() - 1.0).abs() < 1.0e-5);

			let middle: Vec3 = around
				.iter()
				.map(|(bin, part)| light(*bin, 0.5, 0.5) * *part)
				.sum();
			assert!(middle.normalize().dot(sun) > 0.99, "{middle} for {sun}");
		}
	}
}
