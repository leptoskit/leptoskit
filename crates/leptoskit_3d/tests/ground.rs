//! Draws ground that a mask blends and wets, and ordinary surfaces that get
//! wet, and checks what they look like. Machines with no GPU adapter skip the
//! drawing.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::cell::Cell;
use std::ops::RangeInclusive;

use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec2;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::water::Water;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::blocks::ktx2;
use support::card::Card;
use support::card::Drawn;
use support::card::View;
use support::card::draw;
use support::card::draw_after;
use support::card::gpu;
use support::card::linear;
use support::card::normal_texel;
use support::card::stage;

/// Texels along a side of the textures here, and pixels along a side of most
/// pictures.
const SIDE: u32 = 64;
const HALF: u32 = SIDE / 2;

const GREY: [u8; 4] = [160, 160, 160, 0];
const RED: [u8; 4] = [200, 40, 40, 0];
const GREEN: [u8; 4] = [40, 200, 40, 0];
const BLUE: [u8; 4] = [40, 40, 200, 0];

/// Mask values for dry earth and for silt.
const DRY: [u8; 4] = [0, 0, 0, 0];
const SILT: [u8; 4] = [0, 255, 0, 0];

/// The specular strengths of the first place in the game this was made for.
const DUSTY: &str = r#","specular":{"dry":0.034,"wet":0.65}"#;

fn plain(texel: [u8; 4]) -> Picture {
	Picture::new(SIDE, SIDE, |_, _| texel)
}

/// `left` on the left half, and `right` on the right one.
fn halves(left: [u8; 4], right: [u8; 4]) -> Picture {
	Picture::new(SIDE, SIDE, |x, _| if x < HALF { left } else { right })
}

/// One layer of ground: its colour with its height as alpha, its normals, and
/// its occlusion and roughness.
#[derive(Clone)]
struct Layer {
	color: Picture,
	normal: Picture,
	surface: Picture,
}

impl Layer {
	/// Flat and matte.
	fn new(color: Picture) -> Self {
		Self {
			color,
			normal: plain(normal_texel(Vec3::Z)),
			surface: plain([255, 230, 0, 255]),
		}
	}

	fn with_normal(mut self, normal: Vec3) -> Self {
		self.normal = plain(normal_texel(normal));
		self
	}
}

/// A metre of ground around the origin, which `mask` covers just once. `more`
/// goes at the end of what its material says of it.
fn ground(mask: &Picture, layers: &[Layer], more: &str) -> Card {
	let names: Vec<String> = (0..layers.len())
		.map(|index| format!("earth_{index}"))
		.collect();
	let mut card = Card::new(
		1.0,
		1.0,
		&format!(
			r#""extras":{{"ground":{{"mask":"mask.png","origin_xz":[-0.5,0.5],"size_m":1,"layers":{names:?}{more}}}}}"#
		),
		&[],
	);
	card.lying = true;
	card.files.push(("mask.png".to_owned(), mask.png()));

	for (name, layer) in names.iter().zip(layers) {
		for (kind, picture) in [
			("colour", &layer.color),
			("normal", &layer.normal),
			("surface", &layer.surface),
		] {
			card.files
				.push((format!("{name}_{kind}.png"), picture.png()));
		}
	}

	card
}

/// Dry and damp earth on the near quarters of the mask, and dry and wet silt on
/// the far ones.
fn quarters() -> Card {
	// Its first row is nearest to the viewer, at +z.
	let mask = Picture::new(SIDE, SIDE, |x, y| match (x < HALF, y < HALF) {
		(true, true) => DRY,
		(false, true) => [128, 0, 0, 0],
		(true, false) => SILT,
		(false, false) => [255, 255, 0, 0],
	});
	let layers = [RED, GREEN, BLUE].map(|color| Layer::new(plain(color)));
	ground(&mask, &layers, "")
}

/// Straight down on the whole of it, with −z at the top.
fn above() -> View {
	View {
		eye: Vec3::new(0.0, 3.0, 0.0),
		height: 1.0,
		distance: 3.0,
	}
}

/// The sun alone.
fn sun(direction: [f32; 3], intensity: f32) -> Light {
	Light {
		direction,
		color: [1.0; 3],
		intensity,
		ambient: 0.0,
		shadow: 0.0,
		..Light::default()
	}
}

/// From above, a little to one side.
fn noon() -> Light {
	sun([0.3, -1.0, 0.0], 2.0)
}

/// The colour in the middle of each half of the row at `y`.
fn sides(drawn: &Drawn, y: u32) -> [[u8; 4]; 2] {
	[1, 3].map(|quarter| drawn.row(y)[(quarter * drawn.size / 4) as usize])
}

/// The strongest of red, green, and blue.
fn strongest([red, green, blue, _]: [u8; 4]) -> usize {
	let channels = [red, green, blue];
	(0..3).max_by_key(|&channel| channels[channel]).unwrap()
}

fn assert_within(value: f32, range: RangeInclusive<f32>, what: &str) {
	assert!(
		range.contains(&value),
		"{what}: {value} is not in {range:?}"
	);
}

#[test]
fn the_mask_lies_on_the_model_and_picks_the_layers() {
	let Some(gpu) = gpu() else { return };
	let drawn = draw(gpu, &quarters().load(), &above(), noon(), SIDE);

	let near = sides(&drawn, 3 * SIDE / 4);
	assert_eq!(near.map(strongest), [0, 1], "dry and damp earth: {near:?}");
	let far = sides(&drawn, SIDE / 4);
	assert_eq!(far.map(strongest), [2, 2], "dry and wet silt: {far:?}");
	let [dry, wet] = far.map(|[.., blue, _]| linear(blue));
	assert!(wet < 0.85 * dry, "wet silt is {wet}, dry silt {dry}");
}

/// What a scene can do that makes the renderer work its parts out in other ways.
fn ways() -> [Vec<Op>; 4] {
	[
		vec![],
		// It keeps nothing from frame to frame.
		vec![Op::SetLight(Light {
			shadow: 0.01,
			..noon()
		})],
		vec![Op::SetStyle(Style {
			ink: Some(Ink::default()),
			..Style::default()
		})],
		// It draws the depth first.
		vec![
			Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
			Op::SetPostProcess(PostProcessConfig {
				hdr: true,
				anti_aliasing: AntiAliasing::OverTime,
				contact_shadows: Some(ContactShadows::natural()),
				..PostProcessConfig::default()
			}),
		],
	]
}

/// If the camera and the sun go along, nobody can tell.
#[test]
fn the_mask_goes_with_its_model() {
	const SCALE: f32 = 2.0;
	let Some(gpu) = gpu() else { return };
	let card = quarters().load();
	let turn = Quat::from_rotation_y(2.1) * Quat::from_rotation_x(0.2);
	let place = Vec3::new(140.0, 3.0, -65.0);
	let View {
		eye,
		height,
		distance,
	} = above();
	let along = [
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform {
				translation: place.to_array(),
				rotation: turn.to_array(),
				scale: [SCALE; 3],
			},
		},
		Op::SetCamera {
			transform: Transform {
				translation: (place + turn * eye * SCALE).to_array(),
				rotation: (turn * Quat::from_rotation_arc(Vec3::NEG_Z, Vec3::NEG_Y)).to_array(),
				..Transform::default()
			},
			fov_y: 2.0 * (height / 2.0 / distance).atan(),
			near: 0.1,
			far: 200.0,
		},
	];

	for way in ways() {
		let [here, there] = [&[][..], &along].map(|along| {
			let ops = [&way, along].concat();
			let turn = if along.is_empty() {
				Quat::IDENTITY
			} else {
				turn
			};
			let ops = ops.into_iter().map(|op| match op {
				Op::SetLight(light) => Op::SetLight(turned(light, turn)),
				op => op,
			});
			let ops: Vec<Op> = ops.collect();
			draw_after(gpu, &card, &above(), turned(noon(), turn), &ops, SIDE)
		});
		let apart = here.furthest(&there);
		assert!(apart <= 3, "{apart} apart after {way:?}");
	}
}

fn turned(light: Light, turn: Quat) -> Light {
	Light {
		direction: (turn * Vec3::from(light.direction)).to_array(),
		..light
	}
}

/// Each has a mask of its own, wherever it goes next.
#[test]
fn the_same_ground_can_lie_in_two_places() {
	let Some(gpu) = gpu() else { return };
	let layers = [RED, GREEN, BLUE].map(|color| Layer::new(plain(color)));
	let card = ground(&halves(DRY, SILT), &layers, "").load();
	let view = View {
		eye: Vec3::new(0.0, 6.0, 0.0),
		height: 2.0,
		distance: 6.0,
	};
	let put = |node: u32, x: f32, turn: f32| Op::SetTransform {
		node: NodeId(node),
		transform: Transform {
			translation: [x, 0.0, 0.0],
			rotation: Quat::from_rotation_y(turn).to_array(),
			..Transform::default()
		},
	};
	let another = Op::Spawn {
		node: NodeId(2),
		asset: Some(AssetId(1)),
		parent: None,
	};
	let back = std::f32::consts::PI;

	for way in ways() {
		let ops = [way.clone(), vec![another.clone()]].concat();
		let mut renderer = stage(gpu, &card, &view, noon(), &ops);
		let mut look = |ops: Vec<Op>| {
			renderer.world_mut().apply(ops);
			renderer.advance(0.0);
			let pixels = renderer.render_to_rgba(SIDE, SIDE).unwrap();
			let drawn = Drawn::new(&renderer, &pixels, SIDE);
			[1, 3, 5, 7].map(|eighth| {
				let texel = drawn.row(HALF)[(eighth * SIDE / 8) as usize];
				(texel[..3] != [0; 3]).then(|| strongest(texel))
			})
		};

		let (red, blue) = (Some(0), Some(2));
		let beside = look(vec![put(1, -0.5, 0.0), put(2, 0.5, back)]);
		assert_eq!(beside, [red, blue, blue, red], "after {way:?}");
		let turned = look(vec![put(1, -0.5, back)]);
		assert_eq!(turned, [blue, red, blue, red], "after {way:?}");
		let swapped = look(vec![put(1, 0.5, 0.0), put(2, -0.5, back)]);
		assert_eq!(swapped, [blue, red, red, blue], "after {way:?}");
		let alone = look(vec![Op::Remove { node: NodeId(1) }, put(2, 0.5, 0.0)]);
		assert_eq!(alone[2..], [red, blue], "after {way:?}");
		let again = look(vec![
			Op::Spawn {
				node: NodeId(3),
				asset: Some(AssetId(1)),
				parent: None,
			},
			put(3, -0.5, back),
		]);
		assert_eq!(again, [blue, red, red, blue], "after {way:?}");
	}
}

/// With fewer layers, the last one takes the place of those that are missing.
#[test]
fn ground_can_have_one_layer_or_two() {
	let Some(gpu) = gpu() else { return };
	let mask = halves(DRY, SILT);

	for (colors, expected) in [(&[RED][..], [0, 0]), (&[RED, GREEN], [0, 1])] {
		let layers: Vec<Layer> = colors
			.iter()
			.map(|color| Layer::new(plain(*color)))
			.collect();
		let drawn = draw(
			gpu,
			&ground(&mask, &layers, "").load(),
			&above(),
			noon(),
			SIDE,
		);
		let shown = sides(&drawn, HALF).map(strongest);
		assert_eq!(shown, expected, "{} layers", layers.len());
	}
}

#[test]
fn the_taller_grain_shows_where_two_layers_meet() {
	let Some(gpu) = gpu() else { return };
	let with_height = |[red, green, blue, _]: [u8; 4], height| [red, green, blue, height];
	let earth = Layer::new(halves(with_height(RED, 255), with_height(RED, 0)));
	let silt = Layer::new(plain(with_height(BLUE, 128)));
	let half_silt = plain([0, 128, 0, 0]);
	let card = ground(&half_silt, &[earth.clone(), earth, silt], "");
	let drawn = draw(gpu, &card.load(), &above(), noon(), SIDE);
	let shown = sides(&drawn, HALF);
	assert_eq!(shown.map(strongest), [0, 2], "{shown:?}");
}

/// Light from one side, on grain that slopes to the other, reaches only what
/// lies level.
#[test]
fn water_stands_level_in_the_hollows_first() {
	let Some(gpu) = gpu() else { return };
	let light = sun([1.0, -1.0, 0.0], 2.0);
	let sloped = Vec3::new(0.87, 0.0, 0.5);
	let hollow_and_high = Layer::new(halves([160, 160, 160, 0], [160, 160, 160, 255]));
	let layers = [hollow_and_high.with_normal(sloped)];
	let lit = |depth: u8| {
		let card = ground(&plain([0, 0, 0, depth]), &layers, "");
		let drawn = draw(gpu, &card.load(), &above(), light, SIDE);
		sides(&drawn, HALF).map(|[_, green, ..]| green > 60)
	};
	assert_eq!(lit(0), [false, false], "no water");
	assert_eq!(lit(20), [true, false], "4 mm of it");
	assert_eq!(lit(255), [true, true], "5 cm of it");
}

#[test]
fn worn_ground_is_flat_and_the_file_scales_the_bumps() {
	let Some(gpu) = gpu() else { return };
	let light = sun([1.0, -1.0, 0.0], 2.0);
	let layers = [Layer::new(plain(GREY)).with_normal(Vec3::new(0.87, 0.0, 0.5))];
	let reflected = |wear: u8, more: &str| {
		let card = ground(&plain([0, 0, wear, 0]), &layers, more);
		draw(gpu, &card.load(), &above(), light, SIDE).reflected()
	};
	let level = reflected(0, r#","normal_scale":0"#);
	let rough = reflected(0, "");
	let half = reflected(0, r#","normal_scale":0.3"#);
	let worn = reflected(255, "");
	assert!(rough < 0.05 * level, "{rough} of {level}");
	assert_within(half / level, 0.2..=0.7, "bumps a third as high");
	assert_within(worn / level, 0.4..=0.9, "bumps under feet");
}

/// Light and viewer are mirrored about the normal, so the picture shows what
/// the ground reflects like a mirror; or else light comes in from the side.
fn shine_and_color(card: &Card, ops: &[Op]) -> Option<[f32; 2]> {
	let gpu = gpu()?;
	let asset = card.load();
	let slanted = View {
		eye: Vec3::new(0.0, 3.0, 3.0),
		height: 0.5,
		distance: 3.0 * std::f32::consts::SQRT_2,
	};
	let mirrored = draw_after(gpu, &asset, &slanted, sun([0.0, -1.0, 1.0], 0.5), ops, SIDE);
	let aside = draw_after(gpu, &asset, &above(), sun([1.0, -1.0, 0.0], 2.0), ops, SIDE);
	Some([mirrored.reflected(), aside.reflected()])
}

#[test]
fn wet_ground_is_darker_and_shines() {
	let layers = [Layer::new(plain(GREY))];
	let look =
		|wetness: u8| shine_and_color(&ground(&plain([wetness, 0, 0, 0]), &layers, DUSTY), &[]);
	let (Some(dry), Some(damp), Some(wet)) = (look(0), look(128), look(255)) else {
		return;
	};
	assert!(
		wet[0] > 2.0 * dry[0],
		"shine: {} dry, {} wet",
		dry[0],
		wet[0]
	);
	assert_within(wet[1] / dry[1], 0.65..=0.8, "colour, wet");
	assert_within(damp[1] / dry[1], 0.8..=0.93, "colour, half wet");
}

/// Dust reflects less than its smoothness says.
#[test]
fn the_file_says_how_strongly_dry_ground_reflects() {
	let mut smooth = Layer::new(plain(GREY));
	smooth.surface = plain([255, 80, 0, 255]);
	let look = |more: &str| shine_and_color(&ground(&plain(DRY), &[smooth.clone()], more), &[]);
	let (Some(dusty), Some(ordinary)) = (look(DUSTY), look("")) else {
		return;
	};
	assert!(
		ordinary[0] > 1.5 * dusty[0],
		"{} dusty, {} ordinary",
		dusty[0],
		ordinary[0]
	);
}

fn wet(part: Option<&str>, wetness: f32) -> Op {
	Op::SetWetness {
		node: NodeId(1),
		part: part.map(str::to_owned),
		wetness,
	}
}

#[test]
fn anything_can_get_wet() {
	let matte = r#""pbrMetallicRoughness":{"baseColorFactor":[0.4,0.4,0.4,1],"metallicFactor":0,"roughnessFactor":0.9}"#;
	let mut card = Card::new(1.0, 1.0, matte, &[]);
	card.lying = true;
	let look = |ops: &[Op]| shine_and_color(&card, ops);
	let Some(dry) = look(&[]) else { return };
	let soaked = look(&[wet(None, 1.0)]).unwrap();
	assert!(
		soaked[0] > 2.0 * dry[0],
		"shine: {} dry, {} wet",
		dry[0],
		soaked[0]
	);
	assert_within(soaked[1] / dry[1], 0.65..=0.8, "colour");

	// By name, and dry again.
	assert_eq!(look(&[wet(Some("card"), 1.0)]).unwrap(), soaked);
	assert_eq!(look(&[wet(Some("another"), 1.0)]).unwrap(), dry);
	assert_eq!(look(&[wet(None, 1.0), wet(None, 0.0)]).unwrap(), dry);

	// Ground that its mask leaves dry.
	let ground = ground(&plain(DRY), &[Layer::new(plain(GREY))], DUSTY);
	let dry = shine_and_color(&ground, &[]).unwrap();
	let soaked = shine_and_color(&ground, &[wet(None, 1.0)]).unwrap();
	assert_within(soaked[1] / dry[1], 0.65..=0.8, "ground's colour");
}

/// Ground at a height of 0, seen from `eye`, by still water that stood at each
/// of `levels` in turn.
fn by_water(gpu: &Gpu, card: &Card, eye: Vec3, levels: &[f32], ops: &[Op]) -> Drawn {
	let view = View {
		eye,
		height: 0.5,
		distance: eye.length(),
	};
	let light = sun([0.6, -1.0, 0.0], 1.0);
	let mut renderer = stage(gpu, &card.load(), &view, light, ops);
	let hdr = PostProcessConfig {
		hdr: true,
		..PostProcessConfig::default()
	};
	renderer.world_mut().apply([Op::SetPostProcess(hdr)]);
	renderer.advance(0.0);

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
	let mut water = Water::new(&sky).motion(Vec2::ZERO, Vec2::ZERO, 0.0);

	for level in levels {
		water.set_level(*level);
	}

	let texture = renderer.offscreen(SIDE, SIDE).unwrap();
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&view, texture.format(), SIDE, SIDE);
	renderer.render_with_water(&target, &mut water).unwrap();
	let pixels = renderer.read_back(&texture).unwrap();
	Drawn::new(&renderer, &pixels, SIDE)
}

#[test]
fn the_tide_leaves_ground_wet() {
	let Some(gpu) = gpu() else { return };
	let card = ground(&plain(DRY), &[Layer::new(plain(GREY))], DUSTY);
	let above = Vec3::new(0.0, 3.0, 0.0);
	let look = |levels: &[f32], ops: &[Op]| by_water(gpu, &card, above, levels, ops);
	let dry = look(&[-0.2], &[]);
	let soaked = look(&[-0.2], &[wet(None, 1.0)]);
	assert!(soaked.light() < 0.85 * dry.light());

	let ebbed = [-0.2, 0.02, -0.2];
	assert_eq!(look(&ebbed, &[]).furthest(&soaked), 0, "the tide alone");
	let both = look(&ebbed, &[wet(None, 1.0)]);
	assert_eq!(both.furthest(&soaked), 0, "rain on the tide's mud");
}

/// Under water, mud has hardly any surface left to reflect with.
#[test]
fn ground_under_water_does_not_shine() {
	let Some(gpu) = gpu() else { return };
	let slanted = Vec3::new(2.0, 3.0, 0.0);
	let shine = |level: f32| {
		let [shiny, matte] = [1, 0].map(|strength| {
			let specular = format!(r#","specular":{{"dry":{strength},"wet":{strength}}}"#);
			let card = ground(
				&plain([255, 0, 0, 0]),
				&[Layer::new(plain(GREY))],
				&specular,
			);
			by_water(gpu, &card, slanted, &[level], &[]).light()
		});
		shiny - matte
	};
	let (dry, sunk) = (shine(-0.2), shine(0.05));
	assert!(dry > 0.02, "{dry}");
	assert!(sunk < 0.1 * dry, "{sunk} under water, {dry} above it");
}

/// Water does not soak into metal. This one is as smooth as water already.
#[test]
fn wet_metal_keeps_its_colour() {
	let Some(gpu) = gpu() else { return };
	let metal = r#""pbrMetallicRoughness":{"baseColorFactor":[0.8,0.5,0.2,1],"metallicFactor":1,"roughnessFactor":0.2}"#;
	let card = Card::new(1.0, 1.0, metal, &[]).load();
	let [dry, soaked] = [0.0, 1.0].map(|wetness| {
		let light = Light::default();
		draw_after(gpu, &card, &View::NEAR, light, &[wet(None, wetness)], SIDE)
	});
	assert_eq!(dry.furthest(&soaked), 0);
}

/// Far away, the layers' own repeat would show as a pattern.
#[test]
fn layers_grow_with_distance() {
	const REPEATS: f32 = 8.0;
	let Some(gpu) = gpu() else { return };
	let stripes = Layer::new(halves([30, 30, 30, 0], [220, 220, 220, 0]));
	let mut card = ground(&plain(DRY), &[stripes], "");
	card.uvs[0] = card.uvs[0].map(|uv| uv.map(|at| at * REPEATS));
	let card = card.load();
	let stripes_from = |distance: f32| {
		let view = View {
			eye: Vec3::new(0.0, distance, 0.0),
			height: 1.0,
			distance,
		};
		let drawn = draw(gpu, &card, &view, noon(), 4 * SIDE);
		let bright: Vec<bool> = drawn.row(HALF).iter().map(|texel| texel[1] > 110).collect();
		bright.windows(2).filter(|pair| !pair[0] && pair[1]).count()
	};
	let (near, far) = (stripes_from(6.0), stripes_from(30.0));
	assert!((7..=8).contains(&near), "{near} stripes from near");
	assert!((1..=2).contains(&far), "{far} stripes from afar");
}

/// Even one plain colour changes a little from place to place.
#[test]
fn ground_changes_slowly_over_its_length() {
	const METRES: f32 = 40.0;
	let Some(gpu) = gpu() else { return };
	let more = r#","size_m":40"#;
	let mut card = ground(&plain(DRY), &[Layer::new(plain(GREY))], "");
	card.material = card.material.replace(
		r#""origin_xz":[-0.5,0.5],"size_m":1"#,
		&format!(r#""origin_xz":[-20,20]{more}"#),
	);
	card.side = METRES;
	let view = View {
		eye: Vec3::new(0.0, METRES, 0.0),
		height: METRES,
		distance: METRES,
	};
	let drawn = draw(gpu, &card.load(), &view, noon(), SIDE);
	let light = drawn.texels.iter().map(|texel| linear(texel[1]));
	let (least, most) = light.fold((f32::MAX, 0.0_f32), |(least, most), light| {
		(least.min(light), most.max(light))
	});
	assert_within(most / least, 1.05..=1.35, "lightest against darkest");
	let steps = drawn
		.row(HALF)
		.windows(2)
		.map(|pair| pair[0][1].abs_diff(pair[1][1]));
	assert!(steps.max().unwrap() <= 4, "it changes suddenly");
}

/// A tile's own normal map shows on top of the layers.
#[test]
fn the_tiles_own_relief_shows() {
	let Some(gpu) = gpu() else { return };
	let relief = plain(normal_texel(Vec3::new(0.5, 0.0, 0.87)));
	let relief = [
		relief.png(),
		ktx2(std::slice::from_ref(&relief), Ktx2Format::Bc5RgUnorm),
	];

	for image in relief {
		let mut card = ground(&plain(DRY), &[Layer::new(plain(GREY))], "");
		card.material += r#","normalTexture":{"index":0,"texCoord":1}"#;
		card.images.push(image);
		let card = card.load();
		let [from_right, from_left] = [-1.0, 1.0]
			.map(|x| draw(gpu, &card, &above(), sun([x, -1.0, 0.0], 2.0), SIDE).reflected());
		assert!(from_right > 2.0 * from_left, "{from_right} and {from_left}");
	}
}

/// A pipeline that is wrong stops the test.
#[test]
fn ground_draws_in_every_way_a_model_can() {
	let Some(gpu) = gpu() else { return };
	let layers = [RED, GREEN, BLUE].map(|color| Layer::new(plain(color)));
	let lamp = Op::SetPunctualLights(vec![PunctualLight::point(
		[0.0, 1.0, 0.0],
		[1.0; 3],
		1.0,
		5.0,
	)]);
	let mirrored = Op::SetTransform {
		node: NodeId(1),
		transform: Transform {
			scale: [-1.0, 1.0, 1.0],
			..Transform::default()
		},
	};
	let casting = Op::SetShadows(ShadowConfig {
		enabled: true,
		..ShadowConfig::default()
	});

	// Where nothing shows through the picture, a mask covers samples.
	let backdrop = Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0]));
	// Drawn once for its depth first, and by shaders of its own.
	let touching = Op::SetPostProcess(PostProcessConfig {
		hdr: true,
		anti_aliasing: AntiAliasing::OverTime,
		contact_shadows: Some(ContactShadows::natural()),
		..PostProcessConfig::default()
	});

	for kind in [
		"",
		r#","alphaMode":"BLEND""#,
		r#","alphaMode":"MASK""#,
		r#","doubleSided":true"#,
	] {
		let mut card = ground(&plain(SILT), &layers, "");
		card.material += kind;
		let card = card.load();

		for ops in [
			vec![],
			vec![lamp.clone()],
			vec![mirrored.clone()],
			vec![backdrop.clone()],
			vec![casting.clone(), lamp.clone()],
			vec![backdrop.clone(), touching.clone()],
		] {
			let drawn = draw_after(gpu, &card, &above(), noon(), &ops, SIDE);
			assert_eq!(strongest(drawn.middle()), 2, "{kind:?} after {ops:?}");
			assert_eq!(drawn.stats.unreadable_textures, 0);
		}

		// Prints and drawings have no wet mud.
		for style in [Style::print(), Style::hand_drawn()] {
			let drawn = draw_after(gpu, &card, &above(), noon(), &[Op::SetStyle(style)], SIDE);
			assert_ne!(drawn.middle(), [0; 4], "{style:?}");
		}
	}
}

/// It says so, and draws the material without its ground.
#[test]
fn a_gpu_that_cannot_read_the_layers_draws_the_material_plain() {
	let Some(with_blocks) = gpu() else { return };
	let adapter = with_blocks.adapter().clone();
	let device = adapter.request_device(&wgpu::DeviceDescriptor {
		required_limits: wgpu::Limits::downlevel_defaults(),
		..wgpu::DeviceDescriptor::default()
	});
	let (device, queue) = pollster::block_on(device).unwrap();
	let instance = with_blocks.wgpu_instance().clone();
	let gpu = Gpu::from_parts(instance, adapter, device, queue);

	let mut card = ground(&plain(DRY), &[Layer::new(plain(RED))], "");
	let red = plain([201, 35, 35, 255]);
	let color = card
		.files
		.iter_mut()
		.find(|(name, _)| name == "earth_0_colour.png");
	*color.unwrap() = (
		"earth_0_colour.ktx2".to_owned(),
		ktx2(&[red], Ktx2Format::Bc7RgbaUnorm),
	);
	card.material +=
		r#","pbrMetallicRoughness":{"baseColorFactor":[0.3,1,0.3,1],"metallicFactor":0}"#;
	let card = card.load();

	let drawn = draw(&gpu, &card, &above(), noon(), SIDE);
	assert_eq!(drawn.stats.unreadable_textures, 1);
	assert_eq!(strongest(drawn.middle()), 1);

	if with_blocks.capabilities().supports_bc_compression {
		let drawn = draw(with_blocks, &card, &above(), noon(), SIDE);
		assert_eq!(drawn.stats.unreadable_textures, 0);
		assert_eq!(strongest(drawn.middle()), 0, "red earth, tinted green");
	}
}

/// The tiles of one place repeat what they say of its ground.
#[test]
fn materials_with_the_same_ground_read_it_once() {
	let mut card = ground(&plain(DRY), &[Layer::new(plain(GREY))], "");
	card.material = format!("{0}}},{{{0}", card.material);
	let read = Cell::new(0);
	let asset = Asset::from_slice_with(&card.glb(), |name| {
		read.set(read.get() + 1);
		card.file(name)
	});
	asset.unwrap();
	// The mask, a colour, a normal map, and a surface. Looking for a KTX2 file
	// first fails three times.
	assert_eq!(read.get(), 7);
}

#[test]
fn ground_that_does_not_fit_together_says_what_is_wrong() {
	let layers = || vec![Layer::new(plain(RED)), Layer::new(plain(GREEN))];
	let error = |layers: &[Layer], change: &dyn Fn(&mut Card)| {
		let mut card = ground(&plain(DRY), layers, "");
		change(&mut card);
		card.try_load().unwrap_err().to_string()
	};

	let mut uneven = layers();
	uneven[1].normal = Picture::new(HALF, HALF, |_, _| normal_texel(Vec3::Z));
	let message = error(&uneven, &|_| {});
	assert!(
		message.contains("earth_0_normal.png is 64×64")
			&& message.contains("earth_1_normal.png is 32×32"),
		"{message}"
	);

	let message = error(&layers(), &|card| {
		card.files
			.retain(|(name, _)| !name.starts_with("earth_1_surface"));
	});
	assert!(message.contains("earth_1_surface"), "{message}");

	let message = error(&layers(), &|card| {
		card.files.retain(|(name, _)| name != "mask.png");
	});
	assert!(message.contains("mask.png"), "{message}");

	let message = error(&vec![layers().remove(0); 4], &|_| {});
	assert!(message.contains("4 layers"), "{message}");

	for (part, broken) in [
		(r#""size_m":1"#, r#""size_m":0"#),
		(r#""size_m":1"#, r#""size_m":-1"#),
		(r#""size_m":1"#, r#""side":1"#),
		(r#""layers":["earth_0", "earth_1"]"#, r#""layers":[]"#),
	] {
		let message = error(&layers(), &|card| {
			assert!(card.material.contains(part), "{}", card.material);
			card.material = card.material.replace(part, broken);
		});
		assert!(message.contains("ground"), "{broken}: {message}");
	}
}
