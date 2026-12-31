//! Holds the passes against the formula they stand for, worked out plainly for
//! every pixel of a small picture.

use half::f16;

use super::*;
use crate::dice::Dice;
use crate::graph::RenderGraph;
use crate::graph::TransientTexturePool;
use crate::local_exposure::LiftCurve;
use crate::post::HdrPostProcessor;
use crate::protocol::PostProcessConfig;
use crate::protocol::ToneMapper;
use crate::renderer::Renderer;

/// How much of a brightness red, green and blue are.
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// What counts as black, so that it has a logarithm.
const DARKEST: f32 = 1.0e-6;
const MIDDLE_GREY: f32 = 0.18;

/// A picture in linear light, row by row.
struct Light {
	size: [u32; 2],
	pixels: Vec<[f32; 3]>,
}

impl Light {
	fn new(size: [u32; 2], mut at: impl FnMut(f32, f32) -> [f32; 3]) -> Self {
		let [width, height] = size;
		let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
		// Counted in heights, so that every size shows the same.
		let scale = 1.0 / height as f32;

		Self {
			size,
			pixels: places
				.map(|(x, y)| at((x as f32 + 0.5) * scale, (y as f32 + 0.5) * scale))
				.collect(),
		}
	}

	/// The same, each pixel brighter by as many stops as `gains` has for it.
	fn exposed(&self, gains: &[f32]) -> Self {
		let pixels = self.pixels.iter().zip(gains);

		Self {
			size: self.size,
			pixels: pixels
				.map(|(pixel, gain)| pixel.map(|channel| channel * gain.exp2()))
				.collect(),
		}
	}
}

/// The means of a line over `reach` values on each side, as if it were mirrored at its
/// ends.
fn means(line: impl ExactSizeIterator<Item = f64>, reach: usize) -> Vec<f64> {
	let line: Vec<f64> = line.collect();
	let mirrored = line.iter().chain(line.iter().rev()).cycle();
	let count = 2 * reach + 1;
	let turn = 2 * line.len();
	// Starts `reach` before the line does.
	let from = mirrored.skip(turn - reach % turn);
	let mut sums = vec![0.0];

	for value in from.take(line.len() + count) {
		sums.push(sums[sums.len() - 1] + value);
	}

	(0..line.len())
		.map(|place| (sums[place + count] - sums[place]) / count as f64)
		.collect()
}

/// The means over a box of `reach` pixels on each side.
fn boxed(values: &[f64], width: usize, reach: usize) -> Vec<f64> {
	let mut across = Vec::with_capacity(values.len());

	for row in values.chunks(width) {
		across.extend(means(row.iter().copied(), reach));
	}

	let mut both = vec![0.0; values.len()];

	for x in 0..width {
		let column = across[x..].iter().step_by(width).copied();

		for (y, mean) in means(column, reach).into_iter().enumerate() {
			both[y * width + x] = mean;
		}
	}

	both
}

/// The formula: how many stops `settings` changes each pixel of `light` by.
fn gains(light: &Light, settings: &LocalExposure) -> Vec<f32> {
	let own: Vec<f64> = light
		.pixels
		.iter()
		.map(|pixel| {
			let parts = pixel
				.iter()
				.zip(LUMINANCE)
				.map(|(part, share)| part * share);
			f64::from(parts.sum::<f32>().max(DARKEST) / MIDDLE_GREY).log2()
		})
		.collect();
	let reach = (settings.radius * light.size[0] as f32).round() as usize;
	let mean = |values: &[f64]| boxed(values, light.size[0] as usize, reach);
	let around = mean(&own);
	let squares = mean(&own.iter().map(|own| own * own).collect::<Vec<_>>());
	let edge = f64::from(settings.edge).powi(2);
	let follows: Vec<f64> = around
		.iter()
		.zip(&squares)
		.map(|(around, square)| {
			let varies = (square - around * around).max(0.0);
			varies / (varies + edge)
		})
		.collect();
	let rests: Vec<f64> = around
		.iter()
		.zip(&follows)
		.map(|(around, follows)| (1.0 - follows) * around)
		.collect();
	let points = settings.lift.points();

	own.iter()
		.zip(mean(&follows).iter().zip(mean(&rests)))
		.map(|(own, (follows, rest))| {
			let around = follows * own + rest;
			let detail = f64::from(settings.detail) * (own - around);
			let gain = lift(points, around) + detail * fade(points, around);
			gain.clamp(settings.limits[0].into(), settings.limits[1].into()) as f32
		})
		.collect()
}

fn lift(points: &[[f32; 2]], around: f64) -> f64 {
	let points = points.iter().map(|point| point.map(f64::from));
	let mut last: Option<[f64; 2]> = None;

	for [stop, lift] in points {
		if around < stop {
			return last.map_or(lift, |[start, low]| {
				low + (lift - low) * (around - start) / (stop - start)
			});
		}

		last = Some([stop, lift]);
	}

	last.map_or(0.0, |[_, lift]| lift)
}

fn fade(points: &[[f32; 2]], around: f64) -> f64 {
	match points {
		[.., [start, _], [end, _]] => {
			((f64::from(*end) - around) / f64::from(end - start)).clamp(0.0, 1.0)
		}
		_ => 1.0,
	}
}

fn gpu() -> Option<Gpu> {
	match Gpu::headless() {
		Ok(gpu) => HdrPostProcessor::new(&gpu).is_some().then_some(gpu),
		Err(error) if error.is_unavailable() => None,
		Err(error) => panic!("{error}"),
	}
}

/// `light` as the last pass shows it, in bytes.
fn shown(gpu: &Gpu, light: &Light, local_exposure: Option<LocalExposure>) -> Vec<[u8; 4]> {
	let mut post = HdrPostProcessor::new(gpu).unwrap();
	let shown = drawn(gpu, &mut post, light, local_exposure, 1.0);
	assert_eq!(post.local_exposure.is_some(), local_exposure.is_some());
	shown
}

fn drawn(
	gpu: &Gpu,
	post: &mut HdrPostProcessor,
	light: &Light,
	local_exposure: Option<LocalExposure>,
	exposure: f32,
) -> Vec<[u8; 4]> {
	let [width, height] = light.size;
	let texture = |format, usage| {
		gpu.device().create_texture(&wgpu::TextureDescriptor {
			label: None,
			size: wgpu::Extent3d {
				width,
				height,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format,
			usage,
			view_formats: &[],
		})
	};
	let scene = texture(
		wgpu::TextureFormat::Rgba16Float,
		wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
	);
	let texels: Vec<[f16; 4]> = light
		.pixels
		.iter()
		.map(|&[red, green, blue]| [red, green, blue, 1.0].map(f16::from_f32))
		.collect();
	let bytes: Vec<u8> = texels
		.iter()
		.flatten()
		.flat_map(|half| half.to_le_bytes())
		.collect();
	gpu.queue().write_texture(
		scene.as_image_copy(),
		&bytes,
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(width * size_of::<[f16; 4]>() as u32),
			rows_per_image: None,
		},
		scene.size(),
	);

	let target = texture(
		wgpu::TextureFormat::Rgba8Unorm,
		wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
	);
	let config = PostProcessConfig {
		tonemap: ToneMapper::AgXMediumHighContrast,
		local_exposure,
		..PostProcessConfig::default()
	};
	let view = wgpu::TextureViewDescriptor::default();
	let mut encoder = gpu
		.device()
		.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	post.execute(
		gpu,
		&mut encoder,
		&TransientTexturePool::new(),
		&RenderGraph::new().compile().unwrap(),
		&[],
		&scene.create_view(&view),
		&[],
		light.size,
		&target.create_view(&view),
		target.format(),
		exposure,
		0.0,
		&config,
		false,
		None,
	);
	gpu.queue().submit([encoder.finish()]);
	let bytes = Renderer::new(gpu).read_back(&target).unwrap();
	bytes.as_chunks::<4>().0.to_vec()
}

/// A dark roof with straw in it in front of a sky with the sun, leaves that the sky
/// shows through, and ground that lies half in the shade.
fn creek(size: [u32; 2]) -> Light {
	let mut dice = Dice::new(7);
	let mut share = move || dice.roll(100) as f32 / 100.0;

	Light::new(size, |x, y| {
		let grain = 0.7 + 0.6 * share();
		let sun = (x - 1.2).hypot(y - 0.3);
		let sky = [3.0, 2.4, 1.8]
			.map(|channel| channel / (0.3 + sun) + if sun < 0.02 { 900.0 } else { 0.0 });

		if y > 0.7 {
			let light = if x + 0.3 * y < 0.8 { 0.05 } else { 0.4 };
			[1.0, 0.7, 0.5].map(|channel| channel * light * grain)
		} else if y + 0.2 < 0.6 * x && x < 1.0 {
			[0.03, 0.02, 0.012].map(|channel| channel * grain)
		} else if x > 1.4 && share() < 0.6 {
			[0.04, 0.07, 0.02].map(|channel| channel * grain)
		} else {
			sky
		}
	})
}

/// The furthest that any channel is from the same one in the other picture.
fn furthest(a: &[[u8; 4]], b: &[[u8; 4]]) -> u8 {
	let pairs = a.iter().flatten().zip(b.iter().flatten());
	pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

/// How far the passes are from the formula with `settings`.
fn off_by(gpu: &Gpu, light: &Light, settings: LocalExposure) -> u8 {
	let expected = shown(gpu, &light.exposed(&gains(light, &settings)), None);
	furthest(&shown(gpu, light, Some(settings)), &expected)
}

#[test]
fn it_is_what_the_formula_says() {
	let Some(gpu) = gpu() else { return };

	for size in [[160, 90], [501, 283], [90, 160], [1280, 720], [1, 1]] {
		let off = off_by(&gpu, &creek(size), LocalExposure::natural());
		assert!(off <= 2, "{off} at {size:?}");
	}
}

#[test]
fn every_setting_does_what_the_formula_says() {
	let Some(gpu) = gpu() else { return };
	let light = creek([480, 270]);
	let natural = LocalExposure::natural();
	let curve = |points: &[[f32; 2]]| LocalExposure {
		lift: LiftCurve::new(points),
		..natural
	};
	let long: Vec<[f32; 2]> = (0..8)
		.map(|i| [i as f32 - 4.0, (i % 3) as f32 * 0.4])
		.collect();

	for (name, settings) in [
		("no points", curve(&[])),
		("one point", curve(&[[0.0, 0.5]])),
		("a step", curve(&[[-9.0, 0.5], [-9.0, 0.2]])),
		("all points", curve(&long)),
		(
			"small",
			LocalExposure {
				radius: 0.01,
				..natural
			},
		),
		(
			"large",
			LocalExposure {
				radius: 0.5,
				..natural
			},
		),
		(
			"detail",
			LocalExposure {
				detail: 0.6,
				..natural
			},
		),
		(
			"no detail",
			LocalExposure {
				detail: 0.0,
				..natural
			},
		),
		(
			"soft edges",
			LocalExposure {
				edge: 6.0,
				..natural
			},
		),
		(
			"tight limits",
			LocalExposure {
				limits: [-0.05, 0.4],
				..natural
			},
		),
	] {
		let off = off_by(&gpu, &light, settings);
		assert!(off <= 2, "{off} with {name}");
	}
}

#[test]
fn the_sky_beside_a_roof_is_as_bright_as_the_rest_of_it() {
	let Some(gpu) = gpu() else { return };
	let light = Light::new(
		[640, 360],
		|x, y| if x < 0.8 { [0.03; 3] } else { [1.4 + y; 3] },
	);
	let natural = Some(LocalExposure::natural());
	let [plain, lifted] = [None, natural].map(|settings| shown(&gpu, &light, settings));

	for (plain, lifted) in plain.chunks(640).zip(lifted.chunks(640)) {
		let sky = &lifted[288..];
		let [least, most] = [sky.iter().min(), sky.iter().max()].map(|pixel| pixel.unwrap()[0]);
		assert!(most - least <= 2, "the sky goes from {least} to {most}");

		// The roof's own light: twice as much in its middle, and some at its edge.
		assert!(lifted[0][0] >= 2 * plain[0][0]);
		assert!(lifted[287][0] > plain[287][0]);
	}
}

#[test]
fn nothing_pumps_as_the_camera_turns() {
	let Some(gpu) = gpu() else { return };
	let mut post = HdrPostProcessor::new(&gpu).unwrap();
	let wide = creek([960, 180]);
	const WIDTH: usize = 320;
	// Parts of the picture at its sides see surroundings come and go at once.
	const SIDE: usize = 16;
	const STEP: usize = 4;
	let mut last: Option<Vec<[u8; 4]>> = None;

	// From leaves and shade past the roof and the sun.
	for from in (0..WIDTH).step_by(STEP) {
		let rows = wide.pixels.chunks(wide.size[0] as usize);
		let light = Light {
			size: [WIDTH as u32, 180],
			pixels: rows.flat_map(|row| row[from..][..WIDTH].to_vec()).collect(),
		};
		let next = drawn(&gpu, &mut post, &light, Some(LocalExposure::natural()), 1.0);

		for (last, next) in last
			.iter()
			.flat_map(|last| last.chunks(WIDTH))
			.zip(next.chunks(WIDTH))
		{
			let off = furthest(
				&last[SIDE + STEP..WIDTH - SIDE],
				&next[SIDE..WIDTH - SIDE - STEP],
			);
			assert!(off <= 4, "something changed by {off} at {from}");
		}

		last = Some(next);
	}
}

#[test]
fn it_goes_by_what_the_camera_exposes() {
	let Some(gpu) = gpu() else { return };
	let mut post = HdrPostProcessor::new(&gpu).unwrap();
	let light = creek([160, 90]);
	let brighter = light.exposed(&vec![2.0; light.pixels.len()]);
	let natural = Some(LocalExposure::natural());
	let expected = drawn(&gpu, &mut post, &brighter, natural, 1.0);
	let exposed = drawn(&gpu, &mut post, &light, natural, 4.0);
	assert!(furthest(&exposed, &expected) <= 1);

	// A picture of another size, and then none of it.
	let small = creek([80, 45]);
	assert_eq!(
		drawn(&gpu, &mut post, &small, natural, 1.0),
		shown(&gpu, &small, natural)
	);
	let plain = drawn(&gpu, &mut post, &small, None, 1.0);
	assert_eq!(plain, shown(&gpu, &small, None));
	assert!(post.local_exposure.is_none());
}
