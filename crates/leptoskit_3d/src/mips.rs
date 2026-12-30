//! What a material reads a texture as, and the smaller copies (mips) of it
//! that the GPU reads from further away.
//!
//! A mip texel stands for all the texels it covers, so each kind of texture
//! is averaged as what it means: colour as light, and only where something
//! shows; a normal map as directions, with what the average loses kept as
//! [spread](spread_of); anything else as plain numbers.

use std::borrow::Cow;
use std::sync::LazyLock;

use glam::Vec2;
use glam::Vec4;

use crate::asset::AlphaMode;
use crate::asset::Image;

/// What a material reads a texture as. This decides the texture's format and
/// how its mips are made, whatever the file says about itself. One image
/// used in two ways is two textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TextureUse {
	/// Colour, encoded as sRGB.
	Color(Cover),
	/// A normal map in tangent space. Only x and y are read.
	Normal,
	/// Numbers, one to a channel, such as roughness.
	Data,
}

/// What a colour texture's alpha does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Cover {
	/// Nothing: the material is opaque, or keeps something else there.
	Ignored,
	/// It fades the surface.
	Blend,
	/// It cuts the surface out where it is below this cutoff, as an `f32`'s
	/// bits.
	Mask(u32),
}

impl From<AlphaMode> for Cover {
	fn from(alpha: AlphaMode) -> Self {
		match alpha {
			AlphaMode::Opaque => Self::Ignored,
			AlphaMode::Blend => Self::Blend,
			AlphaMode::Mask(cutoff) => Self::Mask(cutoff.to_bits()),
		}
	}
}

/// One level of a texture, 8 bits a channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Level<'a> {
	pub width: u32,
	pub height: u32,
	pub pixels: Cow<'a, [u8]>,
}

/// An uncompressed image's levels as RGBA, from its own size down.
///
/// A normal map's levels hold x and y in red and green, and their
/// [spread](spread_of) in blue.
pub(crate) fn chain(image: &Image, usage: TextureUse) -> Vec<Level<'_>> {
	let full = Level {
		width: image.width,
		height: image.height,
		pixels: Cow::Borrowed(image.pixels.as_slice()),
	};
	let texels = image.pixels.as_chunks::<4>().0;

	let shows_all = || texels.iter().all(|texel| texel[3] == u8::MAX);

	match usage {
		TextureUse::Color(cover) if cover == Cover::Ignored || shows_all() => {
			opaque_colors(full, texels)
		}
		TextureUse::Color(cover) => covered_colors(full, texels, cover),
		TextureUse::Normal => normals(image.width, image.height, texels),
		TextureUse::Data => numbers(full, texels),
	}
}

/// How much a normal map's texels disagree, as levels of one channel. The
/// first is half the map's size, because at full size nothing is averaged.
pub(crate) fn spread_levels(width: u32, height: u32, texels: &[[u8; 2]]) -> Vec<Level<'static>> {
	halvings(width, height, |index| direction(texels[index]))
		.iter()
		.map(|plane| plane.encoded(|sum| [unorm(spread_of(sum.length()))]))
		.collect()
}

/// The spread of texels that each have one, taken together. The squares of
/// alphas add up.
pub(crate) fn average_spread<'a>(texels: impl ExactSizeIterator<Item = &'a u8>) -> f32 {
	let count = texels.len().max(1) as f32;
	let squares = texels.map(|spread| (f32::from(*spread) / 255.0).powi(2));
	(squares.sum::<f32>() / count).sqrt()
}

/// The levels of a texture of numbers.
fn numbers<'a>(full: Level<'a>, texels: &[[u8; 4]]) -> Vec<Level<'a>> {
	let smaller = halvings(full.width, full.height, |index| {
		Vec4::from(texels[index].map(f32::from)) / 255.0
	});
	let encode = |texel: Vec4| texel.to_array().map(unorm);

	std::iter::once(full)
		.chain(smaller.iter().map(|plane| plane.encoded(encode)))
		.collect()
}

/// A colour texture's levels when all of it shows.
fn opaque_colors<'a>(full: Level<'a>, texels: &[[u8; 4]]) -> Vec<Level<'a>> {
	let smaller = halvings(full.width, full.height, |index| linear(texels[index]));

	std::iter::once(full)
		.chain(smaller.iter().map(|plane| plane.encoded(encode_color)))
		.collect()
}

/// A colour texture's levels when alpha hides some of it.
///
/// What shows weighs the average, so that a leaf's edge stays the leaf's
/// colour. Hidden texels take the colour of what shows nearest to them,
/// because the GPU blends each texel with its neighbours. A cut-out material
/// also keeps its cover: the share of the surface that passes the cutoff.
fn covered_colors<'a>(full: Level<'a>, texels: &[[u8; 4]], cover: Cover) -> Vec<Level<'a>> {
	let mut smaller = halvings(full.width, full.height, |index| {
		let texel = linear(texels[index]);
		(texel.truncate() * texel.w).extend(texel.w)
	});

	for index in (0..smaller.len()).rev() {
		let (finer, coarser) = smaller.split_at_mut(index + 1);
		finer[index].undo_weights(coarser.first());
	}

	let mut pixels = full.pixels;

	if let Some(coarser) = smaller.first()
		&& texels.iter().any(|texel| texel[3] == 0)
	{
		let texels = pixels.to_mut().as_chunks_mut::<4>().0.iter_mut();

		for (index, texel) in texels.enumerate().filter(|(_, texel)| texel[3] == 0) {
			let color = coarser.covering(index, full.width, full.height);
			*texel = encode_color(color.truncate().extend(0.0));
		}
	}

	if let Cover::Mask(cutoff) = cover {
		keep_cover(
			&mut smaller,
			full.width,
			full.height,
			&pixels,
			f32::from_bits(cutoff),
		);
	}

	std::iter::once(Level { pixels, ..full })
		.chain(smaller.iter().map(|plane| plane.encoded(encode_color)))
		.collect()
}

/// A normal map's levels: x, y, and spread.
pub(crate) fn normals(width: u32, height: u32, texels: &[[u8; 4]]) -> Vec<Level<'static>> {
	let smaller = halvings(width, height, |index| {
		direction([texels[index][0], texels[index][1]])
	});
	let full = Level {
		width,
		height,
		pixels: texels
			.iter()
			.flat_map(|texel| [texel[0], texel[1], 0, u8::MAX])
			.collect(),
	};
	let encode = |sum: Vec4| {
		let normal = sum.normalize_or(Vec4::Z);
		let [x, y] = [normal.x, normal.y].map(|value| unorm(value * 0.5 + 0.5));
		[x, y, unorm(spread_of(sum.length())), u8::MAX]
	};

	std::iter::once(full)
		.chain(smaller.iter().map(|plane| plane.encoded(encode)))
		.collect()
}

/// The unit normal a texel of a normal map stands for, with its z rebuilt.
fn direction([x, y]: [u8; 2]) -> Vec4 {
	let slope = Vec2::new(f32::from(x), f32::from(y)) / 255.0 * 2.0 - 1.0;
	let slope = slope.clamp_length_max(1.0);
	let z = (1.0 - slope.length_squared()).max(0.0).sqrt();
	Vec4::new(slope.x, slope.y, z, 0.0)
}

/// How rough a mirror looks when it has bumps too small to see, from how
/// short the average of their unit normals is. It is the alpha of GGX, which
/// is roughness squared: 0 when every normal agrees, and at most 1.
///
/// The normals are taken to be spread as a von Mises-Fisher distribution of
/// the same average, and the highlight to be a spherical Gaussian. The
/// squares of two such alphas add up. The method is from Neubelt and
/// Pettineo, "Crafting a Next-Gen Material Pipeline for The Order: 1886"
/// (2013).
fn spread_of(length: f32) -> f32 {
	let square = length * length;
	let alpha_squared = 2.0 * (1.0 - square) / (length * (3.0 - square)).max(1.0e-6);
	alpha_squared.clamp(0.0, 1.0).sqrt()
}

/// A level while its smaller copies are being made.
struct Plane {
	width: u32,
	height: u32,
	texels: Vec<Vec4>,
}

/// Every level of a texture below its full size, down to one texel, each the
/// average of the one before. `read` gives the full size's texels.
fn halvings(width: u32, height: u32, read: impl Fn(usize) -> Vec4) -> Vec<Plane> {
	let mut planes: Vec<Plane> = Vec::new();

	loop {
		let next = match planes.last() {
			None if width.max(height) > 1 => halve(width, height, &read),
			Some(last) if last.width.max(last.height) > 1 => {
				halve(last.width, last.height, |index| last.texels[index])
			}
			_ => return planes,
		};

		planes.push(next);
	}
}

/// Halves a level. A texel is the average of the area it covers, which on an
/// odd side is a little more than two texels.
fn halve(width: u32, height: u32, read: impl Fn(usize) -> Vec4) -> Plane {
	let columns: Vec<Taps> = Taps::along(width).collect();
	let row = width as usize;
	let mut texels = Vec::with_capacity(columns.len() * (height as usize / 2).max(1));

	for down in Taps::along(height) {
		for across in &columns {
			let covered = down.iter().flat_map(|(y, row_weight)| {
				across
					.iter()
					.map(move |(x, column_weight)| (y * row + x, row_weight * column_weight))
			});
			texels.push(covered.map(|(texel, weight)| read(texel) * weight).sum());
		}
	}

	Plane {
		width: (width / 2).max(1),
		height: (height / 2).max(1),
		texels,
	}
}

/// The texels of a side that one texel of half the side covers, and how much
/// each counts.
#[derive(Clone, Copy)]
struct Taps {
	first: usize,
	weights: [f32; 3],
	count: usize,
}

impl Taps {
	/// One for each texel of the halved side.
	fn along(size: u32) -> impl Iterator<Item = Self> {
		(0..(size / 2).max(1)).map(move |index| Self::of(index, size))
	}

	/// What texel `index` covers of a side of `size` texels.
	fn of(index: u32, size: u32) -> Self {
		let first = (index * 2) as usize;

		if size == 1 {
			return Self {
				first,
				weights: [1.0, 0.0, 0.0],
				count: 1,
			};
		}

		if size.is_multiple_of(2) {
			return Self {
				first,
				weights: [0.5, 0.5, 0.0],
				count: 2,
			};
		}

		let half = size / 2;
		let share = |texels: u32| texels as f32 / size as f32;

		Self {
			first,
			weights: [share(half - index), share(half), share(index + 1)],
			count: 3,
		}
	}

	fn iter(&self) -> impl Iterator<Item = (usize, f32)> {
		(self.first..).zip(self.weights[..self.count].iter().copied())
	}
}

impl Plane {
	fn encoded<const CHANNELS: usize>(
		&self,
		encode: impl Fn(Vec4) -> [u8; CHANNELS],
	) -> Level<'static> {
		Level {
			width: self.width,
			height: self.height,
			pixels: self
				.texels
				.iter()
				.flat_map(|texel| encode(*texel))
				.collect(),
		}
	}

	/// The texel over texel `index` of a finer level.
	fn covering(&self, index: usize, width: u32, height: u32) -> Vec4 {
		let index = index as u32;
		let x = (index % width / 2).min(self.width - 1);
		let y = (index / width / 2).min(self.height - 1);
		debug_assert!(index / width < height);
		self.texels[(y * self.width + x) as usize]
	}

	/// Turns colours weighed by their alpha back into colours. A texel where
	/// nothing shows takes the next smaller level's.
	fn undo_weights(&mut self, coarser: Option<&Self>) {
		let (width, height) = (self.width, self.height);

		for (index, texel) in self.texels.iter_mut().enumerate() {
			let color = match coarser {
				_ if texel.w > 0.0 => texel.truncate() / texel.w,
				Some(coarser) => coarser.covering(index, width, height).truncate(),
				None => continue,
			};
			*texel = color.extend(texel.w);
		}
	}

	/// Scales alpha so that `target` of [`COVER_POINTS`] pass `cutoff`, and
	/// returns how many do, which is as near as any scale comes.
	fn scale_cover(&mut self, target: u32, cutoff: f32) -> u32 {
		let scaled = |alpha: f32, scale: f32| f32::from(unorm(alpha * scale)) / 255.0;
		let passing = |scale: f32| {
			let alpha = |texel: usize| scaled(self.texels[texel].w, scale);
			cover(self.width, self.height, alpha, cutoff)
		};
		let (mut low, mut high) = (0.0_f32, MOST_SCALE);

		for _ in 0..SCALE_STEPS {
			let middle = low.midpoint(high);
			let end = if passing(middle) < target {
				&mut low
			} else {
				&mut high
			};
			*end = middle;
		}

		let nearest = [low, high]
			.into_iter()
			.min_by_key(|scale| passing(*scale).abs_diff(target))
			.unwrap_or(1.0);
		let reached = passing(nearest);

		for texel in &mut self.texels {
			texel.w = scaled(texel.w, nearest);
		}

		reached
	}
}

/// The most that keeping a level's cover scales its alpha by.
const MOST_SCALE: f32 = 16.0;

/// How often the search for that scale halves what is left of its range. The
/// last step is finer than 8 bits of alpha can show.
const SCALE_STEPS: u32 = 14;

/// How many points of a texture its cover is measured at.
const COVER_POINTS: u32 = 16_384;

/// How far from the full size's cover a level may be: one part in this many.
const COVER_TOLERANCE: u32 = 10;

/// The difference in points that says nothing, when hardly any texel shows.
const COVER_NOISE: u32 = 8;

/// Scales each level's alpha so that as much of it passes `cutoff` as of the
/// full size. Averaging alone pulls alpha towards the middle, so thin things
/// vanish and full ones close up.
///
/// Levels too small or too even for any scale to do that are dropped, with
/// all that are smaller: from far away the GPU then reads single texels of
/// the last good level, which show and hide in the right proportion.
///
/// The idea is Ignacio Castaño's, "Computing Alpha Mipmaps" (2010).
fn keep_cover(smaller: &mut Vec<Plane>, width: u32, height: u32, pixels: &[u8], cutoff: f32) {
	let full = cover(
		width,
		height,
		|texel| f32::from(pixels[texel * 4 + 3]) / 255.0,
		cutoff,
	);
	let furthest = (full / COVER_TOLERANCE).max(COVER_NOISE);
	let failed = smaller
		.iter_mut()
		.position(|plane| plane.scale_cover(full, cutoff).abs_diff(full) > furthest);

	if let Some(failed) = failed {
		smaller.truncate(failed);
	}
}

/// How many of [`COVER_POINTS`] points spread over a level pass `cutoff`,
/// with alpha blended between texels as the GPU blends it.
fn cover(width: u32, height: u32, alpha: impl Fn(usize) -> f32, cutoff: f32) -> u32 {
	/// Each step of the R2 sequence, which fills a square evenly.
	const STEP: [f64; 2] = [0.754_877_666_246_692_7, 0.569_840_290_998_053_2];

	let texel = |x: i64, y: i64| {
		let x = x.clamp(0, i64::from(width) - 1) as usize;
		let y = y.clamp(0, i64::from(height) - 1) as usize;
		alpha(y * width as usize + x)
	};
	let passes = |index: &u32| {
		let [across, down] = STEP.map(|step| (0.5 + f64::from(*index) * step).fract());
		let (x, y) = (
			across * f64::from(width) - 0.5,
			down * f64::from(height) - 0.5,
		);
		let (left, top) = (x.floor(), y.floor());
		let (right_share, bottom_share) = ((x - left) as f32, (y - top) as f32);
		let (left, top) = (left as i64, top as i64);
		let row = |y| texel(left, y) * (1.0 - right_share) + texel(left + 1, y) * right_share;

		row(top) * (1.0 - bottom_share) + row(top + 1) * bottom_share >= cutoff
	};

	(0..COVER_POINTS).filter(passes).count() as u32
}

/// The light each 8-bit sRGB value stands for.
static LINEAR: LazyLock<[f32; 256]> =
	LazyLock::new(|| std::array::from_fn(|value| srgb_to_linear(value as f32 / 255.0)));

/// For each 8-bit sRGB value but the last, the light halfway to the next.
static HALFWAY: LazyLock<[f32; 255]> =
	LazyLock::new(|| std::array::from_fn(|value| srgb_to_linear((value as f32 + 0.5) / 255.0)));

/// How many even steps of light [`ENCODED`] has after black.
const LIGHT_STEPS: u16 = 4095;

/// The 8-bit sRGB value at or below each step of light.
static ENCODED: LazyLock<Vec<u8>> = LazyLock::new(|| {
	(0..=LIGHT_STEPS)
		.map(|step| {
			let light = f32::from(step) / f32::from(LIGHT_STEPS);
			HALFWAY.partition_point(|halfway| *halfway <= light) as u8
		})
		.collect()
});

/// The light an sRGB value stands for: a straight line near black, and a
/// power above it.
fn srgb_to_linear(value: f32) -> f32 {
	const LINE_END: f32 = 0.040_45;
	const LINE_SLOPE: f32 = 12.92;
	const OFFSET: f32 = 0.055;
	const POWER: f32 = 2.4;

	if value <= LINE_END {
		value / LINE_SLOPE
	} else {
		((value + OFFSET) / (1.0 + OFFSET)).powf(POWER)
	}
}

/// An sRGB texel as linear light, and its alpha.
pub(crate) fn linear([red, green, blue, alpha]: [u8; 4]) -> Vec4 {
	let light = [red, green, blue].map(|value| LINEAR[usize::from(value)]);
	Vec4::new(light[0], light[1], light[2], f32::from(alpha) / 255.0)
}

fn encode_color(texel: Vec4) -> [u8; 4] {
	let [red, green, blue, alpha] = texel.to_array();
	[
		encode_srgb(red),
		encode_srgb(green),
		encode_srgb(blue),
		unorm(alpha),
	]
}

/// Linear light as the nearest 8-bit sRGB value.
fn encode_srgb(light: f32) -> u8 {
	let light = light.clamp(0.0, 1.0);
	let mut value = ENCODED[(light * f32::from(LIGHT_STEPS)) as usize];

	// The table is at most a few values low, in the darkest colours.
	while value < u8::MAX && HALFWAY[usize::from(value)] <= light {
		value += 1;
	}

	value
}

/// A number from 0 to 1 as the nearest of 256 steps.
fn unorm(value: f32) -> u8 {
	(value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests;
