use super::*;

fn image(width: u32, height: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> Image {
	let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
	let pixels = pixels.flat_map(|(x, y)| texel(x, y)).collect();
	Image::from_pixels(width, height, pixels)
}

fn texels<'a>(level: &'a Level<'_>) -> &'a [[u8; 4]] {
	level.pixels.as_chunks::<4>().0
}

#[test]
fn levels_halve_down_to_one_texel() {
	let image = image(5, 2, |x, y| [(x * 40) as u8, (y * 40) as u8, 0, 255]);

	for usage in [
		TextureUse::Color(Cover::Blend),
		TextureUse::Normal,
		TextureUse::Data,
	] {
		let sizes: Vec<_> = chain(&image, usage)
			.iter()
			.map(|level| (level.width, level.height, level.pixels.len()))
			.collect();
		assert_eq!(sizes, [(5, 2, 40), (2, 1, 8), (1, 1, 4)], "{usage:?}");
	}
}

/// Half of the light of white is sRGB 188. Averaging the encoded values
/// instead gives 128, a fifth of the light.
#[test]
fn a_checker_averages_as_light_when_it_is_colour() {
	let checker = image(8, 8, |x, y| {
		if (x + y) % 2 == 0 {
			[255; 4]
		} else {
			[0, 0, 0, 255]
		}
	});

	for level in &chain(&checker, TextureUse::Color(Cover::Ignored))[1..] {
		assert!(
			texels(level)
				.iter()
				.all(|texel| *texel == [188, 188, 188, 255])
		);
	}

	for level in &chain(&checker, TextureUse::Data)[1..] {
		assert!(
			texels(level)
				.iter()
				.all(|texel| *texel == [128, 128, 128, 255])
		);
	}
}

#[test]
fn an_odd_side_keeps_its_average() {
	let wide = image(7, 5, |x, y| [(x * 36) as u8, (y * 60) as u8, 0, 255]);
	let levels = chain(&wide, TextureUse::Data);
	let [red, green, ..] = texels(levels.last().unwrap())[0];
	let expected = [3 * 36, 2 * 60];
	assert!(
		red.abs_diff(expected[0]) <= 1 && green.abs_diff(expected[1]) <= 1,
		"{red}, {green}"
	);
}

#[test]
fn what_is_hidden_does_not_colour_what_shows() {
	const LEAF: [u8; 4] = [60, 140, 30, 255];
	let leaf = image(32, 32, |x, _| if x % 5 < 2 { LEAF } else { [0; 4] });

	for cover in [Cover::Blend, Cover::Mask(0.5_f32.to_bits())] {
		for level in &chain(&leaf, TextureUse::Color(cover)) {
			for texel in texels(level) {
				let same = texel
					.iter()
					.zip(LEAF)
					.take(3)
					.all(|(a, b)| a.abs_diff(b) <= 1);
				assert!(same, "{texel:?} in level {}", level.width);
			}
		}
	}

	// An opaque material may keep something else in its alpha, such as height.
	let levels = chain(&leaf, TextureUse::Color(Cover::Ignored));
	assert_eq!(texels(&levels[0])[2], [0; 4]);
	assert!(texels(levels.last().unwrap())[0][1] < 110);
}

/// How much of a level passes `cutoff`, sampled more finely than
/// [`keep_cover`] does.
fn share(level: &Level<'_>, cutoff: f32) -> f32 {
	const FINE: u32 = 700;
	let alpha = |x: i32, y: i32| {
		let x = x.clamp(0, level.width as i32 - 1) as usize;
		let y = y.clamp(0, level.height as i32 - 1) as usize;
		f32::from(texels(level)[y * level.width as usize + x][3]) / 255.0
	};
	let mut passed = 0;

	for index in 0..FINE * FINE {
		let place = |step: u32, size: u32| (step as f32 + 0.5) / FINE as f32 * size as f32 - 0.5;
		let (x, y) = (
			place(index % FINE, level.width),
			place(index / FINE, level.height),
		);

		let (left, top) = (x.floor(), y.floor());
		let row = |y: i32| {
			let left_alpha = alpha(left as i32, y);
			left_alpha + (alpha(left as i32 + 1, y) - left_alpha) * (x - left)
		};
		let above = row(top as i32);
		let value = above + (row(top as i32 + 1) - above) * (y - top);
		passed += u32::from(value >= cutoff);
	}

	passed as f32 / (FINE * FINE) as f32
}

#[test]
fn a_cut_out_leaf_keeps_its_cover_in_every_level() {
	const SIDE: u32 = 256;
	const LEAFLET: u32 = SIDE / 8;
	const FROND: u32 = SIDE / 4;
	const MOST_LOST: f32 = 0.06;

	// Leaflets of many widths, because averaging closes the gaps at a low
	// cutoff and loses the leaflets at a high one.
	let fern = image(SIDE, SIDE, |x, y| {
		let leaflet = (x + y / 3) % LEAFLET < 2 + y / 16 && y % FROND > FROND / 10;
		if leaflet { [50, 120, 40, 255] } else { [0; 4] }
	});

	for cutoff in [0.2_f32, 0.5, 0.8] {
		let levels = chain(&fern, TextureUse::Color(Cover::Mask(cutoff.to_bits())));
		let full = share(&levels[0], cutoff);
		assert!(
			levels.len() >= 5,
			"{} levels at cutoff {cutoff}",
			levels.len()
		);

		for level in &levels[1..] {
			let kept = share(level, cutoff);
			assert!(
				(kept / full - 1.0).abs() < MOST_LOST,
				"{kept} of {full} at {} texels and cutoff {cutoff}",
				level.width
			);
		}
	}
}

/// Every texel of the small levels is the same half-seen grey, so no cutoff
/// tells them apart: they would be all leaf or none.
#[test]
fn levels_that_cannot_keep_their_cover_are_dropped() {
	const SIDE: u32 = 64;
	const HOLE: u32 = 4;

	let sieve = image(SIDE, SIDE, |x, y| {
		if x % (2 * HOLE) < HOLE && y % (2 * HOLE) < HOLE {
			[255; 4]
		} else {
			[0; 4]
		}
	});
	let levels = chain(&sieve, TextureUse::Color(Cover::Mask(0.5_f32.to_bits())));
	assert_eq!(levels.last().unwrap().width, SIDE / 2);

	let full = share(&levels[0], 0.5);
	assert!((share(&levels[1], 0.5) / full - 1.0).abs() < 0.1);

	let solid = image(SIDE, SIDE, |_, _| [255; 4]);
	let levels = chain(&solid, TextureUse::Color(Cover::Mask(0.5_f32.to_bits())));
	assert_eq!(levels.last().unwrap().width, 1);
}

/// A tangent-space normal that leans by `slope`, as a texel.
fn leaning(slope: [f32; 2]) -> [u8; 4] {
	let normal = glam::Vec3::new(-slope[0], -slope[1], 1.0).normalize() * 0.5 + 0.5;
	let [x, y, z] = normal.to_array().map(unorm);
	[x, y, z, 255]
}

#[test]
fn normals_that_agree_have_no_spread() {
	let tilted = image(16, 16, |_, _| leaning([0.4, -0.2]));
	let levels = chain(&tilted, TextureUse::Normal);
	let [x, y, ..] = leaning([0.4, -0.2]);

	for level in &levels {
		for texel in texels(level) {
			assert_eq!(
				[texel[0].abs_diff(x), texel[1].abs_diff(y), texel[2]],
				[0; 3]
			);
		}
	}
}

/// For small bumps, GGX's alpha squared is the mean square of the slopes.
#[test]
fn bumps_too_small_to_see_become_spread() {
	const LEVEL: u8 = 128;
	const SIDE: u32 = 64;

	for slope in [0.05_f32, 0.15, 0.3] {
		let ridges = image(SIDE, SIDE, |x, _| {
			leaning([if x % 2 == 0 { slope } else { -slope }, 0.0])
		});
		let levels = chain(&ridges, TextureUse::Normal);
		assert!(texels(&levels[0]).iter().all(|texel| texel[2] == 0));

		for level in &levels[1..] {
			for texel in texels(level) {
				assert!(
					texel[0].abs_diff(LEVEL) <= 1 && texel[1].abs_diff(LEVEL) <= 1,
					"{texel:?}"
				);

				let spread = f32::from(texel[2]) / 255.0;
				assert!((spread - slope).abs() < 0.1 * slope, "{spread} for {slope}");
			}
		}
	}
}

#[test]
fn a_two_channel_map_has_the_same_spread_beside_it() {
	const SIDE: u32 = 32;
	const HEIGHT: f32 = 0.4;

	let bumps = image(SIDE, SIDE, |x, y| {
		let wave = |value: u32| (value as f32).sin() * HEIGHT;
		leaning([wave(x), wave(y * 2)])
	});
	let texels_of_both = bumps.pixels.as_chunks::<4>().0;
	let pairs: Vec<[u8; 2]> = texels_of_both
		.iter()
		.map(|texel| [texel[0], texel[1]])
		.collect();
	let whole = chain(&bumps, TextureUse::Normal);
	let beside = spread_levels(SIDE, SIDE, &pairs);
	assert_eq!(beside.len() + 1, whole.len());

	for (beside, whole) in beside.iter().zip(&whole[1..]) {
		assert_eq!((beside.width, beside.height), (whole.width, whole.height));
		let blue: Vec<u8> = texels(whole).iter().map(|texel| texel[2]).collect();
		assert_eq!(*beside.pixels, blue);
	}
}

#[test]
fn light_encodes_to_the_nearest_value() {
	const STEPS: u32 = 100_000;

	for value in 0..=u8::MAX {
		assert_eq!(encode_srgb(LINEAR[usize::from(value)]), value);
	}

	for step in 0..=STEPS {
		let light = step as f32 / STEPS as f32;
		// The standard's own way round, which nothing else here uses.
		let encoded = if light <= 0.003_130_8 {
			light * 12.92
		} else {
			1.055 * light.powf(1.0 / 2.4) - 0.055
		};
		let error = (f32::from(encode_srgb(light)) - encoded * 255.0).abs();
		assert!(error < 0.501, "{light}");
	}
}
