//! Renders small scenes on the GPU and checks their pixels. Machines with no
//! GPU adapter (some CI runners) skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

use leptoskit_canvas::*;

const RED: Color = Color::rgb8(255, 0, 0);
const BLUE: Color = Color::rgb8(0, 0, 255);

struct Image {
	pixels: Vec<u8>,
	width: u32,
}

impl Image {
	fn at(&self, x: u32, y: u32) -> [u8; 4] {
		let i = ((y * self.width + x) * 4) as usize;
		[
			self.pixels[i],
			self.pixels[i + 1],
			self.pixels[i + 2],
			self.pixels[i + 3],
		]
	}

	fn alpha(&self, x: u32, y: u32) -> u8 {
		self.at(x, y)[3]
	}
}

/// Renders at one pixel per point, or `None` when there is no GPU.
fn render(scene: &Scene, width: u32, height: u32) -> Option<Image> {
	render_scaled(scene, width, height, 1.0)
}

fn render_scaled(scene: &Scene, width: u32, height: u32, scale: f32) -> Option<Image> {
	match render_to_rgba(scene, width, height, scale) {
		Ok(pixels) => {
			assert_eq!(pixels.len(), (width * height * 4) as usize);
			Some(Image { pixels, width })
		}

		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}

		Err(error) => panic!("{error}"),
	}
}

fn near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) -> bool {
	actual
		.iter()
		.zip(expected)
		.all(|(a, e)| a.abs_diff(e) <= tolerance)
}

#[test]
fn solid_rect_covers_exactly_its_pixels() {
	let scene = Scene::new().fill_rect(Rect::new(10.0, 10.0, 20.0, 20.0), RED);
	let Some(image) = render(&scene, 40, 40) else {
		return;
	};
	assert_eq!(image.at(20, 20), [255, 0, 0, 255]);
	assert_eq!(image.at(10, 10), [255, 0, 0, 255]);
	assert_eq!(image.at(29, 29), [255, 0, 0, 255]);
	assert_eq!(image.at(9, 20), [0; 4]);
	assert_eq!(image.at(30, 20), [0; 4]);

	assert_eq!(image.at(0, 0), [0; 4]);
}

#[test]
fn rounded_corners_are_transparent_and_smooth() {
	let scene = Scene::new().fill_rounded_rect(Rect::new(0.0, 0.0, 40.0, 40.0), 20.0, RED);
	let Some(image) = render(&scene, 40, 40) else {
		return;
	};
	assert_eq!(image.alpha(20, 20), 255);
	assert_eq!(image.alpha(20, 1), 255);
	assert_eq!(image.alpha(1, 1), 0);
	assert_eq!(image.alpha(38, 38), 0);
	assert_eq!(image.alpha(4, 4), 0);

	let partial = (0..40).any(|x| (1..255).contains(&image.alpha(x, 3)));
	assert!(partial, "the curved edge has partly covered pixels");
}

#[test]
fn border_is_drawn_inside_the_edge() {
	let scene = Scene::new().with(Command::FillRect {
		rect: Rect::new(10.0, 10.0, 40.0, 40.0),
		radii: CornerRadii::default(),
		paint: Color::WHITE.into(),
		border: Some(Border {
			width: 5.0,
			color: Color::BLACK,
		}),
	});
	let Some(image) = render(&scene, 60, 60) else {
		return;
	};
	assert_eq!(image.at(12, 30), [0, 0, 0, 255]);
	assert_eq!(image.at(47, 30), [0, 0, 0, 255]);
	assert_eq!(image.at(30, 30), [255, 255, 255, 255]);
	assert_eq!(image.at(16, 30), [255, 255, 255, 255]);
	assert_eq!(image.at(8, 30), [0; 4]);
}

#[test]
fn linear_gradient_runs_between_its_end_colours() {
	let scene = Scene::new().fill_rect(
		Rect::new(0.0, 0.0, 100.0, 10.0),
		Paint::LinearGradient {
			start: Point::new(0.0, 0.0),
			end: Point::new(100.0, 0.0),
			stops: vec![GradientStop::new(0.0, RED), GradientStop::new(1.0, BLUE)],
		},
	);
	let Some(image) = render(&scene, 100, 10) else {
		return;
	};
	assert!(
		near(image.at(0, 5), [255, 0, 0, 255], 3),
		"{:?}",
		image.at(0, 5)
	);
	assert!(
		near(image.at(99, 5), [0, 0, 255, 255], 3),
		"{:?}",
		image.at(99, 5)
	);
	assert!(
		near(image.at(50, 5), [126, 0, 129, 255], 3),
		"{:?}",
		image.at(50, 5)
	);
}

#[test]
fn radial_gradient_fades_from_the_centre() {
	let scene = Scene::new().fill_rect(
		Rect::new(0.0, 0.0, 100.0, 100.0),
		Paint::RadialGradient {
			center: Point::new(50.0, 50.0),
			radius: 50.0,
			stops: vec![
				GradientStop::new(0.0, Color::WHITE),
				GradientStop::new(1.0, Color::BLACK),
			],
		},
	);
	let Some(image) = render(&scene, 100, 100) else {
		return;
	};
	assert!(
		near(image.at(50, 50), [255, 255, 255, 255], 4),
		"{:?}",
		image.at(50, 50)
	);
	assert!(
		near(image.at(75, 50), [127, 127, 127, 255], 4),
		"{:?}",
		image.at(75, 50)
	);
	assert_eq!(image.at(1, 1), [0, 0, 0, 255]);
}

#[test]
fn box_shadow_falls_off_outside_the_box() {
	let scene = Scene::new().box_shadow(
		Rect::new(30.0, 30.0, 40.0, 40.0),
		0.0,
		BoxShadow {
			blur: 20.0,
			color: Color::BLACK,
			..BoxShadow::default()
		},
	);
	let Some(image) = render(&scene, 100, 100) else {
		return;
	};
	// The centre is two standard deviations from each edge, so the blur
	// keeps erf(√2)² ≈ 91% of it, as a browser draws it.
	let centre = image.alpha(50, 50);
	assert!((228..=237).contains(&centre), "{centre}");
	let edge = image.alpha(70, 50);
	assert!(
		(96..=160).contains(&edge),
		"half covered at the edge: {edge}"
	);
	let row: Vec<u8> = (60..100).map(|x| image.alpha(x, 50)).collect();

	assert!(row.windows(2).all(|pair| pair[0] >= pair[1]), "{row:?}");
	assert!(image.alpha(99, 50) <= 2, "{}", image.alpha(99, 50));
	assert!(image.alpha(80, 50) > 10, "{}", image.alpha(80, 50));
}

#[test]
fn box_shadow_moves_by_its_offset_and_grows_by_its_spread() {
	let scene = Scene::new().box_shadow(
		Rect::new(10.0, 10.0, 20.0, 20.0),
		0.0,
		BoxShadow {
			offset_x: 30.0,
			offset_y: 0.0,
			blur: 0.0,
			spread: 5.0,
			color: BLUE,
		},
	);
	let Some(image) = render(&scene, 80, 40) else {
		return;
	};
	assert_eq!(image.at(20, 20), [0; 4]);
	assert_eq!(image.at(36, 20), [0, 0, 255, 255]);
	assert_eq!(image.at(64, 20), [0, 0, 255, 255]);
	assert_eq!(image.at(66, 20), [0; 4]);
}

#[test]
fn even_odd_fill_cuts_a_hole() {
	let rings = Path::new()
		.rect(Rect::new(10.0, 10.0, 80.0, 80.0))
		.rect(Rect::new(30.0, 30.0, 40.0, 40.0));
	let even_odd = Scene::new().fill_path(rings.clone(), FillRule::EvenOdd, RED);
	let non_zero = Scene::new().fill_path(rings, FillRule::NonZero, RED);
	let (Some(even_odd), Some(non_zero)) =
		(render(&even_odd, 100, 100), render(&non_zero, 100, 100))
	else {
		return;
	};
	assert_eq!(even_odd.at(50, 50), [0; 4]);

	assert_eq!(even_odd.at(20, 50), [255, 0, 0, 255]);
	assert_eq!(even_odd.at(5, 50), [0; 4]);
	assert_eq!(non_zero.at(50, 50), [255, 0, 0, 255]);
}

#[test]
fn curved_path_edges_are_smoothed() {
	let scene =
		Scene::new().fill_path(Path::new().circle(50.0, 50.0, 40.0), FillRule::NonZero, RED);
	let Some(image) = render(&scene, 100, 100) else {
		return;
	};
	assert_eq!(image.alpha(50, 50), 255);
	assert_eq!(image.alpha(5, 5), 0);
	let partial = (0..100)
		.filter(|&x| (1..255).contains(&image.alpha(x, 30)))
		.count();
	assert!(partial >= 2, "multisampling softens the curve");
}

#[test]
fn stroke_covers_its_width_and_caps() {
	let line = Path::new().move_to(10.0, 50.0).line_to(90.0, 50.0);
	let butt = Scene::new().stroke_path(line.clone(), Stroke::new(10.0), RED);
	let round = Scene::new().stroke_path(line, Stroke::new(10.0).cap(LineCap::Round), RED);
	let (Some(butt), Some(round)) = (render(&butt, 100, 100), render(&round, 100, 100)) else {
		return;
	};
	assert_eq!(butt.at(50, 45), [255, 0, 0, 255]);
	assert_eq!(butt.at(50, 54), [255, 0, 0, 255]);
	assert_eq!(butt.at(50, 44), [0; 4]);

	assert_eq!(butt.at(50, 55), [0; 4]);
	assert_eq!(butt.at(92, 50), [0; 4]);
	assert_eq!(round.at(92, 50), [255, 0, 0, 255]);
	assert_eq!(round.at(96, 50), [0; 4]);
}

#[test]
fn clips_limit_drawing_and_pop_restores_it() {
	let everything = Rect::new(0.0, 0.0, 100.0, 100.0);
	let scene = Scene::new()
		.push_clip(Rect::new(20.0, 20.0, 40.0, 40.0), 0.0)
		.fill_rect(everything, RED)
		.pop_clip()
		.fill_rect(Rect::new(80.0, 80.0, 10.0, 10.0), BLUE);
	let Some(image) = render(&scene, 100, 100) else {
		return;
	};
	assert_eq!(image.at(10, 10), [0; 4]);
	assert_eq!(image.at(20, 20), [255, 0, 0, 255]);
	assert_eq!(image.at(59, 59), [255, 0, 0, 255]);
	assert_eq!(image.at(60, 40), [0; 4]);

	assert_eq!(image.at(85, 85), [0, 0, 255, 255]);
}

#[test]
fn rounded_and_nested_clips_intersect() {
	let scene = Scene::new()
		.push_clip(Rect::new(0.0, 0.0, 60.0, 60.0), 30.0)
		.push_clip(Rect::new(30.0, 0.0, 60.0, 60.0), 0.0)
		.fill_rect(Rect::new(0.0, 0.0, 100.0, 100.0), RED)
		.pop_clip()
		.pop_clip();
	let Some(image) = render(&scene, 100, 100) else {
		return;
	};
	assert_eq!(image.alpha(45, 30), 255);
	assert_eq!(image.alpha(15, 30), 0, "outside the inner clip");
	assert_eq!(image.alpha(57, 2), 0, "in the outer clip's rounded corner");
	assert_eq!(image.alpha(70, 30), 0, "outside the outer clip");
}

#[test]
fn layer_fades_its_contents_as_one() {
	let scene = Scene::new()
		.push_layer(0.5)
		.fill_rect(Rect::new(0.0, 0.0, 30.0, 20.0), RED)
		.fill_rect(Rect::new(10.0, 0.0, 30.0, 20.0), RED)
		.pop_layer()
		.fill_rect(Rect::new(0.0, 30.0, 10.0, 10.0), BLUE);
	let Some(image) = render(&scene, 40, 40) else {
		return;
	};

	for x in [5, 20, 35] {
		let [r, g, b, a] = image.at(x, 10);
		assert!(
			(126..=129).contains(&a) && r == a && g == 0 && b == 0,
			"{:?}",
			image.at(x, 10)
		);
	}

	assert_eq!(image.at(5, 35), [0, 0, 255, 255]);
}

#[test]
fn layers_respect_the_clip_around_them() {
	let scene = Scene::new()
		.push_clip(Rect::new(0.0, 0.0, 20.0, 40.0), 0.0)
		.push_layer(1.0)
		.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), RED)
		.pop_layer()
		.pop_clip();
	let Some(image) = render(&scene, 40, 40) else {
		return;
	};
	assert_eq!(image.at(10, 10), [255, 0, 0, 255]);
	assert_eq!(image.at(30, 10), [0; 4]);
}

#[test]
fn transforms_move_rects_and_paths() {
	let scene = Scene::new()
		.push_transform(Affine::translate(50.0, 0.0))
		.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), RED)
		.push_transform(Affine::translate(0.0, 20.0))
		.fill_path(
			Path::new().rect(Rect::new(0.0, 0.0, 10.0, 10.0)),
			FillRule::NonZero,
			BLUE,
		)
		.pop_transform()
		.pop_transform()
		.push_transform(
			Affine::rotate(std::f32::consts::FRAC_PI_4).then(Affine::translate(20.0, 60.0)),
		)
		.fill_rect(Rect::new(-5.0, -5.0, 10.0, 10.0), RED)
		.pop_transform();
	let Some(image) = render(&scene, 80, 80) else {
		return;
	};
	assert_eq!(image.at(5, 5), [0; 4]);
	assert_eq!(image.at(55, 5), [255, 0, 0, 255]);
	assert_eq!(image.at(55, 25), [0, 0, 255, 255]);
	// A square turned 45° reaches √50 ≈ 7.07 along each axis, so its
	// corners are clear while its points stick out past the unturned edge.
	assert_eq!(image.alpha(20, 65), 255);
	assert_eq!(image.alpha(14, 54), 0);
}

#[test]
fn scale_maps_points_to_pixels() {
	let scene = Scene::new().fill_rect(Rect::new(10.0, 10.0, 10.0, 10.0), RED);
	let Some(image) = render_scaled(&scene, 60, 60, 2.0) else {
		return;
	};
	assert_eq!(image.at(20, 20), [255, 0, 0, 255]);
	assert_eq!(image.at(39, 39), [255, 0, 0, 255]);
	assert_eq!(image.at(40, 40), [0; 4]);
	assert_eq!(image.at(19, 19), [0; 4]);
}

#[test]
fn hostile_scenes_render_without_panicking() {
	let nan = f32::NAN;
	let mut scene = Scene::new()
		.fill_rect(
			Rect::new(nan, f32::INFINITY, -5.0, 1e30),
			Color::rgba(nan, 2.0, -1.0, 1.0),
		)
		.push_transform(Affine([nan, 1e30, 0.0, 0.0, f32::INFINITY, 0.0]))
		.stroke_path(
			Path::new().move_to(0.0, 0.0).cubic_to(
				Point::new(1e30, -1e30),
				Point::new(nan, 0.0),
				Point::new(5.0, 5.0),
			),
			Stroke::new(f32::INFINITY).miter_limit(-3.0),
			Paint::LinearGradient {
				start: Point::new(0.0, 0.0),
				end: Point::new(0.0, 0.0),
				stops: Vec::new(),
			},
		)
		.pop_layer()
		.pop_clip();

	for _ in 0..100 {
		scene = scene
			.push_layer(0.5)
			.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0), 99.0);
	}

	let scene = scene.box_shadow(
		Rect::new(0.0, 0.0, 10.0, 10.0),
		1e9,
		BoxShadow {
			blur: 1e9,
			spread: -1e9,
			..BoxShadow::default()
		},
	);
	render(&scene, 16, 16);
}

#[test]
fn renderer_draws_repeatedly_into_a_bgra_target() {
	let Ok((device, queue)) = headless_device() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Bgra8Unorm);
	let small = Scene::new().fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), RED);
	let gradient = Scene::new().push_layer(1.0).fill_rect(
		Rect::new(0.0, 0.0, 8.0, 8.0),
		Paint::LinearGradient {
			start: Point::new(0.0, 0.0),
			end: Point::new(8.0, 0.0),
			stops: vec![GradientStop::new(0.0, BLUE), GradientStop::new(1.0, BLUE)],
		},
	);
	let first = renderer.render_to_rgba(&small, 8, 8, 1.0).expect("render");
	let second = renderer
		.render_to_rgba(&gradient, 16, 16, 1.0)
		.expect("render");

	assert_eq!(&first[..4], &[255, 0, 0, 255]);
	assert_eq!(&second[..4], &[0, 0, 255, 255]);
	assert_eq!(&second[(9 * 4)..(9 * 4 + 4)], &[0; 4]);
}

#[test]
fn single_sample_renderer_draws_shapes_and_layers_without_msaa() {
	let Ok((device, queue)) = headless_device() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::with_samples(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, 1);
	assert_eq!(renderer.sample_count(), 1);
	let scene = Scene::new()
		.push_clip(Rect::new(10.0, 10.0, 20.0, 20.0), 0.0)
		.push_layer(0.5)
		.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), RED)
		.pop_layer()
		.pop_clip();
	let pixels = renderer
		.render_to_rgba(&scene, 40, 40, 1.0)
		.expect("render");
	let image = Image { pixels, width: 40 };

	assert_eq!(image.at(5, 5), [0; 4]);
	let [r, g, b, a] = image.at(20, 20);
	assert!((126..=129).contains(&a) && r == a && g == 0 && b == 0);
	assert_eq!(image.at(35, 35), [0; 4]);
}

#[test]
fn offset_clip_bounded_nested_layers_composite_pixel_accurately() {
	let scene = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 80.0, 80.0), Color::rgb8(0, 0, 200))
		.push_clip(Rect::new(20.0, 30.0, 30.0, 20.0), 0.0)
		.push_layer(1.0)
		.fill_rect(Rect::new(25.0, 35.0, 20.0, 10.0), RED)
		.push_clip(Rect::new(30.0, 35.0, 10.0, 10.0), 0.0)
		.push_layer(1.0)
		.fill_rect(Rect::new(0.0, 0.0, 80.0, 80.0), Color::rgb8(0, 255, 0))
		.pop_layer()
		.pop_clip()
		.pop_layer()
		.pop_clip();
	let Some(image) = render(&scene, 80, 80) else {
		return;
	};
	// Outside outer clipped layer: background blue.
	assert_eq!(image.at(10, 10), [0, 0, 200, 255]);
	// Inside outer layer (20..50, 30..50) and red rect (25..45, 35..45), outside inner clip: red.
	assert_eq!(image.at(27, 40), [255, 0, 0, 255]);
	// Inside inner nested layer (30..40, 35..45): green.
	assert_eq!(image.at(35, 40), [0, 255, 0, 255]);
	// Inside outer clip but outside red rect: background blue shows through transparent layer pixels.
	assert_eq!(image.at(22, 32), [0, 0, 200, 255]);
}

#[test]
fn two_point_focal_radial_sweep_tile_modes_and_oklch_gradients() {
	// 1. Two-point focal radial gradient: focal centre shifted left of outer circle.
	let focal = Scene::new().fill_rect(
		Rect::new(0.0, 0.0, 80.0, 80.0),
		Paint::TwoPointRadialGradient {
			start_center: Point::new(24.0, 40.0),
			start_radius: 4.0,
			end_center: Point::new(40.0, 40.0),
			end_radius: 36.0,
			stops: vec![
				GradientStop::new(0.0, Color::WHITE),
				GradientStop::new(1.0, BLUE),
			],
			tile_mode: TileMode::Clamp,
			color_space: ColorSpace::Srgb,
			transform: Affine::IDENTITY,
		},
	);
	let Some(img) = render(&focal, 80, 80) else {
		return;
	};
	assert!(near(img.at(24, 40), [255, 255, 255, 255], 4));
	assert!(near(img.at(78, 40), [0, 0, 255, 255], 4));

	// 2. Sweep (conic) gradient from red (0 rad) to green (pi) to blue (tau).
	let sweep = Scene::new().fill_rect(
		Rect::new(0.0, 0.0, 80.0, 80.0),
		Paint::SweepGradient {
			center: Point::new(40.0, 40.0),
			start_angle: 0.0,
			end_angle: std::f32::consts::TAU,
			stops: vec![
				GradientStop::new(0.0, RED),
				GradientStop::new(0.5, Color::rgb8(0, 255, 0)),
				GradientStop::new(1.0, BLUE),
			],
			tile_mode: TileMode::Clamp,
			color_space: ColorSpace::Srgb,
			transform: Affine::IDENTITY,
		},
	);
	let Some(img) = render(&sweep, 80, 80) else {
		return;
	};
	// +X (angle 0) near red, -X (angle pi) near green, -Y (3pi/2) blueish-green.
	assert!(img.at(70, 41)[0] > 200);
	assert!(img.at(10, 40)[1] > 200);
	assert!(img.at(40, 10)[2] > 100);

	// 3. TileMode::Repeat & TileMode::Decal & OKLCH midpoint brightness.
	let tile_scene = Scene::new()
		.fill_rect(
			Rect::new(0.0, 0.0, 80.0, 20.0),
			Paint::LinearGradientEx {
				start: Point::new(0.0, 0.0),
				end: Point::new(20.0, 0.0),
				stops: vec![GradientStop::new(0.0, RED), GradientStop::new(1.0, BLUE)],
				tile_mode: TileMode::Repeat,
				color_space: ColorSpace::Oklch,
				transform: Affine::IDENTITY,
			},
		)
		.fill_rect(
			Rect::new(0.0, 20.0, 80.0, 20.0),
			Paint::LinearGradientEx {
				start: Point::new(20.0, 20.0),
				end: Point::new(40.0, 20.0),
				stops: vec![GradientStop::new(0.0, RED), GradientStop::new(1.0, BLUE)],
				tile_mode: TileMode::Decal,
				color_space: ColorSpace::Srgb,
				transform: Affine::IDENTITY,
			},
		);
	let Some(img) = render(&tile_scene, 80, 40) else {
		return;
	};
	// Repeated gradient wraps back to red near x=21 and x=41.
	assert!(img.at(21, 10)[0] > 180);
	assert!(img.at(41, 10)[0] > 180);
	// OKLCH midpoint at x=10 stays vibrant (non-zero chroma across R/G/B).
	let mid = img.at(10, 10);
	assert!(mid[0] > 140 || mid[1] > 100 || mid[2] > 140);
	// Decal mode is transparent outside [20, 40].
	assert_eq!(img.at(5, 30)[3], 0);

	assert_eq!(img.at(70, 30)[3], 0);
	assert_eq!(img.at(30, 30)[3], 255);
}

#[test]
fn coons_patch_mesh_gradient_interpolates_four_corners() {
	let patch = CoonsPatch::rect(
		Rect::new(0.0, 0.0, 64.0, 64.0),
		[RED, Color::rgb8(0, 255, 0), BLUE, Color::WHITE],
	);
	let scene = Scene::new().fill_mesh_gradient(patch);
	let Some(img) = render(&scene, 64, 64) else {
		return;
	};
	let tl = img.at(0, 0);
	let tr = img.at(63, 0);
	let br = img.at(63, 63);
	let bl = img.at(0, 63);

	assert!(
		tl[0] > 230 && tl[1] < 60 && tl[2] < 60 && tl[3] == 255,
		"tl={tl:?}"
	);
	assert!(
		tr[1] > 230 && tr[0] < 60 && tr[2] < 60 && tr[3] == 255,
		"tr={tr:?}"
	);
	assert!(
		br[2] > 230 && br[0] < 60 && br[1] < 60 && br[3] == 255,
		"br={br:?}"
	);
	assert!(
		bl[0] > 220 && bl[1] > 220 && bl[2] > 220 && bl[3] == 255,
		"bl={bl:?}"
	);
	let center = img.at(32, 32);
	assert_eq!(center[3], 255);
	assert!(
		center[0] > 90 && center[1] > 90 && center[2] > 90,
		"center={center:?}"
	);
}

#[test]
fn dashed_aligned_strokes_and_squircle_render_accurately() {
	let line = Path::new().move_to(0.0, 10.0).line_to(80.0, 10.0);
	let rect_path = Path::new().rect(Rect::new(20.0, 30.0, 40.0, 30.0));
	let squircle = Path::new().squircle(Rect::new(85.0, 10.0, 40.0, 40.0), 12.0, 0.6);

	let scene = Scene::new()
		.stroke_path(line, Stroke::new(4.0).dashed(&[10.0, 10.0], 0.0), RED)
		.stroke_path(
			rect_path.clone(),
			Stroke::new(6.0).alignment(StrokeAlignment::Inner),
			BLUE,
		)
		.stroke_path(
			rect_path,
			Stroke::new(6.0).alignment(StrokeAlignment::Outer),
			Color::rgb8(0, 255, 0),
		)
		.fill_path(squircle, FillRule::NonZero, RED);

	let Some(img) = render(&scene, 140, 80) else {
		return;
	};
	// Dash at x=5 (on), gap at x=15 (off), dash at x=25 (on).
	assert_eq!(img.at(5, 10), [255, 0, 0, 255]);
	assert_eq!(img.at(15, 10)[3], 0);
	assert_eq!(img.at(25, 10), [255, 0, 0, 255]);
	// Inner stroke (blue) lies inside x=23, Outer stroke (green) lies outside x=17.
	assert_eq!(img.at(23, 45), [0, 0, 255, 255]);
	assert_eq!(img.at(17, 45), [0, 255, 0, 255]);
	// Center of squircle filled, far corner transparent.
	assert_eq!(img.at(105, 30), [255, 0, 0, 255]);

	assert_eq!(img.at(85, 10)[3], 0);
}

#[test]
fn images_bicubic_nine_slice_and_image_pattern_render_accurately() {
	let Ok((device, queue)) = headless_device() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);

	// 4x4 checkerboard/bordered image: 1px red border, 2x2 blue interior.
	let mut pixels = Vec::with_capacity(4 * 4 * 4);

	for y in 0..4 {
		for x in 0..4 {
			let border = x == 0 || y == 0 || x == 3 || y == 3;

			if border {
				pixels.extend_from_slice(&[255, 0, 0, 255]);
			} else {
				pixels.extend_from_slice(&[0, 0, 255, 255]);
			}
		}
	}

	let img_data = ImageData::new_rgba8(4, 4, pixels).expect("valid 4x4 image");
	renderer
		.upload_image(ImageId(1), &img_data)
		.expect("upload image");

	let scene = Scene::new()
		// 1. Direct Nearest draw.
		.with(Command::DrawImage {
			image: ImageId(1),
			src: None,
			dst: Rect::new(0.0, 0.0, 16.0, 16.0),
			radii: CornerRadii::default(),
			opacity: 1.0,
			tint: Color::WHITE,
			filter: FilterQuality::Nearest,
			nine_slice: None,
		})
		// 2. Bicubic draw with rounded corners.
		.with(Command::DrawImage {
			image: ImageId(1),
			src: None,
			dst: Rect::new(20.0, 0.0, 20.0, 20.0),
			radii: CornerRadii::all(6.0),
			opacity: 1.0,
			tint: Color::WHITE,
			filter: FilterQuality::Bicubic,
			nine_slice: None,
		})
		// 3. 9-slice draw preserving crisp 1px red border stretched to 40x20.
		.with(Command::DrawImage {
			image: ImageId(1),
			src: None,
			dst: Rect::new(0.0, 24.0, 40.0, 20.0),
			radii: CornerRadii::default(),
			opacity: 1.0,
			tint: Color::WHITE,
			filter: FilterQuality::Nearest,
			nine_slice: Some(NineSlice {
				left: 1.0,
				top: 1.0,
				right: 1.0,
				bottom: 1.0,
			}),
		})
		// 4. ImagePattern repeating across a 32x16 rect aligned to x=48 (exact 8px tile multiple).
		.fill_rect(
			Rect::new(48.0, 0.0, 32.0, 16.0),
			Paint::ImagePattern {
				image: ImageId(1),
				tile_x: TileMode::Repeat,
				tile_y: TileMode::Repeat,
				filter: FilterQuality::Nearest,
				opacity: 1.0,
				transform: Affine::scale(2.0, 2.0),
			},
		);

	let out = renderer
		.render_to_rgba(&scene, 80, 48, 1.0)
		.expect("render images");
	let img = Image {
		pixels: out,
		width: 80,
	};
	// Nearest image: border red, center blue.
	assert_eq!(img.at(1, 1), [255, 0, 0, 255]);
	assert_eq!(img.at(8, 8), [0, 0, 255, 255]);
	// Bicubic rounded image: corner clipped transparent, center blue-dominant.
	assert_eq!(img.at(20, 0)[3], 0);
	assert!(img.at(30, 10)[2] > 180);
	// 9-slice stretched rect: 1px top/left border red, wide center blue.
	assert_eq!(img.at(0, 24), [255, 0, 0, 255]);
	assert_eq!(img.at(20, 34), [0, 0, 255, 255]);

	// ImagePattern (4x4 scaled 2x -> 8x8 tile): tile 0 border red at (48, 0), center blue at (52, 4), tile 1 border red at (56, 0).
	assert_eq!(img.at(48, 0), [255, 0, 0, 255]);
	assert_eq!(img.at(52, 4), [0, 0, 255, 255]);
	assert_eq!(img.at(56, 0), [255, 0, 0, 255]);
}

#[test]
fn hardware_porter_duff_and_w3c_programmable_blend_modes() {
	// 1. Hardware Porter-Duff Plus: red + blue = magenta.
	let plus = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), RED)
		.push_layer_with(1.0, BlendMode::Plus, None)
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), BLUE)
		.pop_layer();
	let Some(img) = render(&plus, 20, 20) else {
		return;
	};
	assert_eq!(img.at(10, 10), [255, 0, 255, 255]);

	// 2. W3C Multiply: (200, 100, 50) * (128, 255, 255) ≈ (100, 100, 50).
	let multiply = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::rgb8(200, 100, 50))
		.push_layer_with(1.0, BlendMode::Multiply, None)
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::rgb8(128, 255, 255))
		.pop_layer();
	let Some(img) = render(&multiply, 20, 20) else {
		return;
	};
	assert!(near(img.at(10, 10), [100, 100, 50, 255], 3));

	// 3. W3C Difference: white - red = cyan (0, 255, 255).
	let diff = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::WHITE)
		.push_layer_with(1.0, BlendMode::Difference, None)
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), RED)
		.pop_layer();
	let Some(img) = render(&diff, 20, 20) else {
		return;
	};
	assert!(near(img.at(10, 10), [0, 255, 255, 255], 2));

	// 4. W3C Non-separable Luminosity: keeps base hue (blue) with source luminance (mid-gray).
	let lum = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), BLUE)
		.push_layer_with(1.0, BlendMode::Luminosity, None)
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), Color::rgb8(128, 128, 128))
		.pop_layer();
	let Some(img) = render(&lum, 20, 20) else {
		return;
	};
	let p = img.at(10, 10);
	assert_eq!(p[3], 255);
	assert!(p[2] > p[0] && p[2] > p[1], "preserves blue hue: {p:?}");
	assert!(p[0] > 40, "raises luminance toward 0.5: {p:?}");
}

#[test]
fn dual_kawase_layer_blur_softens_sharp_edges() {
	let scene = Scene::new()
		.push_layer_with(
			1.0,
			BlendMode::SrcOver,
			Some(LayerEffect::Blur { radius: 8.0 }),
		)
		.fill_rect(Rect::new(24.0, 24.0, 32.0, 32.0), RED)
		.pop_layer();
	let Some(img) = render(&scene, 80, 80) else {
		return;
	};
	// Center stays strongly red, halo just outside the rect edge is softly blurred, far corner stays clear.
	assert!(img.at(40, 40)[0] > 200);
	let halo = img.at(21, 40);
	assert!(
		halo[3] > 10 && halo[3] < 245,
		"expected soft blur halo at x=21, got {halo:?}"
	);
	assert!(img.at(1, 1)[3] < 10);
}

#[test]
fn frosted_glassmorphism_and_sdf_liquid_glass_refract_and_highlight() {
	// High-contrast vertical split: left half red, right half blue.
	// Top card: Frosted Glassmorphism (BackdropEffect::Blur).
	// Bottom card: Apple-style SDF Liquid Glass (BackdropEffect::LiquidGlass).
	let scene = Scene::new()
		.fill_rect(Rect::new(0.0, 0.0, 50.0, 100.0), RED)
		.fill_rect(Rect::new(50.0, 0.0, 50.0, 100.0), BLUE)
		.with(Command::BackdropFilter {
			rect: Rect::new(15.0, 10.0, 70.0, 34.0),
			radii: CornerRadii::all(12.0),
			filter: BackdropEffect::Blur {
				radius: 10.0,
				tint: Color::rgba(1.0, 1.0, 1.0, 0.15),
				saturation: 1.4,
			},
		})
		.with(Command::BackdropFilter {
			rect: Rect::new(15.0, 54.0, 70.0, 36.0),
			radii: CornerRadii::all(16.0),
			filter: BackdropEffect::LiquidGlass {
				blur_radius: 6.0,
				refraction: 10.0,
				dispersion: 3.0,
				fresnel_strength: 0.9,
				tint: Color::rgba(1.0, 1.0, 1.0, 0.08),
				edge_thickness: 10.0,
			},
		});

	let Some(img) = render(&scene, 100, 100) else {
		return;
	};
	// Outside both glass cards: crisp unmodified red & blue.
	assert_eq!(img.at(4, 50), [255, 0, 0, 255]);
	assert_eq!(img.at(96, 50), [0, 0, 255, 255]);
	// Inside frosted glass along the x=50 seam: red and blue blur together (both R and B > 40).
	let frosted_seam = img.at(50, 27);
	assert!(
		frosted_seam[0] > 40 && frosted_seam[2] > 40,
		"expected blurred red/blue blend on frosted seam, got {frosted_seam:?}"
	);
	// Inside Liquid Glass top-left specular bevel edge: Fresnel brightens green channel well above pure red/tint.
	let rim_px = img.at(25, 56);
	let interior_px = img.at(32, 72);

	assert!(
		rim_px[1] > interior_px[1] + 15,
		"expected Fresnel rim highlight on Liquid Glass edge: rim={rim_px:?}, interior={interior_px:?}"
	);
}

#[test]
fn sandboxed_runtime_effect_renders_and_rejects_unsafe_wgsl() {
	let Ok((device, queue)) = headless_device() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);

	// Unsafe shader using storage buffers must be rejected before hitting the GPU.
	let evil = RuntimeEffect::new(
		"@group(1) @binding(0) var<storage, read_write> x: array<u32>; fn effect(p: vec2<f32>, s: vec2<f32>, u: vec4<f32>, e: vec4<f32>) -> vec4<f32> { return vec4<f32>(1.0); }",
	);
	assert!(renderer.register_effect(EffectId(99), &evil).is_err());

	// Safe pure fragment shader coloring based on normalized position and uniforms.
	let good = RuntimeEffect::new(
		r"
		fn effect(pos: vec2<f32>, size: vec2<f32>, uniforms: vec4<f32>, extra: vec4<f32>) -> vec4<f32> {
			let uv = pos / max(size, vec2<f32>(1.0));
			return vec4<f32>(uv.x * uniforms.x, uv.y * uniforms.y, extra.z, 1.0);
		}
		",
	);
	renderer
		.register_effect(EffectId(1), &good)
		.expect("register valid effect");

	let scene = Scene::new()
		.draw_effect(
			EffectId(1),
			Rect::new(10.0, 10.0, 40.0, 40.0),
			CornerRadii::all(8.0),
			[1.0, 1.0, 0.0, 0.0],
			[0.0, 0.0, 0.5, 0.0],
		)
		// Also draw a normal rect AFTER the custom effect in the same segment to verify @group(0) re-binding.
		.fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), RED);

	let out = renderer
		.render_to_rgba(&scene, 60, 60, 1.0)
		.expect("render effect");
	let img = Image {
		pixels: out,
		width: 60,
	};
	// Center of effect rect (30, 30) has uv ≈ (0.5, 0.5) -> rgb ≈ (128, 128, 128).
	assert!(near(img.at(30, 30), [128, 128, 128, 255], 6));
	// Rounded corner of effect rect clipped transparent.
	assert_eq!(img.at(10, 10)[3], 0);
	// Normal rect drawn after custom effect renders crisp red.
	assert_eq!(img.at(4, 4), [255, 0, 0, 255]);
}

#[test]
fn gpu_glyph_atlas_renders_fallback_and_truetype_text_cleanly() {
	let Ok((device, queue)) = headless_device() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);

	// 1. Built-in geometric vector fallback font (zero TTF registration required).
	let fallback_scene =
		Scene::new().draw_text("HELLO 123", Point::new(8.0, 8.0), TextStyle::new(24.0, RED));
	let px = renderer
		.render_to_rgba(&fallback_scene, 180, 48, 1.0)
		.expect("render fallback text");
	let lit_red = px
		.as_chunks::<4>()
		.0
		.iter()
		.filter(|p| p[0] > 160 && p[1] == 0 && p[2] == 0 && p[3] > 160)
		.count();
	assert!(
		lit_red > 150,
		"expected crisp fallback text ink, got only {lit_red} lit pixels"
	);
	// Warm second frame hits glyph cache cleanly with identical output.
	let px2 = renderer
		.render_to_rgba(&fallback_scene, 180, 48, 1.0)
		.expect("render cached text");
	assert_eq!(px, px2);

	// 2. Real TrueType font (DejaVuSans.ttf) with word wrapping, centering, and composite glyph `é`.
	let Ok(ttf_bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf") else {
		return;
	};
	renderer
		.register_font(FontId(1), &ttf_bytes)
		.expect("register DejaVuSans.ttf");
	let ttf_scene = Scene::new()
		.draw_text(
			"Café AVATAR",
			Point::new(8.0, 6.0),
			TextStyle::new(28.0, BLUE)
				.font(FontId(1))
				.max_width(140.0)
				.align(TextAlign::Center),
		)
		.push_transform(Affine::translate(10.0, 90.0).then(Affine::rotate(-0.15)))
		.draw_text(
			"Rotated",
			Point::new(0.0, 0.0),
			TextStyle::new(20.0, RED).font(FontId(1)),
		)
		.pop_transform();

	let out = renderer
		.render_to_rgba(&ttf_scene, 180, 120, 1.0)
		.expect("render TrueType text");
	let blue_ink = out
		.as_chunks::<4>()
		.0
		.iter()
		.filter(|p| p[2] > 160 && p[0] == 0 && p[3] > 160)
		.count();
	let red_ink = out
		.as_chunks::<4>()
		.0
		.iter()
		.filter(|p| p[0] > 160 && p[2] == 0 && p[3] > 160)
		.count();
	assert!(
		blue_ink > 300,
		"expected wrapped TTF blue ink, got {blue_ink}"
	);
	assert!(red_ink > 100, "expected rotated TTF red ink, got {red_ink}");
}

#[test]
fn compute_vector_renderer_rasterizes_curves_and_even_odd_holes() {
	let Ok(gpu) = leptoskit_gpu::GpuDevice::headless() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let Some(compute) = ComputeVectorRenderer::from_gpu(&gpu) else {
		eprintln!("skipping: Compat GPU has no compute shaders");

		return;
	};

	// Concentric outer + inner circles with EvenOdd rule -> clean ring with transparent hole.
	let ring = Path::new()
		.circle(48.0, 48.0, 34.0)
		.circle(48.0, 48.0, 14.0);
	// Translucent blue squircle overlapping the ring to verify multi-fill compositing.
	let badge = Path::new().squircle(Rect::new(40.0, 40.0, 44.0, 44.0), 12.0, 0.6);
	let fills = [
		ComputeFill {
			path: &ring,
			rule: FillRule::EvenOdd,
			color: RED,
			transform: Affine::IDENTITY,
		},
		ComputeFill {
			path: &badge,
			rule: FillRule::NonZero,
			color: Color::rgba(0.0, 0.0, 1.0, 0.5),
			transform: Affine::IDENTITY,
		},
	];
	let pixels = compute
		.render_fills_to_rgba(&fills, 96, 96)
		.expect("compute vector render");
	let img = Image { pixels, width: 96 };

	// Outside everything is transparent.
	assert_eq!(img.at(4, 4), [0, 0, 0, 0]);
	// Top of the red ring (48, 22) is solid red (outside the badge).
	assert!(near(img.at(48, 22), [255, 0, 0, 255], 3));
	// Center hole (48, 48) has NO red (EvenOdd cut it out), only 50% blue badge!
	let hole = img.at(48, 48);
	assert_eq!(hole[0], 0, "EvenOdd hole must stay free of red: {hole:?}");
	assert!(
		near(hole, [0, 0, 128, 128], 4),
		"expected translucent blue over empty hole, got {hole:?}"
	);
	// Overlap of 50% blue over solid red at (62, 62): premul (128, 0, 128, 255).
	assert!(
		near(img.at(62, 62), [128, 0, 128, 255], 6),
		"expected blended red+blue overlap, got {:?}",
		img.at(62, 62)
	);
}

#[test]
fn hdr_rgba16float_pipeline_preserves_wide_gamut_and_extended_range() {
	let Ok(gpu) = leptoskit_gpu::GpuDevice::headless() else {
		eprintln!("skipping: no GPU");

		return;
	};
	let mut renderer = Renderer::from_gpu(&gpu, wgpu::TextureFormat::Rgba16Float);

	let p3_red = HdrColor::display_p3(1.0, 0.0, 0.0, 1.0);
	let hdr_glow = HdrColor::linear(3.5, 1.5, 0.25, 1.0);
	let scene = Scene::new()
		// Left third: Display P3 pure red (r ≈ 1.225, g ≈ -0.042 in linear sRGB).
		.fill_rect(Rect::new(0.0, 0.0, 20.0, 32.0), p3_red)
		// Middle third: 3.5× HDR peak luminance colour.
		.fill_rect(Rect::new(20.0, 0.0, 20.0, 32.0), hdr_glow)
		// Right third: regular sRGB 50% gray (decodes to ~0.214 linear in Rgba16Float).
		.fill_rect(Rect::new(40.0, 0.0, 20.0, 32.0), Color::rgb8(128, 128, 128));

	let pixels = renderer
		.render_to_rgba16f(&scene, 60, 32, 1.0)
		.expect("render Rgba16Float");
	let at = |x: u32, y: u32| pixels[(y * 60 + x) as usize];

	let p3 = at(10, 16);
	assert!(
		p3[0] > 1.20 && p3[1] < -0.03 && (p3[3] - 1.0).abs() < 1e-2,
		"expected wide-gamut Display P3 red preserved in Rgba16Float, got {p3:?}"
	);

	let hdr = at(30, 16);
	assert!(
		(hdr[0] - 3.5).abs() < 0.02 && (hdr[1] - 1.5).abs() < 0.02 && (hdr[2] - 0.25).abs() < 0.02,
		"expected extended HDR values preserved in Rgba16Float, got {hdr:?}"
	);

	let sdr = at(50, 16);
	let expected_lin = color::srgb_channel_to_linear(128.0 / 255.0);
	assert!(
		(sdr[0] - expected_lin).abs() < 0.02,
		"expected sRGB decoded to linear light ({expected_lin}) in Rgba16Float, got {sdr:?}"
	);
}
