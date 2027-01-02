//! The encoder against decoders that share no code with it, and against KTX-Software.
use super::{BYTES, PIXELS, bc5, bc7, level};
use crate::{
	codec::Encoder,
	kernel::RAMP_WIDTH,
	stone,
	texture::{Level, Map},
};
use anyhow::{Context, Result, anyhow, ensure};
use leptoskit_3d::Ktx2Image;
use std::time::Instant;

/// A byte that stands for a signed number is this many steps from none to one.
const SIGNED: f64 = 127.5;
/// What the channels that stay put hold in a block of two parts.
const STILL: u8 = 30;

/// Red, green and blue as a graphics card reads them, from 0 to 255 and not rounded.
type Seen = Vec<[f64; 3]>;

// Numbers that look random and are the same in every run.
fn noise(seed: &mut u32) -> u32 {
	*seed ^= *seed << 13;
	*seed ^= *seed >> 17;
	*seed ^= *seed << 5;
	*seed
}

/// The colours, and the least that any pixel hides of what is behind it.
fn seen_bc7(bytes: &[u8], [width, height]: [usize; 2]) -> Result<(Seen, u8)> {
	let mut pixels = vec![0; width * height];
	texture2ddecoder::decode_bc7(bytes, width, height, &mut pixels)
		.map_err(|error| anyhow!(error))?;
	let mut alpha = u8::MAX;
	let seen = pixels.into_iter().map(|pixel| {
		let [blue, green, red, hides] = pixel.to_le_bytes();
		alpha = alpha.min(hides);
		[red, green, blue].map(f64::from)
	});
	Ok((seen.collect(), alpha))
}

// Half of a BC5 block, as the format words it. Every decoder at hand rounds to bytes,
// which hides most of what this encoder gains, and a graphics card does not.
fn channel(block: &[u8]) -> [f64; PIXELS] {
	let [first, second] = [f64::from(block[0]), f64::from(block[1])];
	let mut palette = [first, second, 0., 0., 0., 0., 0., 255.];
	let steps: u8 = if first > second { 7 } else { 5 };

	for step in 1..steps {
		let share = f64::from(step) / f64::from(steps);
		palette[usize::from(step) + 1] = first + (second - first) * share;
	}

	if steps == 5 {
		palette[6] = 0.;
	}

	let packed = block[2..8]
		.iter()
		.rev()
		.fold(0_u64, |packed, &byte| packed << 8 | u64::from(byte));
	std::array::from_fn(|at| palette[(packed >> (3 * at) & 7) as usize])
}

// The third number of a direction is not stored. A shader makes it from the other two.
fn seen_bc5(bytes: &[u8], [width, height]: [usize; 2]) -> Seen {
	let blocks: Vec<_> = bytes
		.as_chunks::<BYTES>()
		.0
		.iter()
		.map(|block| [channel(&block[..8]), channel(&block[8..])])
		.collect();
	let at = |x: usize, y: usize| {
		let [red, green] = &blocks[y / 4 * width.div_ceil(4) + x / 4];
		let inside = y % 4 * 4 + x % 4;
		let signed = [red[inside], green[inside]].map(|value| value / SIGNED - 1.);
		let rest = 1. - signed[0] * signed[0] - signed[1] * signed[1];
		[
			red[inside],
			green[inside],
			(rest.max(0.).sqrt() + 1.) * 127.5,
		]
	};
	(0..width * height)
		.map(|i| at(i % width, i / width))
		.collect()
}

fn squared(seen: &Seen, pixels: &[[u8; 4]], channels: usize) -> f64 {
	let miss = |seen: &[f64; 3], pixel: &[u8; 4]| -> f64 {
		let pairs = seen.iter().zip(pixel).take(channels);
		pairs.map(|(a, &b)| (a - f64::from(b)).powi(2)).sum()
	};
	seen.iter().zip(pixels).map(|(a, b)| miss(a, b)).sum()
}

fn decibels(squared: f64, count: usize) -> f64 {
	10. * (255. * 255. / (squared / count as f64)).log10()
}

// The angle between what a card reads and the direction that was meant, as the root of the
// mean of its square, in degrees.
fn degrees(seen: &Seen, pixels: &[[u8; 4]]) -> f64 {
	let unit = |vector: [f64; 3]| {
		let signed = vector.map(|value| value / SIGNED - 1.);
		let length = signed.iter().map(|x| x * x).sum::<f64>().sqrt();
		signed.map(|x| x / length)
	};
	let angle = |seen: &[f64; 3], &[red, green, blue, _]: &[u8; 4]| {
		let meant = unit([red, green, blue].map(f64::from));
		let across: f64 = unit(*seen).iter().zip(meant).map(|(a, b)| a * b).sum();
		across.clamp(-1., 1.).acos().to_degrees().powi(2)
	};
	let total: f64 = seen.iter().zip(pixels).map(|(a, b)| angle(a, b)).sum();
	(total / pixels.len() as f64).sqrt()
}

#[derive(Clone, Copy, Debug)]
struct Quality {
	/// Of the first level, in decibels.
	first: f64,
	/// Of all levels together.
	all: f64,
	/// How far directions are off in the first level. Nothing for a map of anything else.
	degrees: Option<f64>,
	/// The lowest alpha of any pixel, which should be 255.
	alpha: u8,
}

fn quality(map: Map, file: &[u8], levels: &[Level]) -> Result<Quality> {
	let image = Ktx2Image::parse(file)?;
	let (mut total, mut count, mut first, mut off) = (0., 0, 0., None);
	let mut alpha = u8::MAX;
	let channels = if map == Map::Normal { 2 } else { 3 };

	for (index, (stored, level)) in image.levels.iter().zip(levels).enumerate() {
		let seen = if map == Map::Normal {
			seen_bc5(&stored.data, level.size)
		} else {
			let (seen, hides) = seen_bc7(&stored.data, level.size)?;
			alpha = alpha.min(hides);
			seen
		};
		let squared = squared(&seen, &level.pixels, channels);
		let numbers = level.pixels.len() * channels;
		total += squared;
		count += numbers;

		if index == 0 {
			first = decibels(squared, numbers);
			off = (map == Map::Normal).then(|| degrees(&seen, &level.pixels));
		}
	}

	Ok(Quality {
		first,
		all: decibels(total, count),
		degrees: off,
		alpha,
	})
}

fn maps() -> Vec<(Map, Vec<[u8; 3]>, [usize; 2])> {
	let [colour, normal] = stone::maps(crate::DEFAULT_SEED);
	let ramp = (0..RAMP_WIDTH * RAMP_WIDTH)
		.map(|at| [(at % RAMP_WIDTH) as u8; 3])
		.collect();
	let stone = [stone::WIDTH, stone::HEIGHT];
	vec![
		(Map::Colour, colour, stone),
		(Map::Normal, normal, stone),
		(Map::Visibility, ramp, [RAMP_WIDTH; 2]),
	]
}

// One block through the encoder and back, and the largest miss of any channel.
fn worst(pixels: &[[u8; 4]; PIXELS]) -> Result<f64> {
	let (seen, alpha) = seen_bc7(&level(pixels, [4, 4], bc7::encode), [4, 4])?;
	ensure!(alpha == 255, "a pixel that hides something");
	let misses = seen.iter().zip(pixels).flat_map(|(seen, pixel)| {
		let pairs = seen.iter().zip(pixel);
		pairs.map(|(a, &b)| (a - f64::from(b)).abs())
	});
	Ok(misses.fold(0., f64::max))
}

// Most of a painted surface is one colour over a whole block, and there a miss shows as a
// square. Mode 6 alone has no even number, and none of the two has black beside it.
#[test]
fn a_block_of_one_colour_comes_back_as_it_was() -> Result<()> {
	for grey in 0..=u8::MAX {
		assert!(worst(&[[grey, grey, grey, 255]; PIXELS])? < 0.5, "{grey}");
		assert!(
			worst(&[[grey, 255 - grey, 77, 255]; PIXELS])? <= 1.,
			"{grey}"
		);
		let flat = level(&[[grey, 255 - grey, 0, 255]; PIXELS], [4, 4], bc5::encode);
		let back = seen_bc5(&flat, [4, 4]);
		assert!(back.iter().all(|pixel| pixel[0] == f64::from(grey)));
		assert!(back.iter().all(|pixel| pixel[1] == f64::from(255 - grey)));
	}

	Ok(())
}

// A block whose two parts run along different colours is off any one line, so this goes
// through each of the 64 cuts, and a decoder has to find the same pixels in each part.
#[test]
fn a_decoder_cuts_a_block_where_the_encoder_does() -> Result<()> {
	for (cut, second) in bc7::SECOND.iter().enumerate() {
		let pixels = std::array::from_fn(|at| {
			let along = 40 + 12 * at as u8;
			[[along, STILL, STILL, 255], [STILL, 200, along, 255]][usize::from(second >> at & 1)]
		});
		let off = worst(&pixels)?;
		assert!(off <= 16., "{off} in cut {cut}");
	}

	Ok(())
}

// Each row of blocks is its own work, and the order in which threads finish shows nowhere.
#[test]
fn any_number_of_threads_writes_the_same_blocks() -> Result<()> {
	let mut seed = 7;
	let size = [64, 32];
	let pixels: Vec<_> = (0..size[0] * size[1])
		.map(|_| noise(&mut seed).to_le_bytes())
		.collect();
	let with = |threads: usize| -> Result<[Vec<u8>; 2]> {
		let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
		Ok(pool.build()?.install(|| {
			[
				level(&pixels, size, bc5::encode),
				level(&pixels, size, bc7::encode),
			]
		}))
	};
	let alone = with(1)?;

	for threads in [2, 3, 8] {
		assert!(with(threads)? == alone, "{threads} threads");
	}

	assert_eq!(seen_bc7(&alone[1], size)?.1, 255);
	Ok(())
}

// The last levels are smaller than a block, and what a sampler reads of them is there.
#[test]
fn a_level_smaller_than_a_block_keeps_its_pixels() -> Result<()> {
	let pixels = [[200, 30, 90, 255], [20, 180, 10, 255]];

	for (map, encode) in [
		(
			Map::Colour,
			bc7::encode as fn(&super::Colours) -> [u8; BYTES],
		),
		(Map::Normal, bc5::encode),
	] {
		let bytes = level(&pixels, [2, 1], encode);
		assert_eq!(bytes.len(), BYTES);
		let (seen, channels) = if map == Map::Normal {
			(seen_bc5(&bytes, [2, 1]), 2)
		} else {
			(seen_bc7(&bytes, [2, 1])?.0, 3)
		};
		assert!(squared(&seen, &pixels, channels) <= 6., "{seen:?}");
	}

	Ok(())
}

// Direct is what a run uses, so it has to be at least as close to the pixels as what it
// took the place of, on every map and at every size.
#[test]
#[ignore = "requires KTX-Software 4.4.2 on PATH"]
fn files_are_closer_to_their_pixels_than_those_of_ktx_software() -> Result<()> {
	let program = Encoder::find()?.program.context("a program")?;
	let scratch = tempfile::tempdir()?;

	for (map, pixels, size) in maps() {
		let levels = map.levels(&pixels, size);
		let start = Instant::now();
		let direct = map.direct(&pixels, size)?;
		let ours_took = start.elapsed();
		let start = Instant::now();
		let other = map.with_program(&program, scratch.path(), &pixels, size)?;
		let theirs_took = start.elapsed();
		let ours = quality(map, &direct, &levels)?;
		let theirs = quality(map, &other, &levels)?;
		println!("{map:?}\n  direct {ours_took:?} {ours:?}\n  libktx {theirs_took:?} {theirs:?}");
		assert!(ours.first >= theirs.first, "{map:?}");
		assert!(ours.all >= theirs.all, "{map:?}");
		assert!(ours.degrees <= theirs.degrees, "{map:?}");
		assert_eq!(ours.alpha, 255, "{map:?}");
		let file = scratch.path().join(map.name());
		std::fs::write(&file, &direct)?;
		let checked = crate::codec::start(&program)
			.args(["validate", "--warnings-as-errors"])
			.arg(&file)
			.output()?;
		ensure!(
			checked.status.success(),
			"{}",
			String::from_utf8_lossy(&checked.stdout)
		);
	}

	Ok(())
}
