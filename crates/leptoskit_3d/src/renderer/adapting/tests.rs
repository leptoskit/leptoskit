use std::sync::Arc;

use glam::Mat4;
use glam::Quat;

use super::*;
use crate::Asset;
use crate::ProceduralMaterial;
use crate::protocol::*;
use crate::renderer::RenderTarget;
use crate::renderer::Renderer;

const SIZE: [u32; 2] = [96, 54];
const FRAME: f32 = 1.0 / 60.0;
/// How far apart two places are, in metres.
const APART: f32 = 100.0;
const NATURAL: Adaptation = Adaptation::natural();

/// Whether the picture is light first, which not every GPU can do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
	Light,
	Shown,
}

const WAYS: [Way; 2] = [Way::Light, Way::Shown];

fn gpu() -> Option<Gpu> {
	match Gpu::headless() {
		Ok(gpu) => {
			let caps = gpu.capabilities();
			let can = caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render;
			can.then_some(gpu)
		}

		Err(error) if error.is_unavailable() => None,
		Err(error) => panic!("{error}"),
	}
}

/// Boards that glow evenly, each in front of a place to stand.
struct Gallery {
	renderer: Renderer,
	target: wgpu::Texture,
	way: Way,
	nodes: u32,
}

impl Gallery {
	/// Boards as many stops above middle grey as `places` say.
	fn new(gpu: &Gpu, way: Way, places: &[f32]) -> Self {
		let renderer = Renderer::new(gpu);
		let target = renderer.offscreen(SIZE[0], SIZE[1]).unwrap();
		let mut gallery = Self {
			renderer,
			target,
			way,
			nodes: 0,
		};
		gallery.apply([
			Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
			Op::SetExposure(1.0),
		]);

		for (place, &stops) in (0_u8..).zip(places) {
			let at = [f32::from(place) * APART, 0.0, -5.0];
			gallery.add(stops, [40.0, 40.0], at);
		}

		gallery.adapt(Some(NATURAL));
		gallery.stand(0, 0.0);
		gallery
	}

	fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.renderer.world_mut().apply(ops);
	}

	/// Hangs up a board of `size` and returns it.
	fn add(&mut self, stops: f32, [width, height]: [f32; 2], at: [f32; 3]) -> NodeId {
		self.nodes += 1;
		let [asset, node] = [self.nodes; 2];
		let [red, green, blue] = [0.18 * stops.exp2(); 3];
		// A colour ends at 1, and light doesn't.
		let paint = ProceduralMaterial::new()
			.base_color([0.0, 0.0, 0.0, 1.0])
			.unlit(true)
			.emissive([red, green, blue].map(|part| part / 64.0), 64.0);
		let board = Asset::box_mesh([width, height, 0.1], paint);
		self.apply([
			Op::LoadAsset {
				asset: AssetId(asset),
				path: format!("board {asset}"),
			},
			Op::Spawn {
				node: NodeId(node),
				asset: Some(AssetId(asset)),
				parent: None,
			},
			Op::SetTransform {
				node: NodeId(node),
				transform: Transform {
					translation: at,
					..Transform::IDENTITY
				},
			},
		]);
		let world = self.renderer.world_mut();
		world.asset_loaded(AssetId(asset), Ok(Arc::new(board)));
		NodeId(node)
	}

	fn adapt(&mut self, adaptation: Option<Adaptation>) {
		self.post(PostProcessConfig {
			adaptation,
			..PostProcessConfig::default()
		});
	}

	fn post(&mut self, post: PostProcessConfig) {
		self.apply([Op::SetPostProcess(PostProcessConfig {
			hdr: self.way == Way::Light,
			..post
		})]);
	}

	/// Looks at the board of `place`, turned by `degrees` to the left.
	fn stand(&mut self, place: u8, degrees: f32) {
		self.apply([Op::SetCamera {
			transform: Transform {
				translation: [f32::from(place) * APART, 0.0, 0.0],
				rotation: Quat::from_rotation_y(degrees.to_radians()).to_array(),
				..Transform::IDENTITY
			},
			fov_y: 0.8,
			near: 0.1,
			far: 60.0,
		}]);
	}

	/// Draws what `seconds` later is seen, and returns its bytes.
	fn frame(&mut self, seconds: f32) -> Vec<u8> {
		self.draw(seconds);
		self.renderer.read_back(&self.target).unwrap()
	}

	fn draw(&mut self, seconds: f32) {
		let view = self
			.target
			.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, self.target.format(), SIZE[0], SIZE[1]);
		self.renderer.advance(seconds);
		self.renderer.render(&target).unwrap();
	}

	/// The exposure that the last frame was drawn with or, if that was metered after
	/// its tone curve, that it was shown with.
	fn exposure(&self) -> Exposure {
		let adapting = self.renderer.adapting.as_ref().expect("it adapts");
		let device = self.renderer.gpu().device();
		let copy = device.create_buffer(&wgpu::BufferDescriptor {
			label: None,
			size: 16,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
		encoder.copy_buffer_to_buffer(adapting.exposure(), 0, &copy, 0, 16);
		self.renderer.gpu().queue().submit([encoder.finish()]);
		copy.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
		device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
		let [times, whole, stops, read] =
			*bytemuck::from_bytes::<[f32; 4]>(&copy.get_mapped_range(..).unwrap());
		assert!((times.log2() - stops).abs() < 1.0e-3 && whole > 0.0);
		Exposure { stops, read }
	}
}

#[derive(Clone, Copy, Debug)]
struct Exposure {
	stops: f32,
	read: f32,
}

/// How far apart two pictures are at most, of 255.
fn apart(a: &[u8], b: &[u8]) -> u8 {
	a.iter()
		.zip(b)
		.map(|(a, b)| a.abs_diff(*b))
		.max()
		.unwrap_or(0)
}

#[test]
fn inside_the_band_no_pixel_changes() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		for stops in [-1.4, 0.0, 1.4] {
			for exposure in [1.0, 0.7] {
				let [with, without] = [Some(NATURAL), None].map(|adaptation| {
					let mut gallery = Gallery::new(&gpu, way, &[stops - f32::log2(exposure)]);
					gallery.add(-6.0, [0.4, 1.5], [-1.0, 0.2, -4.0]);
					gallery.add(5.0, [0.3, 0.4], [1.1, 0.5, -4.0]);
					gallery.apply([Op::SetExposure(exposure)]);
					gallery.adapt(adaptation);
					[0; 3].map(|_| gallery.frame(FRAME))
				});
				assert!(with == without, "{way:?} at {stops} stops");
			}
		}
	}
}

#[test]
fn the_picture_opens_and_closes_as_the_light_asks() {
	let Some(gpu) = gpu() else { return };
	// One, two, and seven stops below the band, and half of one, two, and nine above.
	let cases = [
		(-2.5, 0.8),
		(-3.5, 1.6),
		(-8.5, 5.0),
		(2.0, -0.4),
		(3.5, -0.5),
		(10.5, -0.5),
	];

	for way in WAYS {
		for (stops, wanted) in cases {
			// Beyond this, the tone curve leaves nothing to tell apart.
			if way == Way::Shown && stops > 4.0 {
				continue;
			}

			let mut gallery = Gallery::new(&gpu, way, &[stops]);
			let seen = gallery.frame(FRAME);
			let found = gallery.exposure();
			let close = if way == Way::Light { 0.01 } else { 0.06 };
			assert!(
				(found.stops - wanted).abs() < close,
				"{way:?} {stops}: {found:?}"
			);

			// It is the picture that this exposure would give.
			gallery.adapt(None);
			gallery.apply([Op::SetExposure(found.stops.exp2())]);
			let same = gallery.frame(FRAME);
			assert!(apart(&seen, &same) <= 1, "{way:?} at {stops} stops");
		}
	}
}

#[test]
fn the_first_picture_after_a_cut_is_right() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		let mut gallery = Gallery::new(&gpu, way, &[0.0, -6.0]);
		let bright = gallery.frame(FRAME);
		assert!(gallery.exposure().stops.abs() < 1.0e-6);

		gallery.stand(1, 0.0);
		let dark = gallery.frame(FRAME);
		let stops = gallery.exposure().stops;
		assert!((3.5..3.7).contains(&stops), "{way:?}: {stops}");

		for frame in 0..90 {
			let later = gallery.frame(FRAME);
			assert!(apart(&later, &dark) <= 1, "{way:?}: it settles in {frame}");
		}

		gallery.stand(0, 0.0);
		assert!(gallery.frame(FRAME) == bright, "{way:?}: back in one frame");
		// A frame drawn only for the meter is not one that a game has shown.
		assert_eq!(gallery.renderer.frames(), 93, "{way:?}");
	}
}

#[test]
fn a_cut_can_be_made_by_hand() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		let mut gallery = Gallery::new(&gpu, way, &[0.0]);
		gallery.draw(FRAME);
		gallery.add(-6.0, [40.0, 40.0], [0.0, 0.0, -4.0]);
		gallery.draw(FRAME);
		gallery.draw(FRAME);
		assert!(
			gallery.exposure().stops < 0.5,
			"{way:?}: it only begins to open"
		);
		gallery.renderer.cut();
		gallery.draw(FRAME);
		assert!(gallery.exposure().stops > 3.5, "{way:?}");
	}
}

/// A stick turns a camera by 400 degrees in a second at the very most, and half
/// round is then behind the player. The picture may not jump at any frame rate.
#[test]
fn a_fast_turn_is_no_cut() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		for rate in [15.0, 30.0, 60.0, 144.0] {
			let mut gallery = Gallery::new(&gpu, way, &[0.0]);
			gallery.add(-6.0, [40.0, 40.0], [0.0, 0.0, 5.0]);
			gallery.draw(1.0 / rate);
			let mut last = 0.0;
			let mut degrees = 0.0_f32;

			while degrees < 180.0 {
				degrees += 400.0 / rate;
				gallery.stand(0, degrees.min(180.0));
				gallery.draw(1.0 / rate);
				let stops = gallery.exposure().stops;
				// What one frame can open by, when everything is dark at once: the gap
				// between the boards is black.
				let most = NATURAL.limits[1] * -(-3.0 / 1.5 / rate).exp_m1() + 0.01;
				assert!(stops - last < most, "{way:?} at {rate}: {last} to {stops}");
				last = stops;
			}

			assert!(last < 2.5, "{way:?} at {rate}: {last}");
		}
	}
}

#[test]
fn a_turn_that_is_too_fast_for_a_player_is_a_cut() {
	let Some(gpu) = gpu() else { return };

	// The last frame of these takes as long as a place that loads.
	for seconds in [FRAME, 0.2] {
		let mut gallery = Gallery::new(&gpu, Way::Light, &[0.0]);
		gallery.add(-6.0, [40.0, 40.0], [0.0, 0.0, 5.0]);
		gallery.draw(FRAME);
		gallery.stand(0, 180.0);
		gallery.draw(seconds);
		assert!(gallery.exposure().stops > 3.5, "after {seconds} s");
	}
}

/// How many stops it has opened or closed by after `seconds`, walking from one place
/// into another.
fn after(gpu: &Gpu, way: Way, places: [f32; 2], rate: f32, seconds: f32) -> f32 {
	let mut gallery = Gallery::new(gpu, way, &places[..1]);
	gallery.draw(1.0 / rate);
	let before = gallery.exposure().stops;
	gallery.add(places[1], [40.0, 40.0], [0.0, 0.0, -4.0]);
	// The meter sees it in the frame that shows it first. The next one takes the step,
	// for the one after it.
	gallery.draw(1.0 / rate);
	gallery.draw(1.0 / rate);

	for _ in 0..(seconds * rate).round() as u32 {
		gallery.draw(1.0 / rate);
	}

	gallery.exposure().stops - before
}

#[test]
fn it_takes_as_long_at_any_frame_rate() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		for rate in [20.0, 60.0, 120.0] {
			let opened = |seconds| after(&gpu, way, [0.0, -5.0], rate, seconds) / 2.8;
			let closed = |seconds| after(&gpu, way, [-5.0, 0.0], rate, seconds) / -2.8;
			// Of the dark, 8 bits have only a few steps.
			let bound = if way == Way::Light { 0.005 } else { 0.03 };
			let close = |found: f32, wanted: f32| {
				assert!((found - wanted).abs() < bound, "{way:?} at {rate}: {found}");
			};
			close(opened(0.5), 0.632);
			close(opened(1.5), 0.95);
			close(closed(0.4), 0.95);
		}
	}
}

#[test]
fn neither_the_sun_nor_a_lamp_nor_a_hole_counts_for_much() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		for spot in [-12.0, 3.0, 12.0] {
			let mut gallery = Gallery::new(&gpu, way, &[-4.0]);
			gallery.draw(FRAME);
			let plain = gallery.exposure().stops;
			// A twentieth of the picture, near its middle.
			gallery.add(spot, [0.7, 0.55], [0.3, 0.2, -4.0]);
			gallery.renderer.cut();
			gallery.draw(FRAME);
			let stops = gallery.exposure().stops;
			assert!(
				(stops - plain).abs() < 0.15,
				"{way:?} {spot}: {plain} to {stops}"
			);
		}
	}
}

#[test]
fn a_point_counts_where_the_picture_shows_it() {
	let Some(gpu) = gpu() else { return };
	// Someone in the shade, at the edge of a bright picture.
	let at = [0.55, 0.1, -2.0];
	let read = |point: Option<[f32; 3]>, turned: f32| {
		let mut gallery = Gallery::new(&gpu, Way::Light, &[0.0]);
		gallery.add(-5.0, [0.7, 0.9], at);
		gallery.adapt(Some(Adaptation { point, ..NATURAL }));
		gallery.stand(0, turned);
		gallery.draw(FRAME);
		gallery.exposure().read
	};
	let middle = read(None, 0.0);
	assert!(middle > -1.0, "{middle}");
	let person = read(Some(at), 0.0);
	assert!((-3.5..-1.5).contains(&person), "{person}");

	// Beside the picture, above it, behind the camera, and far behind the person, it
	// counts for nothing.
	for (point, turned) in [
		([4.5, 0.0, -2.0], 0.0),
		([0.0, 4.5, -2.0], 0.0),
		([0.0, 0.0, 2.0], 0.0),
		(at, 40.0),
		(at.map(|part| part * 2.5), 0.0),
	] {
		let without = read(None, turned);
		let with = read(Some(point), turned);
		assert!(
			(with - without).abs() < 0.01,
			"{point:?}: {without} to {with}"
		);
	}
}

/// Somebody half a metre wide walks by two metres away, and covers a third of what
/// the meter looks at most. Without its memory, the exposure would go by 1.1 stops.
#[test]
fn it_does_not_pump_when_somebody_walks_by() {
	let Some(gpu) = gpu() else { return };
	// How bright the place is and who passes, how fast and at how many frames a
	// second, and how far the exposure may go. At a stroll, a little shows.
	let cases = [
		(Way::Light, [-3.5, 1.0], 1.4, 60.0, 0.01),
		(Way::Light, [-3.5, 1.0], 1.4, 20.0, 0.01),
		(Way::Light, [-3.5, 1.0], 0.9, 60.0, 0.2),
		(Way::Light, [-0.9, -6.0], 0.9, 60.0, 0.01),
		(Way::Shown, [-3.5, 1.0], 1.4, 60.0, 0.05),
	];

	// They may come at any time between two pictures that are remembered.
	for ((way, [place, passer], speed, rate, bound), late) in cases
		.into_iter()
		.flat_map(|case| [0.0, 0.08, 0.17].map(|late| (case, late)))
	{
		let mut gallery = Gallery::new(&gpu, way, &[place]);
		let node = gallery.add(passer, [0.5, 2.5], [-2.0, 0.0, -2.0]);
		gallery.draw(1.0 / rate);
		let start = gallery.exposure().stops;
		let mut most = 0.0_f32;
		let mut along = -2.0 - late * speed;

		while along < 2.0 {
			along += speed / rate;
			gallery.apply([Op::SetTransform {
				node,
				transform: Transform::from_translation(along, 0.0, -2.0),
			}]);
			gallery.draw(1.0 / rate);
			most = most.max((gallery.exposure().stops - start).abs());
		}

		assert!(most < bound, "{way:?} {place} at {speed} m/s: {most} stops");
	}
}

/// A bough at arm's length sways across the middle of the picture.
#[test]
fn it_does_not_flicker_with_leaves_in_the_wind() {
	let Some(gpu) = gpu() else { return };
	let mut gallery = Gallery::new(&gpu, Way::Light, &[-0.9]);
	let leaves: Vec<_> = (0_u8..24)
		.map(|leaf| {
			let (across, down) = (f32::from(leaf % 6), f32::from(leaf / 6));
			let at = [across * 0.3 - 0.75, down * 0.25 - 0.4, -1.5];
			(
				gallery.add(-6.0, [0.12, 0.08], at),
				at,
				f32::from(leaf) * 0.7,
			)
		})
		.collect();
	(0..60).for_each(|_| gallery.draw(FRAME));
	let mut range = [f32::MAX, f32::MIN];

	for frame in 0_u8..240 {
		let time = f32::from(frame) * FRAME;
		gallery.apply(leaves.iter().map(|&(node, [x, y, z], phase)| {
			let sway = 0.12 * (time * 5.0 + phase).sin();
			Op::SetTransform {
				node,
				transform: Transform::from_translation(x + sway, y + sway * 0.3, z),
			}
		}));
		gallery.draw(FRAME);
		let stops = gallery.exposure().stops;
		range = [range[0].min(stops), range[1].max(stops)];
	}

	let [least, most] = range;
	assert!(most - least < 0.05, "{least} to {most}");
}

/// What it doesn't notice in passing counts when it stays.
#[test]
fn somebody_who_stays_counts() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		let mut gallery = Gallery::new(&gpu, way, &[-0.9]);
		(0..60).for_each(|_| gallery.draw(FRAME));
		gallery.add(-6.0, [0.9, 2.5], [0.0, 0.0, -2.0]);
		let mut after = |frames: u32| {
			(0..frames).for_each(|_| gallery.draw(FRAME));
			gallery.exposure().stops
		};
		let [soon, later, then] = [after(30), after(150), after(60)];
		assert!(soon == 0.0, "{way:?}: {soon}");
		assert!(later > 0.8, "{way:?}: {later}");
		assert!((then - later).abs() < 0.05, "{way:?}: {later} to {then}");
	}
}

#[test]
fn a_still_scene_asks_for_frames_until_it_has_arrived() {
	let Some(gpu) = gpu() else { return };

	for way in WAYS {
		let mut gallery = Gallery::new(&gpu, way, &[0.0]);
		gallery.draw(FRAME);
		gallery.add(-6.0, [40.0, 40.0], [0.0, 0.0, -4.0]);
		let mut frames = 0;

		while gallery.renderer.world().needs_frame() {
			gallery.draw(0.05);
			frames += 1;
			assert!(frames < 200, "{way:?}: it never stops");
		}

		let there = gallery.exposure().stops;
		assert!(
			(there - 3.6).abs() < 0.06,
			"{way:?} after {frames}: {there}"
		);
		assert!((100..130).contains(&frames), "{way:?}: {frames}");
	}
}

/// What it has is dropped with the setting, and without the setting nothing is made.
#[test]
fn it_is_there_only_while_it_is_asked_for() {
	let Some(gpu) = gpu() else { return };
	let mut gallery = Gallery::new(&gpu, Way::Shown, &[-4.0]);
	gallery.adapt(None);
	gallery.draw(FRAME);
	assert!(gallery.renderer.adapting.is_none());
	gallery.adapt(Some(NATURAL));
	gallery.draw(FRAME);
	assert!(gallery.renderer.adapting.is_some());

	// What shows through a picture would not be metered.
	gallery.apply([Op::SetBackdrop(Backdrop::Transparent)]);
	gallery.draw(FRAME);
	assert!(gallery.renderer.adapting.is_none());
}

#[test]
fn a_point_is_found_in_the_picture() {
	let view = ViewParams {
		view: Mat4::IDENTITY,
		projection: glam::camera::rh::proj::directx::perspective(
			std::f32::consts::FRAC_PI_2,
			2.0,
			0.1,
			50.0,
		),
		viewport: [0.0, 0.0, 200.0, 100.0],
	};
	let at = |point| {
		point_in(
			&Adaptation {
				point: Some(point),
				..NATURAL
			},
			&view,
		)
	};
	let (place, counts) = at([1.0, 0.5, -1.0]);
	assert!((place - glam::Vec2::new(0.75, 0.25)).length() < 1.0e-5 && counts == 0.5);
	assert!(at([0.0, 0.0, 1.0]).1 == 0.0, "it is behind the camera");
	// A metre fills three eighths of the height, and then a quarter.
	let half = at([0.0, 0.0, -4.0 / 3.0]).1;
	assert!((half - 0.25).abs() < 1.0e-5, "{half}");
	assert!(at([0.0, 0.0, -2.0]).1 < 1.0e-5);
}
