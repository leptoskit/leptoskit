//! Checks `ToneMapper::AgXMediumHighContrast` against what Blender makes of
//! the same light, without Blender. Machines with no GPU adapter skip the
//! tests that draw.
//!
//! [`BLENDER`] was measured in Blender 5.1.1. Each colour is one pixel of a
//! float image in `Linear Rec.709`, saved with `Image.save_render` as a 16-bit
//! TIFF: display `sRGB`, view `AgX`, look `AgX - Medium High Contrast`,
//! exposure 0, gamma 1, and `dither_intensity` 0. The file is read back as
//! `Non-Color` and multiplied by 255. To add a colour, measure it that way;
//! never take it from the shader.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;

use leptoskit_3d::glam::Mat3;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::fixture;

const SIZE: u32 = 16;

/// How far each channel of a row may be from Blender's, in 255ths. The shader
/// is within 0.2 for greys, 2 for sunset, clay, skin, and leaf, and 4.6 for the
/// darkest channel of the deep leaf green and the deep red. The rest is
/// rounding to 8 bits.
const GREY: f32 = 1.5;
const NATURAL: f32 = 2.5;
const DEEP: f32 = 6.0;
/// The purest colours, where the formula is furthest from Blender. These rows
/// record the gap, so that it cannot grow unseen.
const PURE: f32 = 38.0;

struct Sample {
	name: &'static str,
	tolerance: f32,
	/// Scene light in linear Rec. 709.
	light: [f32; 3],
	/// Blender's display sRGB values on a 0 to 255 scale.
	blender: [f32; 3],
}

const BLENDER: [Sample; 32] = [
	Sample {
		name: "grey -10 stops",
		tolerance: GREY,
		light: [0.000_175_781, 0.000_175_781, 0.000_175_781],
		blender: [0.0, 0.0, 0.0],
	},
	Sample {
		name: "grey -6 stops",
		tolerance: GREY,
		light: [0.002_812_5, 0.002_812_5, 0.002_812_5],
		blender: [1.2, 1.2, 1.2],
	},
	Sample {
		name: "grey -4 stops",
		tolerance: GREY,
		light: [0.01125, 0.01125, 0.01125],
		blender: [12.1, 12.1, 12.1],
	},
	Sample {
		name: "grey -2 stops",
		tolerance: GREY,
		light: [0.045, 0.045, 0.045],
		blender: [45.5, 45.5, 45.5],
	},
	Sample {
		name: "grey -1 stops",
		tolerance: GREY,
		light: [0.09, 0.09, 0.09],
		blender: [75.6, 75.6, 75.6],
	},
	Sample {
		name: "grey +0 stops",
		tolerance: GREY,
		light: [0.18, 0.18, 0.18],
		blender: [117.6, 117.6, 117.6],
	},
	Sample {
		name: "grey +1 stops",
		tolerance: GREY,
		light: [0.36, 0.36, 0.36],
		blender: [161.1, 161.1, 161.1],
	},
	Sample {
		name: "grey +2 stops",
		tolerance: GREY,
		light: [0.72, 0.72, 0.72],
		blender: [194.8, 194.8, 194.8],
	},
	Sample {
		name: "grey +3 stops",
		tolerance: GREY,
		light: [1.44, 1.44, 1.44],
		blender: [219.4, 219.4, 219.4],
	},
	Sample {
		name: "grey +4 stops",
		tolerance: GREY,
		light: [2.88, 2.88, 2.88],
		blender: [237.4, 237.4, 237.4],
	},
	Sample {
		name: "grey +6.5 stops",
		tolerance: GREY,
		light: [16.2917, 16.2917, 16.2917],
		blender: [255.0, 255.0, 255.0],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [1.2, 0.5, 0.12],
		blender: [223.0, 171.4, 125.5],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [2.4, 0.9, 0.2],
		blender: [242.7, 198.0, 165.2],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [4.0, 1.2, 0.25],
		blender: [253.5, 209.4, 184.2],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [6.0, 3.0, 1.0],
		blender: [253.7, 235.6, 219.3],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [1.0, 0.2, 0.05],
		blender: [223.9, 124.8, 75.5],
	},
	Sample {
		name: "deep orange",
		tolerance: NATURAL,
		light: [0.8, 0.35, 0.02],
		blender: [209.5, 149.1, 53.6],
	},
	Sample {
		name: "sunset",
		tolerance: NATURAL,
		light: [8.0, 2.0, 0.3],
		blender: [255.0, 225.5, 206.2],
	},
	Sample {
		name: "clay",
		tolerance: NATURAL,
		light: [0.35, 0.16, 0.08],
		blender: [162.2, 107.4, 69.3],
	},
	Sample {
		name: "clay",
		tolerance: NATURAL,
		light: [0.18, 0.07, 0.03],
		blender: [113.5, 61.8, 26.0],
	},
	Sample {
		name: "clay",
		tolerance: NATURAL,
		light: [0.7, 0.33, 0.17],
		blender: [198.8, 153.1, 123.1],
	},
	Sample {
		name: "clay",
		tolerance: NATURAL,
		light: [0.05, 0.022, 0.012],
		blender: [46.9, 24.5, 11.1],
	},
	Sample {
		name: "skin",
		tolerance: NATURAL,
		light: [0.45, 0.25, 0.16],
		blender: [175.7, 137.1, 113.4],
	},
	Sample {
		name: "skin",
		tolerance: NATURAL,
		light: [0.12, 0.055, 0.03],
		blender: [88.2, 52.0, 30.1],
	},
	Sample {
		name: "skin",
		tolerance: NATURAL,
		light: [0.9, 0.55, 0.38],
		blender: [205.8, 181.4, 167.2],
	},
	Sample {
		name: "deep leaf",
		tolerance: DEEP,
		light: [0.06, 0.12, 0.02],
		blender: [58.4, 85.7, 6.9],
	},
	Sample {
		name: "leaf",
		tolerance: NATURAL,
		light: [0.15, 0.25, 0.04],
		blender: [108.1, 133.7, 29.3],
	},
	Sample {
		name: "leaf",
		tolerance: NATURAL,
		light: [0.5, 0.7, 0.15],
		blender: [178.1, 190.8, 126.0],
	},
	Sample {
		name: "leaf",
		tolerance: NATURAL,
		light: [0.02, 0.035, 0.01],
		blender: [23.9, 34.9, 8.4],
	},
	Sample {
		name: "deep red",
		tolerance: DEEP,
		light: [0.6, 0.03, 0.02],
		blender: [200.7, 33.3, 0.2],
	},
	Sample {
		name: "pure red",
		tolerance: PURE,
		light: [1.0, 0.0, 0.0],
		blender: [230.8, 48.2, 23.5],
	},
	Sample {
		name: "pure blue",
		tolerance: PURE,
		light: [0.0, 0.0, 1.0],
		blender: [36.6, 89.4, 218.8],
	},
];

fn gpu() -> Option<Gpu> {
	match Gpu::headless() {
		Ok(gpu)
			if gpu.capabilities().is_modern() && gpu.capabilities().supports_hdr_rgba16f_render =>
		{
			Some(gpu)
		}

		Ok(_) => {
			eprintln!("skipping: the GPU draws no HDR target");
			None
		}

		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}

		Err(error) => panic!("{error}"),
	}
}

/// A scene of one cube that fills the view, drawn with `tonemap`.
fn cube(gpu: &Gpu, model: &[u8], tonemap: ToneMapper) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let world = renderer.world_mut();
	world.apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 1.0),
			fov_y: 0.8,
			near: 0.1,
			far: 10.0,
		},
		Op::LoadAsset {
			asset: AssetId(1),
			path: "cube.glb".into(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::SetPostProcess(PostProcessConfig {
			tonemap,
			..PostProcessConfig::default()
		}),
	]);
	world.take_loads();
	world.asset_loaded(AssetId(1), Ok(Arc::new(Asset::from_slice(model).unwrap())));
	renderer
}

fn centre(renderer: &mut Renderer) -> [u8; 3] {
	renderer.advance(0.0);
	let pixels = renderer.render_to_rgba(SIZE, SIZE).unwrap();
	let at = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
	[pixels[at], pixels[at + 1], pixels[at + 2]]
}

/// The pixel a surface that gives off `light` comes out as.
fn shown(gpu: &Gpu, light: [f32; 3], tonemap: ToneMapper) -> [u8; 3] {
	// A material's colour goes up to 1, so the exposure carries the rest.
	let exposure = light.into_iter().fold(1.0_f32, f32::max);
	let [r, g, b] = light.map(|channel| channel / exposure);
	let mut renderer = cube(gpu, &fixture::unlit_cube([r, g, b, 1.0], false), tonemap);
	renderer.world_mut().apply([Op::SetExposure(exposure)]);
	centre(&mut renderer)
}

fn furthest(shown: [u8; 3], blender: [f32; 3]) -> f32 {
	shown
		.into_iter()
		.zip(blender)
		.map(|(shown, blender)| (f32::from(shown) - blender).abs())
		.fold(0.0, f32::max)
}

#[test]
fn medium_high_contrast_matches_blender() {
	let Some(gpu) = gpu() else { return };
	let wrong: Vec<String> = BLENDER
		.into_iter()
		.filter_map(|sample| {
			let Sample {
				name,
				tolerance,
				light,
				blender,
			} = sample;
			let shown = shown(&gpu, light, ToneMapper::AgXMediumHighContrast);
			let off = furthest(shown, blender);
			(off > tolerance).then(|| {
				format!("{name} {light:?}: {shown:?}, Blender {blender:?}, {off:.1} > {tolerance}")
			})
		})
		.collect();
	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_overflowed_highlight_is_white() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = cube(
		&gpu,
		&fixture::lit_cube(),
		ToneMapper::AgXMediumHighContrast,
	);
	// More than a half float holds, so the HDR picture has infinity here.
	renderer.world_mut().apply([Op::SetMaterial {
		node: NodeId(1),
		part: None,
		material: MaterialOverride {
			emissive: Some([1.0, 1.0, 1.0]),
			emissive_strength: Some(1.0e5),
			..MaterialOverride::default()
		},
	}]);
	assert_eq!(centre(&mut renderer), [255; 3]);
}

/// The numbers `post.wgsl` gives the constant `name`.
fn shader_constant(name: &str) -> Vec<f32> {
	let source = post_shader_source();
	let start = source
		.find(&format!("const {name} = "))
		.unwrap_or_else(|| panic!("no {name} in post.wgsl"));
	let value = source[start..].split_once('=').unwrap().1;
	let value = value.split_once(';').unwrap().0;
	value
		.replace("mat3x3<f32>", "")
		.replace("vec3<f32>", "")
		.replace("vec2<f32>", "")
		.split(['(', ')', ','])
		.map(str::trim)
		.filter(|number| !number.is_empty())
		.map(|number| number.parse().unwrap())
		.collect()
}

fn assert_constant(name: &str, expected: &[f32]) {
	let actual = shader_constant(name);
	assert_eq!(actual.len(), expected.len(), "{name}");

	for (actual, expected) in actual.iter().zip(expected) {
		assert!(
			(actual - expected).abs() < 5.0e-6,
			"{name}: {actual} is not {expected}"
		);
	}
}

/// The matrix from linear RGB with these primaries (CIE x and y) and the D65
/// white point to CIE XYZ.
fn rgb_to_xyz(primaries: [[f32; 2]; 3]) -> Mat3 {
	let xyz = |[x, y]: [f32; 2]| Vec3::new(x / y, 1.0, (1.0 - x - y) / y);
	let unscaled = Mat3::from_cols(xyz(primaries[0]), xyz(primaries[1]), xyz(primaries[2]));
	unscaled * Mat3::from_diagonal(unscaled.inverse() * xyz([0.3127, 0.3290]))
}

#[test]
fn the_constants_come_from_their_definitions() {
	// ITU-R BT.709 and BT.2020.
	let rec_709 = rgb_to_xyz([[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]]);
	let rec_2020 = rgb_to_xyz([[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]]);
	// `AgXInsetMatrix` and `AgXOutsetMatrixInv` from Filament's
	// ToneMapper.cpp (see LICENSE-filament), column by column as there,
	// rounded to what an `f32` holds.
	let inset = Mat3::from_cols_array(&[
		0.856_627_15,
		0.137_318_97,
		0.111_898_21,
		0.095_121_24,
		0.761_242,
		0.076_799_42,
		0.048_251_606,
		0.101_439_04,
		0.811_302_4,
	]);
	let outset_inverse = Mat3::from_cols_array(&[
		0.899_796_96,
		0.111_420_99,
		0.111_420_99,
		0.087_199_62,
		0.875_575_6,
		0.087_199_62,
		0.013_003_425,
		0.013_003_425,
		0.801_379_4,
	]);
	assert_constant(
		"AGX_BLENDER_INSET",
		&(inset * rec_2020.inverse() * rec_709).to_cols_array(),
	);
	assert_constant(
		"AGX_BLENDER_OUTSET",
		&(rec_709.inverse() * rec_2020 * outset_inverse.inverse()).to_cols_array(),
	);

	// The curve runs over 16.5 stops, from black at -10 to white at 6.5.
	let grey = 0.18_f32.powf(1.0 / 2.4);
	let slope = 2.4 / 16.5;
	// Where a half of the curve levels off, for it to be `height` from
	// mid-grey after `stops`: solve `height = limit * s(slope * stops / limit)`
	// for `limit`, with `s(x) = x / (1 + x^1.5)^(2/3)`.
	let limit =
		|stops: f32, height: f32| (height.powf(-1.5) - (slope * stops).powf(-1.5)).powf(-1.0 / 1.5);

	assert_constant("AGX_BLENDER_STOPS", &[-10.0, 6.5]);
	assert_constant("AGX_BLENDER_MID_GREY_LOG2", &[0.18_f32.log2()]);
	assert_constant("AGX_BLENDER_MID_GREY", &[grey]);
	assert_constant("AGX_BLENDER_SLOPE", &[slope]);
	assert_constant("AGX_BLENDER_TOE", &[limit(10.0, grey)]);
	assert_constant("AGX_BLENDER_SHOULDER", &[limit(6.5, 1.0 - grey)]);
}
