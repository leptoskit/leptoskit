//! Draws things that touch, and checks how much light reaches where they do.
//! Machines with no GPU adapter, or one without HDR post-processing, skip these
//! tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;

use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec2;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::glam::camera::rh::proj::directx::perspective;
use leptoskit_3d::glam::camera::rh::view::look_at_mat3;
use leptoskit_3d::glam::camera::rh::view::look_at_mat4;
use leptoskit_3d::water::Water;
use leptoskit_3d::*;
use support::card::linear;
use support::fixture;

const WIDTH: u32 = 512;
const HEIGHT: u32 = 384;
const FIELD_OF_VIEW: f32 = 0.7;
const SECONDS: f32 = 1.0 / 60.0;
const PASSES: [&str; 4] = ["depth_first", "contact_far", "contact_near", "contact_even"];

const NATURAL: ContactShadows = ContactShadows::natural();
/// The passes run, and find nothing.
const NONE_FOUND: ContactShadows = ContactShadows { sky: 0.0, sun: 0.0 };

/// Light from all sides, and none from the sun.
const SKY: Light = Light {
	direction: [0.0, -1.0, 0.0],
	color: [1.0; 3],
	intensity: 0.0,
	ambient: 1.0,
	shadow: 0.0,
	camera_space: false,
};

fn gpu() -> Option<&'static Gpu> {
	support::card::gpu().filter(|gpu| {
		let caps = gpu.capabilities();
		caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render
	})
}

fn grey() -> ProceduralMaterial {
	ProceduralMaterial::new()
		.base_color([0.4, 0.4, 0.4, 1.0])
		.roughness(1.0)
}

/// Bytes of RGBA, row by row.
type Picture = Vec<u8>;

struct Scene {
	renderer: Renderer,
	eye: Vec3,
	at: Vec3,
	nodes: u32,
}

impl Scene {
	/// Bare ground in `light`, seen from `eye`.
	fn new(gpu: &Gpu, light: Light, eye: [f32; 3], at: [f32; 3]) -> Self {
		let mut scene = Self {
			renderer: Renderer::new(gpu),
			eye: eye.into(),
			at: at.into(),
			nodes: 0,
		};
		scene.apply([
			Op::SetLight(light),
			Op::SetBackdrop(Backdrop::Color([0.5, 0.5, 0.5, 1.0])),
		]);
		scene.add(&Asset::plane(12.0, 12.0, 1, grey()), Transform::IDENTITY);
		scene.look();
		scene
	}

	fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.renderer.world_mut().apply(ops);
	}

	fn look(&mut self) {
		let turned = look_at_mat3(self.eye, self.at, Vec3::Y).transpose();
		let transform = Transform::from_translation(self.eye.x, self.eye.y, self.eye.z)
			.with_rotation(Quat::from_mat3(&turned).to_array());
		self.apply([Op::SetCamera {
			transform,
			fov_y: FIELD_OF_VIEW,
			near: 0.05,
			far: 60.0,
		}]);
	}

	fn add(&mut self, asset: &Asset, transform: Transform) -> NodeId {
		self.nodes += 1;
		let (node, id) = (NodeId(self.nodes), AssetId(self.nodes));
		self.apply([
			Op::LoadAsset {
				asset: id,
				path: format!("models/{}.glb", id.0),
			},
			Op::Spawn {
				node,
				asset: Some(id),
				parent: None,
			},
			Op::SetTransform { node, transform },
		]);
		let world = self.renderer.world_mut();
		world.take_loads();
		world.asset_loaded(id, Ok(Arc::new(asset.clone())));
		node
	}

	/// A block of this size around `middle`.
	fn block(&mut self, size: [f32; 3], [x, y, z]: [f32; 3]) -> NodeId {
		let place = Transform::from_translation(x, y, z);
		self.add(&Asset::box_mesh(size, grey()), place)
	}

	fn close_things(&mut self, contact_shadows: Option<ContactShadows>) {
		self.post(PostProcessConfig {
			contact_shadows,
			..smooth()
		});
	}

	fn post(&mut self, config: PostProcessConfig) {
		self.apply([Op::SetPostProcess(config)]);
	}

	/// The finished picture.
	fn draw(&mut self, contact_shadows: Option<ContactShadows>) -> Picture {
		self.close_things(contact_shadows);
		self.finished()
	}

	fn finished(&mut self) -> Picture {
		self.renderer.advance(0.0);
		self.renderer.render_to_rgba(WIDTH, HEIGHT).unwrap()
	}

	/// The next frame, whatever it's mixed with.
	fn next(&mut self, water: Option<&mut Water>) -> Picture {
		let texture = self.renderer.offscreen(WIDTH, HEIGHT).unwrap();
		let color = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&color, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT);
		self.renderer.advance(SECONDS);

		match water {
			Some(water) => self.renderer.render_with_water(&target, water),
			None => self.renderer.render(&target),
		}
		.unwrap();
		self.renderer.read_back(&texture).unwrap()
	}

	/// What share of its light each pixel keeps with contact shadows.
	fn shares(&mut self, contact_shadows: ContactShadows) -> Shares {
		let without = self.draw(None);
		let with = self.draw(Some(contact_shadows));
		assert!(self.has_passes());
		self.shares_of(&with, &without)
	}

	fn shares_of(&self, with: &[u8], without: &[u8]) -> Shares {
		let shares = with.iter().zip(without).step_by(4);
		Shares {
			shares: shares
				.map(|(with, without)| light(*with) / light(*without))
				.collect(),
			to_picture: perspective(FIELD_OF_VIEW, WIDTH as f32 / HEIGHT as f32, 0.05, 60.0)
				* look_at_mat4(self.eye, self.at, Vec3::Y),
		}
	}

	fn has_passes(&self) -> bool {
		let passes = &self.renderer.last_frame_profile().pass_names;
		let found = PASSES.map(|name| passes.iter().any(|pass| pass == name));
		assert!(found == [true; 4] || found == [false; 4], "{passes:?}");
		found[0]
	}
}

/// Frames mixed over time, with a curve that can be undone.
fn smooth() -> PostProcessConfig {
	PostProcessConfig {
		hdr: true,
		tonemap: ToneMapper::Reinhard,
		anti_aliasing: AntiAliasing::OverTime,
		..PostProcessConfig::default()
	}
}

/// The light that Reinhard's curve made a byte of.
fn light(byte: u8) -> f32 {
	let shown = linear(byte);
	shown / (1.0 - shown).max(0.01)
}

/// What share of its light each pixel keeps, and where places are in the picture.
struct Shares {
	shares: Vec<f32>,
	to_picture: Mat4,
}

impl Shares {
	fn pixel(&self, place: [f32; 3]) -> [i32; 2] {
		let across = self.to_picture.project_point3(place.into()).truncate();
		let pixel = (across * Vec2::new(0.5, -0.5) + 0.5) * Vec2::new(WIDTH as f32, HEIGHT as f32);
		[pixel.x as i32, pixel.y as i32]
	}

	fn has(&self, place: [f32; 3]) -> bool {
		let [x, y] = self.pixel(place);
		(0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y)
	}

	fn at(&self, place: [f32; 3]) -> f32 {
		self.beside(place, 0)
	}

	/// The share `right` pixels to the right of a place.
	fn beside(&self, place: [f32; 3], right: i32) -> f32 {
		let [x, y] = self.pixel(place);
		let x = x + right;
		assert!((0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y));
		self.shares[(y * WIDTH as i32 + x) as usize]
	}
}

/// How much of the sky a surface sees that a wall stands on at `distance`, if only
/// what is within `reach` counts.
fn sky_beside_a_wall(distance: f32, reach: f32) -> f32 {
	let share = (distance / reach).min(1.0);
	1.0 - (share.acos() - share * (1.0 - share * share).sqrt()) / std::f32::consts::PI
}

/// A block of a `size` around its `middle`.
#[derive(Clone, Copy)]
struct Block {
	size: [f32; 3],
	middle: [f32; 3],
}

impl Block {
	/// How far a ray goes until it meets this.
	fn before(self, from: Vec3, way: Vec3) -> Option<f32> {
		let (middle, half) = (Vec3::from(self.middle), Vec3::from(self.size) * 0.5);
		let one = (middle - half - from) / way;
		let other = (middle + half - from) / way;
		let (enters, leaves) = (one.min(other).max_element(), one.max(other).min_element());
		(enters <= leaves && leaves > 0.0).then_some(enters.max(0.0))
	}
}

/// How much of an even sky level ground gets at a `place`, if only what is within
/// `reach` counts: rays go everywhere, as many as the light from there counts for.
fn sky_between(blocks: &[Block], place: Vec3, reach: f32) -> f32 {
	const AROUND: usize = 90;
	const RINGS: usize = 30;

	let is_open = |ray: usize| {
		let turn = ((ray % AROUND) as f32 + 0.5) / AROUND as f32 * std::f32::consts::TAU;
		let square = ((ray / AROUND) as f32 + 0.5) / RINGS as f32;
		let out = Vec2::from_angle(turn) * square.sqrt();
		let way = Vec3::new(out.x, (1.0 - square).sqrt(), out.y);
		blocks
			.iter()
			.filter_map(|block| block.before(place, way))
			.all(|distance| distance > reach)
	};
	let open = (0..AROUND * RINGS).filter(|ray| is_open(*ray)).count();
	open as f32 / (AROUND * RINGS) as f32
}

/// How far two pictures are apart on average, by their squares, out of 255.
fn apart(one: &[u8], other: &[u8]) -> f32 {
	let squares = one
		.iter()
		.zip(other)
		.map(|(a, b)| (f32::from(*a) - f32::from(*b)).powi(2));
	(squares.sum::<f32>() / one.len() as f32).sqrt()
}

#[test]
fn a_corner_gets_as_much_of_the_sky_as_it_sees() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.4, 1.3, 1.6], [0.0, 0.3, -0.4]);
	scene.block([4.0, 2.0, 0.2], [0.0, 1.0, -0.6]);
	let shares = scene.shares(NATURAL);

	for distance in [0.02, 0.1, 0.2, 0.3, 0.4, 0.6, 0.8] {
		let wanted = sky_beside_a_wall(distance, NATURAL.sky);

		for (what, found) in [
			("the ground", shares.at([0.0, 0.0, distance - 0.5])),
			("the wall", shares.at([0.1, distance, -0.5])),
		] {
			println!("{what} at {distance}: {found} of {wanted}");
			assert!(
				(found - wanted).abs() < 0.1,
				"{what} at {distance}: {found} is not {wanted}"
			);
		}
	}
}

/// Whether one of these `blocks` is between an `eye` and a `place`.
fn is_hidden(blocks: &[Block], eye: Vec3, place: Vec3) -> bool {
	/// The rest of the way is what the place itself lies on.
	const NEARLY_THERE: f32 = 0.99;

	blocks
		.iter()
		.filter_map(|block| block.before(eye, place - eye))
		.any(|share| share < NEARLY_THERE)
}

/// Checks how much of the sky level surfaces beside, under, and on `blocks` get, at
/// all `places` that one of the `eyes` sees.
fn check_what_gets_between(blocks: &[Block], places: &[Vec3], eyes: &[[f32; 3]], middle: [f32; 3]) {
	const NEAR_ENOUGH: f32 = 0.12;

	let Some(gpu) = gpu() else { return };

	for eye in eyes {
		let mut scene = Scene::new(gpu, SKY, *eye, middle);

		for block in blocks {
			scene.block(block.size, block.middle);
		}

		let shares = scene.shares(NATURAL);
		let seen: Vec<_> = places
			.iter()
			.filter(|place| !is_hidden(blocks, scene.eye, **place))
			.filter(|place| shares.has(place.to_array()))
			.collect();
		assert!(seen.len() > places.len() / 2, "{eye:?} sees too little");

		for place in seen {
			let found = shares.at(place.to_array());
			let wanted = sky_between(blocks, *place, NATURAL.sky);
			let off = (found - wanted).abs();
			assert!(
				off < NEAR_ENOUGH,
				"from {eye:?} at {place}: {found} is not {wanted}"
			);
		}
	}
}

/// The light comes in from behind and from both sides, though all that the picture
/// shows of a goat is her flank, with the ground behind it.
#[test]
fn light_gets_under_a_belly() {
	let body = Block {
		size: [0.9, 0.3, 0.25],
		middle: [0.0, 0.48, 0.0],
	};

	let tenths = |steps: std::ops::RangeInclusive<i16>| steps.map(|step| f32::from(step) / 10.0);
	let across = tenths(0..=10).map(|right| Vec3::X * right);
	let along = tenths(-10..=10).map(|before| Vec3::Z * before);
	let places: Vec<_> = across.chain(along).collect();

	let eyes = [[0.0, 0.48, 2.0], [0.0, 1.0, 2.0], [0.0, 1.5, 1.5]];
	check_what_gets_between(&[body], &places, &eyes, [0.0, 0.3, 0.0]);
}

#[test]
fn hands_get_as_much_of_the_sky_as_a_parcel_leaves_them() {
	/// How far each hand is from the middle.
	const ASIDE: f32 = 0.055;
	/// From just before the parcel, along a palm and its wrist.
	const PALM: [f32; 6] = [0.06, 0.08, 0.1, 0.13, 0.16, 0.19];

	let hand = |aside| Block {
		size: [0.08, 0.03, 0.26],
		middle: [aside, 0.985, 0.08],
	};
	let parcel = Block {
		size: [0.2, 0.05, 0.1],
		middle: [0.0, 1.025, 0.0],
	};

	let blocks = [parcel, hand(-ASIDE), hand(ASIDE)];
	let places = PALM.map(|along| Vec3::new(ASIDE, 1.0, along));
	let eyes = [[0.0, 1.2, 0.26], [0.0, 1.12, 0.3], [0.15, 1.2, 0.24]];
	check_what_gets_between(&blocks, &places, &eyes, [0.0, 1.0, 0.04]);
}

/// Seen flat, ground goes away from the viewer more steeply than most walls.
#[test]
fn bare_ground_keeps_its_light_however_flat_it_is_seen() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.0, 1.4, 5.8], [0.0, 0.0, 0.8]);
	let shares = scene.shares(NATURAL);

	for away in [2.0, 4.0, 6.0, 8.0, 10.0] {
		let place = [0.0, 0.0, 5.8 - away];
		let least = (-60..60)
			.map(|right| shares.beside(place, right))
			.fold(1.0, f32::min);
		assert!(least > 0.98, "it keeps {least} at {away} m");
	}
}

#[test]
fn a_shorter_reach_shades_less_of_the_ground() {
	const SHORT: f32 = 0.15;

	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.4, 1.3, 1.6], [0.0, 0.3, -0.4]);
	scene.block([4.0, 2.0, 0.2], [0.0, 1.0, -0.6]);
	let shares = scene.shares(ContactShadows {
		sky: SHORT,
		..NATURAL
	});
	assert!(shares.at([0.0, 0.0, -0.48]) < 0.7);
	assert!(shares.at([0.0, 0.0, -0.48 + SHORT]) > 0.97);
}

/// The dark rim that shade in screen space is known for.
#[test]
fn nothing_far_behind_a_thing_gets_a_rim() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.0, 1.0, 2.5], [0.0, 0.8, 0.0]);
	scene.block([0.3, 1.6, 0.3], [0.0, 0.8, 0.0]);
	scene.block([8.0, 4.0, 0.2], [0.0, 2.0, -1.6]);
	let shares = scene.shares(NATURAL);
	let edge = [0.15, 1.0, 0.15];
	let mut least = 1.0_f32;

	for right in 2..30 {
		least = least.min(shares.beside(edge, right));
	}

	assert!(least > 0.97, "the wall behind it keeps {least}");
	let own = shares.beside(edge, -3);
	assert!(own > 0.97, "it keeps {own} at its own edge");
	let foot = shares.at([0.0, 0.0, 0.17]);
	assert!(foot < 0.7, "the ground at its foot keeps {foot}");
}

/// A leaf or a strand of hair hides little, though nobody can see how thick it is.
#[test]
fn a_twig_before_a_wall_casts_no_slab() {
	const WIDE: f32 = 0.02;

	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.0, 1.0, 2.0], [0.0, 1.0, 0.0]);
	scene.block([8.0, 4.0, 0.2], [0.0, 1.0, -0.1]);
	scene.block([WIDE, 4.0, WIDE], [0.0, 1.0, 0.2]);
	let shares = scene.shares(NATURAL);

	for (x, least) in [(0.1, 0.9), (0.15, 0.95), (0.2, 0.97)] {
		let share = shares.at([x, 1.0, 0.0]);
		assert!(share > least, "the wall keeps {share} at {x}");
	}
}

#[test]
fn a_pebble_hides_the_sun_right_beside_it() {
	const SIDE: f32 = 0.04;

	let Some(gpu) = gpu() else { return };
	let sun = Light {
		direction: [0.866, -0.5, 0.0],
		intensity: 2.0,
		ambient: 0.0,
		..SKY
	};
	// Without shadow maps, so that this is all there is.
	let mut scene = Scene::new(gpu, sun, [0.0, 0.5, 0.5], [0.0, 0.0, 0.0]);
	scene.block([SIDE; 3], [0.0, SIDE / 2.0, 0.0]);
	let shares = scene.shares(NATURAL);
	let behind = shares.at([0.045, 0.0, 0.0]);
	assert!(behind < 0.2, "{behind} of the sun reaches its shade");

	for x in [-0.15, -0.05, 0.12, 0.2] {
		let share = shares.at([x, 0.0, 0.0]);
		assert!(share > 0.97, "{share} of the sun reaches {x}");
	}

	let blind = scene.shares(ContactShadows {
		sun: 0.0,
		..NATURAL
	});
	assert!(blind.at([0.045, 0.0, 0.0]) > 0.97);
}

/// The sun's own light isn't what is close to a surface keeps from it.
#[test]
fn what_is_close_leaves_the_sun_alone() {
	let Some(gpu) = gpu() else { return };
	let sun = Light {
		direction: [0.0, -1.0, -0.3],
		intensity: 2.0,
		ambient: 0.0,
		..SKY
	};
	let mut scene = Scene::new(gpu, sun, [0.4, 1.3, 1.6], [0.0, 0.3, -0.4]);
	scene.block([4.0, 2.0, 0.2], [0.0, 1.0, -0.6]);
	let shares = scene.shares(NATURAL);

	for distance in [0.02, 0.1, 0.3] {
		let share = shares.at([0.0, 0.0, distance - 0.5]);
		assert!(
			share > 0.97,
			"{share} of the sun reaches the ground at {distance}"
		);
	}
}

/// Every kind of thing that is drawn over its own depth.
fn things() -> Vec<(&'static str, Asset, Transform)> {
	let glb = |bytes: &[u8]| Asset::from_slice(bytes).unwrap();
	let place = Transform::from_translation(0.0, 0.5, 0.0);
	// Edges that lie in the ground could go either way.
	let standing = Transform::from_translation(0.0, 0.02, 0.0);
	let lean = place.with_rotation(Quat::from_euler(glam::EulerRot::XYZ, 0.9, 0.4, 0.2).to_array());
	let mirrored = |place: Transform| Transform {
		scale: [-1.0, 1.0, 1.0],
		..place
	};
	let lace = fixture::cutout_card(1.2, 64, |column, row| (column / 3 + row / 5) % 2 == 0);

	vec![
		("a block", glb(&fixture::lit_cube()), lean),
		(
			"a mirrored block",
			glb(&fixture::lit_cube()),
			mirrored(lean),
		),
		("a ball", glb(&fixture::lit_sphere(48, None)), place),
		("a body", glb(&fixture::character(8)), standing),
		(
			"a mirrored body",
			glb(&fixture::character(8)),
			mirrored(standing),
		),
		(
			"a ball with bumps",
			glb(&fixture::bumpy_sphere(7, None)),
			place,
		),
		("lace", glb(&lace), lean),
		(
			"quads that vertices cut out",
			glb(&fixture::masked_quads()),
			lean,
		),
		("a sheet with two sides", glb(&fixture::open_sheet()), lean),
		(
			"glass",
			glb(&fixture::unlit_cube([0.2, 0.4, 0.8, 0.5], true)),
			lean,
		),
		(
			"a body with a head of glass",
			glb(&fixture::rig()),
			standing,
		),
	]
}

/// The depth that is drawn first comes from another shader. If that puts any pixel
/// nearer than the scene does, the pixel is missing.
#[test]
fn drawing_the_depth_first_loses_no_pixel() {
	const CLOSE: u8 = 3;

	let Some(gpu) = gpu() else { return };
	let light = Light {
		direction: [-0.4, -1.0, -0.6],
		intensity: 1.0,
		..SKY
	};

	for (name, asset, place) in things() {
		let [without, with] = [None, Some(NONE_FOUND)].map(|contact_shadows| {
			let mut scene = Scene::new(gpu, light, [0.3, 1.2, 2.4], [0.0, 0.6, 0.0]);
			let node = scene.add(&asset, place);
			let shape = |target: &str| Op::SetMorphWeight {
				node,
				part: None,
				target: target.to_owned(),
				weight: 0.7,
			};
			scene.apply([
				Op::Play {
					node,
					play: Play::new("sway"),
				},
				shape("bump0"),
				shape("wide"),
			]);
			scene.close_things(contact_shadows);

			// Each of them has another place in every pixel, and no past.
			(0..6)
				.map(|frame| {
					scene.eye.x += 0.01;
					scene.look();
					scene.renderer.cut();
					let picture = scene.next(None);
					assert_eq!(
						scene.has_passes(),
						contact_shadows.is_some(),
						"{name}, {frame}"
					);
					picture
				})
				.collect::<Vec<_>>()
		});

		for (without, with) in without.iter().zip(with) {
			let off = without
				.iter()
				.zip(&with)
				.filter(|(a, b)| a.abs_diff(**b) > CLOSE);
			assert_eq!(off.count(), 0, "bytes of {name} are off");
		}
	}
}

#[test]
fn pictures_that_cannot_have_them_stay_as_they_are() {
	let Some(gpu) = gpu() else { return };
	let style = |shading| {
		Op::SetStyle(Style {
			shading,
			..Style::default()
		})
	};
	let cases: [(&str, Vec<Op>, PostProcessConfig); 5] = [
		(
			"four samples",
			vec![],
			PostProcessConfig {
				anti_aliasing: AntiAliasing::Samples,
				..smooth()
			},
		),
		("no post-processing", vec![], PostProcessConfig::default()),
		(
			"toon",
			vec![style(Shading::Toon(Toon::default()))],
			smooth(),
		),
		(
			"print",
			vec![style(Shading::Print(Print::default()))],
			smooth(),
		),
		(
			"a backdrop that shows through",
			vec![Op::SetBackdrop(Backdrop::Transparent)],
			smooth(),
		),
	];

	for (name, ops, config) in cases {
		let [with, without] = [Some(NATURAL), None].map(|contact_shadows| {
			let mut scene = Scene::new(gpu, SKY, [0.4, 1.3, 1.6], [0.0, 0.3, -0.4]);
			scene.block([0.4; 3], [0.0, 0.2, 0.0]);
			scene.apply(ops.clone());
			scene.post(PostProcessConfig {
				contact_shadows,
				..config
			});
			let picture = scene.finished();
			assert!(!scene.has_passes(), "{name}");
			picture
		});
		assert_eq!(apart(&with, &without), 0.0, "{name}");
	}
}

/// Whatever was found before goes with the setting, and comes back as it was.
#[test]
fn turned_off_they_leave_nothing_behind() {
	let Some(gpu) = gpu() else { return };
	let mut scene = Scene::new(gpu, SKY, [0.4, 1.3, 1.6], [0.0, 0.3, -0.4]);
	scene.block([0.4; 3], [0.0, 0.2, 0.0]);
	let bare = scene.draw(None);
	let shaded = scene.draw(Some(NATURAL));
	assert!(apart(&bare, &shaded) > 2.0);
	assert_eq!(apart(&scene.draw(None), &bare), 0.0);
	assert!(!scene.has_passes());
	let again = apart(&scene.draw(Some(NATURAL)), &shaded);
	assert!(again < 0.5, "{again} from what it was");
}

/// Every frame looks elsewhere and finds a little more or less shade. What it goes on
/// from has to hold that still, and to stay with what is seen.
#[test]
fn shade_stays_where_it_is_as_the_camera_goes_by() {
	const FRAMES: u32 = 40;
	const STEP: f32 = 0.008;

	let Some(gpu) = gpu() else { return };
	// How much changes in one frame, how far that is from a finished picture, and that.
	let [bare, shaded] = [None, Some(NATURAL)].map(|contact_shadows| {
		let mut scene = Scene::new(gpu, SKY, [0.0, 1.3, 1.6], [-0.2, 0.3, -0.4]);
		scene.block([4.0, 2.0, 0.2], [0.0, 1.0, -0.6]);
		scene.block([0.3; 3], [0.0, 0.15, 0.0]);
		scene.close_things(contact_shadows);

		for _ in 0..FRAMES {
			scene.eye.x += STEP;
			scene.at.x += STEP;
			scene.look();
			scene.next(None);
		}

		let [last, now] = [(); 2].map(|()| scene.next(None));
		let finished = scene.finished();
		(apart(&last, &now), apart(&now, &finished), finished)
	});
	let shade = apart(&bare.2, &shaded.2);
	let swims = shaded.0 / shade;
	assert!(swims < 0.033, "{swims} of the shade changes in one frame");
	let lags = (shaded.1 - bare.1) / shade;
	assert!(lags < 0.09, "{lags} of the shade isn't where it belongs");
}

/// Water draws the scene a second time, from under its surface. What the camera's own
/// pixels found is not for that picture.
#[test]
fn a_reflection_keeps_all_of_its_light() {
	let Some(gpu) = gpu() else { return };
	// It looks straight at the wall, which is as far away everywhere. So any texel of what
	// was found for it would do for its reflection, and the corner is dark.
	let mut scene = Scene::new(gpu, SKY, [0.0, 0.5, 2.5], [0.0, 0.5, 0.0]);
	scene.apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::from_translation(0.0, -40.0, 0.0),
	}]);
	scene.block([8.0, 4.0, 0.2], [0.0, 0.0, -0.6]);
	scene.block([0.2, 4.0, 1.0], [-0.83, 0.0, 0.0]);

	let sky = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("a black sky"),
		size: wgpu::Extent3d::default(),
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING,
		view_formats: &[],
	});
	let sky = sky.create_view(&wgpu::TextureViewDescriptor::default());
	let [without, with] = [None, Some(NATURAL)].map(|contact_shadows| {
		scene.close_things(contact_shadows);
		scene.renderer.cut();
		let mut water = Water::new(&sky);
		water.set_level(0.0);
		let mut picture = Picture::new();

		for _ in 0..20 {
			picture = scene.next(Some(&mut water));
		}

		assert_eq!(scene.has_passes(), contact_shadows.is_some());
		picture
	});
	let shares = scene.shares_of(&with, &without);
	let corner = shares.at([-0.7, 0.4, -0.5]);
	assert!(corner < 0.7, "the corner keeps {corner}");

	for column in 0..14 {
		let x = -0.7 + 0.1 * column as f32;
		let mirrored = shares.at([x, -0.2, -0.5]);
		assert!(mirrored > 0.95, "the reflection keeps {mirrored} at {x}");
	}
}

/// A thing that a ray can meet.
#[derive(Clone, Copy)]
enum Shape {
	/// Where its middle is, and its radius.
	Ball(Vec3, f32),
	Block(Block),
}

impl Shape {
	/// How far a ray goes until it meets this.
	fn before(self, from: Vec3, way: Vec3) -> Option<f32> {
		match self {
			Self::Block(block) => block.before(from, way),
			Self::Ball(middle, radius) => {
				let to = middle - from;
				let along = to.dot(way);
				let inside = radius * radius - to.length_squared() + along * along;
				(inside >= 0.0 && along > 0.0).then(|| along - inside.sqrt())
			}
		}
	}

	/// Which way its surface faces at a `place` on it.
	fn normal(self, place: Vec3) -> Vec3 {
		match self {
			Self::Ball(middle, _) => (place - middle).normalize(),
			Self::Block(block) => {
				let out = (place - Vec3::from(block.middle)) / Vec3::from(block.size);
				let axis = Vec3::AXES[out.abs().max_position()];
				axis * out.dot(axis).signum()
			}
		}
	}

	fn drawn(self, material: ProceduralMaterial) -> (Asset, Vec3) {
		match self {
			Self::Ball(middle, radius) => (Asset::sphere(radius, 128, 96, material), middle),
			Self::Block(block) => (
				Asset::box_mesh(block.size, material),
				Vec3::from(block.middle),
			),
		}
	}
}

/// Which of these a ray meets first, and how far away.
fn first_before(shapes: &[Shape], from: Vec3, way: Vec3) -> Option<(usize, f32)> {
	shapes
		.iter()
		.enumerate()
		.filter_map(|(which, shape)| Some((which, shape.before(from, way)?)))
		.min_by(|one, other| one.1.total_cmp(&other.1))
}

/// How much of what a `place` on metal mirrors `to_eye` comes from beyond the reach of
/// contact shadows. The rays go where little mirrors of the same roughness send them.
fn mirrored_by_rays(
	others: &[Shape],
	place: Vec3,
	normal: Vec3,
	to_eye: Vec3,
	roughness: f32,
) -> f32 {
	const RAYS: u32 = 144;
	const GOLDEN_ANGLE: f32 = 2.399_963;

	let spread = roughness.powi(4);
	let turned = Quat::from_rotation_arc(Vec3::Z, normal);
	let (mut open, mut all) = (0.0, 0.0);

	for ray in 0..RAYS {
		let part = (ray as f32 + 0.5) / RAYS as f32;
		let up = ((1.0 - part) / (1.0 + (spread - 1.0) * part)).sqrt();
		let around = Vec2::from_angle(ray as f32 * GOLDEN_ANGLE) * (1.0 - up * up).sqrt();
		let mirror = turned * around.extend(up);
		let way = (-to_eye).reflect(mirror);
		let rises = way.dot(normal);

		if rises <= 0.0 {
			continue;
		}

		let unshaded = rises / (rises + (spread + (1.0 - spread) * rises * rises).sqrt());
		let weight = unshaded * mirror.dot(to_eye) / up;
		all += weight;

		if first_before(others, place, way).is_none_or(|(_, distance)| distance > NATURAL.sky) {
			open += weight;
		}
	}

	open / all
}

/// Metal things on level metal ground, with the same sky all around.
struct Mirrors {
	name: &'static str,
	things: Vec<Shape>,
	eye: [f32; 3],
	at: [f32; 3],
}

/// How much of what it mirrors gets to one pixel.
struct Mirrored {
	found: f32,
	wanted: f32,
}

impl Mirrors {
	/// A chin above a neck, a wall behind, things that touch, and an eye between its lids.
	fn all() -> [Self; 4] {
		let ball = |middle: [f32; 3], radius| Shape::Ball(middle.into(), radius);
		let block = |size, middle| Shape::Block(Block { size, middle });
		[
			Self {
				name: "a chin",
				things: vec![
					ball([0.0, 1.0, 0.0], 0.09),
					block([0.12, 0.5, 0.1], [0.0, 0.8, -0.1]),
				],
				eye: [0.06, 0.8, 0.44],
				at: [0.0, 0.93, 0.0],
			},
			Self {
				name: "a wall",
				things: vec![block([3.0, 0.5, 0.2], [0.0, 0.25, -0.6])],
				eye: [0.2, 0.7, 1.7],
				at: [0.0, 0.1, -0.2],
			},
			Self {
				name: "balls",
				things: vec![
					ball([-0.1, 0.12, 0.0], 0.12),
					ball([0.15, 0.1, 0.05], 0.1),
					ball([0.0, 0.07, 0.25], 0.07),
				],
				eye: [0.13, 0.35, 0.8],
				at: [0.0, 0.08, 0.05],
			},
			Self {
				name: "an eye",
				things: vec![
					ball([0.0, 1.0, 0.0], 0.012),
					block([0.06, 0.012, 0.03], [0.0, 1.0125, 0.0]),
					block([0.06, 0.012, 0.03], [0.0, 0.987, -0.001]),
				],
				eye: [0.01, 1.006, 0.08],
				at: [0.0, 1.0, 0.0],
			},
		]
	}

	/// What gets to the pixels that aren't at an edge, for metal of a `roughness`.
	fn seen(&self, gpu: &Gpu, roughness: f32) -> Vec<Mirrored> {
		const EVERY: usize = 6;
		const AT_AN_EDGE: f32 = 3.0;

		let ground = Shape::Block(Block {
			size: [12.0, 1.0, 12.0],
			middle: [0.0, -0.4995, 0.0],
		});
		let shapes: Vec<_> = self.things.iter().copied().chain([ground]).collect();
		let mut scene = Scene::new(gpu, SKY, self.eye, self.at);
		let sky = HdrImage {
			width: 16,
			height: 8,
			pixels: vec![[0.8, 0.8, 0.8, 1.0]; 16 * 8],
		};
		scene.renderer.bake_and_set_environment(&sky, 16).unwrap();

		for shape in &shapes {
			let (asset, middle) = shape.drawn(grey().metallic(1.0).roughness(roughness));
			scene.add(
				&asset,
				Transform::from_translation(middle.x, middle.y, middle.z),
			);
		}

		let found = scene.shares(NATURAL).shares;
		let turned = look_at_mat3(scene.eye, scene.at, Vec3::Y).transpose();
		let ahead = 0.5 * HEIGHT as f32 / (0.5 * FIELD_OF_VIEW).tan();
		let way_to = |pixel: Vec2| {
			let out = pixel + 0.5 - Vec2::new(WIDTH as f32, HEIGHT as f32) * 0.5;
			turned * Vec3::new(out.x, -out.y, -ahead).normalize()
		};

		(0..HEIGHT)
			.step_by(EVERY)
			.flat_map(|y| (0..WIDTH).step_by(EVERY).map(move |x| (x, y)))
			.filter_map(|(x, y)| {
				let pixel = Vec2::new(x as f32, y as f32);
				let way = way_to(pixel);
				let (which, distance) = first_before(&shapes, scene.eye, way)?;
				let inside = [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y]
					.iter()
					.all(|to| {
						first_before(&shapes, scene.eye, way_to(pixel + to * AT_AN_EDGE))
							.is_some_and(|(other, _)| other == which)
					});

				inside.then(|| {
					let place = scene.eye + way * distance;
					let mut others = shapes.clone();
					let normal = others.remove(which).normal(place);
					Mirrored {
						found: found[(y * WIDTH + x) as usize],
						wanted: mirrored_by_rays(&others, place, normal, -way, roughness),
					}
				})
			})
			.collect()
	}
}

/// A cheek mirrors the neck behind it and not the sky, and water the wall at its shore.
#[test]
fn what_is_near_hides_what_surfaces_mirror() {
	const NEAR_ENOUGH: f32 = 0.13;

	let Some(gpu) = gpu() else { return };

	for mirrors in Mirrors::all() {
		let seen = mirrors.seen(gpu, 0.45);
		let squares = seen.iter().map(|one| (one.found - one.wanted).powi(2));
		let off = (squares.sum::<f32>() / seen.len() as f32).sqrt();
		println!("{}: {off} off in {} pixels", mirrors.name, seen.len());
		assert!(
			off < NEAR_ENOUGH,
			"{}: {off} away from what rays find",
			mirrors.name
		);
	}
}

/// The light in an eye is what makes it alive.
#[test]
fn smooth_things_keep_what_they_mirror() {
	const LOST: f32 = 0.04;

	let Some(gpu) = gpu() else { return };

	for (mirrors, roughness) in Mirrors::all()
		.iter()
		.flat_map(|mirrors| [(mirrors, 0.2), (mirrors, 0.45)])
	{
		let seen = mirrors.seen(gpu, roughness);
		let open: Vec<_> = seen.iter().filter(|one| one.wanted > 0.95).collect();
		let lost = open.iter().map(|one| one.wanted - one.found).sum::<f32>() / open.len() as f32;
		let name = mirrors.name;
		println!("{name}, {roughness}: {lost} lost in {} pixels", open.len());
		assert!(lost < LOST, "{name}, {roughness}: {lost} is lost");
	}
}
