//! Draws bodies that light gets into, such as skin, and checks where it comes out
//! again. Machines with no GPU adapter skip the drawing.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;

use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::card::Card;
use support::card::Drawn;
use support::card::View;
use support::card::draw;
use support::card::draw_after;
use support::card::gpu;
use support::card::linear;
use support::card::normal_texel;
use support::card::stage;

/// Pixels along a side of a picture, and texels along a side of a texture.
const SIDE: u32 = 64;
/// How far each colour of light gets under skin, next to red.
const SKIN: [f32; 3] = [1.0, 0.35, 0.2];
/// The radius of the ball that wears it, in metres.
const RADIUS: f32 = 0.5;

/// The sun alone.
fn sun(direction: Vec3) -> Light {
	Light {
		direction: direction.to_array(),
		color: [1.0; 3],
		intensity: 1.5,
		ambient: 0.0,
		shadow: 0.0,
		..Light::default()
	}
}

/// A ball that scatters `color` and reflects nothing, and lets light get `depth`
/// metres in, if any.
fn ball(color: f32, depth: Option<f32>) -> Arc<Asset> {
	let plain = ProceduralMaterial::new()
		.base_color([color, color, color, 1.0])
		.specular(0.0, [1.0; 3]);
	let material = match depth {
		Some(depth) => plain.subsurface(1.0, SKIN, depth),
		None => plain,
	};
	Arc::new(Asset::sphere(RADIUS, 128, 96, material))
}

/// What `KHR_materials_scatter` in a volume says of skin that lets all light in and
/// brings back `color` of it. Red light goes 1 cm before it turns.
fn body(color: f32, thickness: f32, more_of_volume: &str) -> String {
	let near = [1.0, 0.35, 0.2].map(|path: f32| (-1.0 / path).exp());
	format!(
		r#""KHR_materials_transmission":{{"transmissionFactor":1}},
"KHR_materials_volume":{{"thicknessFactor":{thickness},"attenuationDistance":0.01,"attenuationColor":{near:?}{more_of_volume}}},
"KHR_materials_scatter":{{"scatterStrengthFactor":1,"multiscatterColorFactor":[{color},{color},{color}]}}"#
	)
}

/// A square metre that scatters `color`, or what `extensions` say, and reflects
/// nothing.
fn card(color: f32, extensions: &str, more: &str, images: &[Picture]) -> Card {
	let images: Vec<Vec<u8>> = images.iter().map(Picture::png).collect();
	let comma = if extensions.is_empty() { "" } else { "," };
	Card::new(
		1.0,
		1.0,
		&format!(
			r#""pbrMetallicRoughness":{{"baseColorFactor":[{color},{color},{color},1],"metallicFactor":0}},"extensions":{{"KHR_materials_specular":{{"specularFactor":0}}{comma}{extensions}}}{more}"#
		),
		&images,
	)
}

/// `model` under a sky alone, that is as bright as `sky` says at each sixteenth of the
/// way round. None without compute shaders, which bake it.
fn under_sky(
	gpu: &Gpu,
	model: &Arc<Asset>,
	view: &View,
	sky: impl Fn(u32) -> f32,
) -> Option<Drawn> {
	let day = Light {
		intensity: 0.0,
		ambient: 1.0,
		..sun(Vec3::NEG_Z)
	};
	let texels = (0..16 * 8).map(|at| {
		let bright = sky(at % 16);
		[bright, bright, bright, 1.0]
	});
	let sky = HdrImage {
		width: 16,
		height: 8,
		pixels: texels.collect(),
	};
	let mut renderer = stage(gpu, model, view, day, &[]);
	renderer.bake_and_set_environment(&sky, 64)?;
	let pixels = renderer.render_to_rgba(SIDE, SIDE).unwrap();

	Some(Drawn::new(&renderer, &pixels, SIDE))
}

fn lit(gpu: &Gpu, model: &Arc<Asset>, light: Light) -> Drawn {
	draw(gpu, model, &View::NEAR, light, SIDE)
}

/// The light of a texel's red, green, and blue.
fn colors(texel: [u8; 4]) -> [f32; 3] {
	[texel[0], texel[1], texel[2]].map(linear)
}

#[track_caller]
fn assert_near(value: f32, expected: f32, within: f32) {
	assert!(
		(value - expected).abs() <= within,
		"{value} is not {expected}"
	);
}

/// With light from everywhere, one after another, skin gives back what a plain
/// surface of its colour does: it moves light and makes none.
#[test]
fn skin_gives_back_no_more_than_it_gets() {
	const WAYS: usize = 48;

	let Some(gpu) = gpu() else { return };
	let plain = ball(0.6, None);

	for depth in [0.01, 0.05, 0.2] {
		let skin = ball(0.6, Some(depth));
		let mut sums = [0.0; 2];

		for way in 0..WAYS {
			// Points spread evenly over a ball, along a spiral.
			let up = 1.0 - (way as f32 + 0.5) * 2.0 / WAYS as f32;
			let turn = way as f32 * 2.399_963;
			let side = (1.0 - up * up).sqrt();
			let light = sun(Vec3::new(side * turn.cos(), up, side * turn.sin()));

			for (sum, model) in sums.iter_mut().zip([&plain, &skin]) {
				*sum += lit(gpu, model, light).reflected();
			}
		}

		let share = sums[1] / sums[0];
		assert!(
			share < 1.01,
			"with {depth} m it gives {share} times as much"
		);
		assert!(share > 0.97, "with {depth} m it keeps {share}");
	}
}

/// What the surface reflects of the sky does not get in, so even white skin sends
/// back no more than there is.
#[test]
fn white_skin_under_an_even_sky_is_no_brighter_than_the_sky() {
	const SKY: f32 = 0.5;

	let Some(gpu) = gpu() else { return };

	for roughness in [0.2, 0.5, 1.0] {
		let skin = ProceduralMaterial::new()
			.roughness(roughness)
			.subsurface(1.0, SKIN, 0.01);
		let ball = Arc::new(Asset::sphere(RADIUS, 64, 48, skin));
		let Some(drawn) = under_sky(gpu, &ball, &View::facing(3.0, 0.5), |_| SKY) else {
			return;
		};
		// All of the picture is the ball.
		let light = drawn.reflected();
		assert!(light < SKY * 1.01, "{light} at {roughness}");
		assert!(light > SKY * 0.9, "{light} at {roughness}");
	}
}

/// Behind an ear is a head, so an ear in shade does not glow with the sky behind it.
#[test]
fn thin_skin_is_no_brighter_for_a_sky_behind_it() {
	let Some(gpu) = gpu() else { return };
	let [thin, thick] = [0.005, 1.0].map(|by| card(0.5, &body(0.5, by, ""), "", &[]).load());
	let mut lit_best = 0.0_f32;

	// One of the four has its bright side behind the card.
	for bright in 0..4 {
		let sky = |x: u32| if x / 4 == bright { 1.0 } else { 0.0 };
		let [Some(thin), Some(thick)] =
			[&thin, &thick].map(|model| under_sky(gpu, model, &View::NEAR, sky))
		else {
			return;
		};
		let [thin, thick] = [thin, thick].map(|drawn| colors(drawn.middle())[0]);
		assert!(thin < thick * 1.3 + 0.01, "{thin} {thick} at {bright}");
		lit_best = lit_best.max(thick);
	}
	assert!(lit_best > 0.1, "{lit_best}");
}

/// The edge of shade is where a plain ball goes dark. On skin light gets past it,
/// red the furthest, and not to the far side.
#[test]
fn the_edge_of_shade_is_soft_and_warm() {
	let Some(gpu) = gpu() else { return };
	// The sun is to the right, so the edge goes down the middle.
	let from_the_right = sun(Vec3::NEG_X);
	let row = |model: &Arc<Asset>| -> Vec<[f32; 3]> {
		let drawn = lit(gpu, model, from_the_right);
		drawn
			.row(SIDE / 2)
			.iter()
			.map(|&texel| colors(texel))
			.collect()
	};
	let plain = row(&ball(0.6, None));
	let skin = row(&ball(0.6, Some(0.03)));
	let middle = SIDE as usize / 2;

	let past = middle - 2;
	assert_eq!(plain[past], [0.0; 3]);
	let [red, green, blue] = skin[past];
	assert!(red > green * 1.5 && green >= blue, "{:?}", skin[past]);
	assert!(red > 0.004, "{:?}", skin[past]);
	assert_eq!(skin[middle / 2], [0.0; 3], "the far side is dark");

	// Where the sun stands high, it changes nothing.
	let high = middle + middle * 2 / 3;
	for (skin, plain) in skin[high].into_iter().zip(plain[high]) {
		assert_near(skin, plain, 0.02);
	}
}

/// Light that spreads under bumps shows them less, and red light spreads the most.
#[test]
fn bumps_show_less_in_red_than_in_blue() {
	let Some(gpu) = gpu() else { return };
	let bumps = Picture::new(SIDE, SIDE, |x, _| {
		let slope = if x / 8 % 2 == 0 { 0.3 } else { -0.3 };
		normal_texel(Vec3::new(slope, 0.0, 1.0))
	});
	let with_map = r#","normalTexture":{"index":0}"#;
	let from_the_side = sun(Vec3::new(-1.0, 0.0, -1.0));
	// How much brighter the bright slopes are than the dark ones.
	let contrast = |card: Card| {
		let drawn = lit(gpu, &card.load(), from_the_side);
		let [one, other] = [20, 28].map(|x| colors(drawn.row(SIDE / 2)[x]));
		[0, 1, 2].map(|channel| {
			let (one, other) = (one[channel], other[channel]);
			one.max(other) / one.min(other)
		})
	};
	let plain = contrast(card(0.5, "", with_map, std::slice::from_ref(&bumps)));
	// A tenth as deep as `body` says: 1 mm.
	let skin = body(0.5, 1.0, "").replace("0.01", "0.001");
	let [red, green, blue] = contrast(card(0.5, &skin, with_map, &[bumps]));
	assert!(plain[0] > 1.5, "{plain:?}");
	assert!(
		red + 0.05 < green && green + 0.02 < blue,
		"{red} {green} {blue}"
	);
	assert!(blue + 0.05 < plain[2], "{blue} is not under {}", plain[2]);
	assert!(red > 1.1, "some are left: {red}");
}

/// A thin part glows where the sun is behind it, and a thick one stays dark. The
/// thickness is in the texture's green.
#[test]
fn thin_skin_glows_against_the_sun() {
	let Some(gpu) = gpu() else { return };
	let thickness = Picture::new(SIDE, SIDE, |x, _| {
		[255, if x < SIDE / 2 { 4 } else { 255 }, 255, 255]
	});
	// 5 mm on the left, and 30 cm on the right.
	let extensions = body(0.5, 0.3, r#","thicknessTexture":{"index":0}"#);
	let model = card(0.5, &extensions, "", &[thickness]).load();
	let middle = SIDE / 2;
	let at = |drawn: &Drawn, x: u32| colors(drawn.row(middle)[x as usize]);

	let glowing = lit(gpu, &model, sun(Vec3::Z));
	let [red, green, blue] = at(&glowing, middle / 2);
	assert!(red > 0.05, "{red}");
	assert!(red > green * 1.5 && green > blue, "{red} {green} {blue}");
	assert_eq!(at(&glowing, middle + middle / 2), [0.0; 3]);

	// What goes through does not come back.
	let front = lit(gpu, &model, sun(Vec3::NEG_Z));
	let plain = |color| lit(gpu, &card(color, "", "", &[]).load(), sun(Vec3::NEG_Z));
	let [thin, thick] = [middle / 2, middle + middle / 2].map(|x| at(&front, x)[0]);
	assert_near(thick, at(&plain(0.5), middle)[0], 0.01);
	assert!(thin < thick * 0.7, "{thin} {thick}");
	let all = at(&plain(1.0), middle)[0];
	assert!(thin + red < all, "{thin} and {red} are more than {all}");
}

/// A thin part does not stand in its own light, but what is behind it does.
#[test]
fn thin_skin_glows_until_something_shades_its_back() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	// Up to 15 cm thick, and 1 cm in fact.
	let thin = Picture::new(SIDE, SIDE, |_, _| [0, 17, 0, 255]);
	let extensions = body(0.5, 0.15, r#","thicknessTexture":{"index":0}"#);
	let model = card(0.5, &extensions, "", &[thin]).load();
	let shadows = Op::SetShadows(ShadowConfig {
		enabled: true,
		..ShadowConfig::default()
	});
	let behind = Op::Spawn {
		node: NodeId(2),
		asset: Some(AssetId(1)),
		parent: None,
	};
	let farther = |by: f32| Op::SetTransform {
		node: NodeId(2),
		transform: Transform::from_translation(0.0, 0.0, -by),
	};
	let light = sun(Vec3::new(0.1, -0.1, 1.0));
	let lit = |ops: &[Op]| draw_after(gpu, &model, &View::NEAR, light, ops, SIDE).middle();

	let alone = lit(&[]);
	let red = colors(alone)[0];
	assert!(red > 0.05, "{red}");
	assert_eq!(lit(std::slice::from_ref(&shadows)), alone);

	// As a nose before a lip, or a wall behind a head.
	for by in [0.1, 0.5] {
		let shaded = lit(&[shadows.clone(), behind.clone(), farther(by)]);
		assert_eq!(shaded[..3], [0; 3], "{by}");
	}
}

/// Strength, colour, and share each count once.
#[test]
fn a_file_says_what_comes_out() {
	let Some(gpu) = gpu() else { return };
	let light = sun(Vec3::NEG_Z);
	let plain = |color| lit(gpu, &card(color, "", "", &[]).load(), light).middle();
	let skin = |base, extensions: &str, images: &[Picture]| {
		lit(gpu, &card(base, extensions, "", images).load(), light).middle()
	};
	let near = |one: [u8; 4], other: [u8; 4]| {
		let far = one.iter().zip(other).map(|(a, b)| a.abs_diff(b)).max();
		assert!(far <= Some(1), "{one:?} is not {other:?}");
	};
	let all = body(0.4, 1.0, "");

	near(skin(0.8, &all, &[]), plain(0.4));
	let half_as_strong = all.replace("StrengthFactor\":1", "StrengthFactor\":0.5");
	near(skin(0.8, &half_as_strong, &[]), plain(0.2));
	let half_gets_in = all.replace("transmissionFactor\":1", "transmissionFactor\":0.5");
	near(skin(0.8, &half_gets_in, &[]), plain(0.6));

	// Its colour can be a texture, which is sRGB.
	let gray = Picture::new(SIDE, SIDE, |_, _| [188, 188, 188, 255]);
	let textured = all.replace(
		"[0.4,0.4,0.4]",
		r#"[0.4,0.4,0.4],"multiscatterColorTexture":{"index":0}"#,
	);
	near(skin(0.8, &textured, &[gray]), plain(0.4 * linear(188)));
}

/// Without a volume, `KHR_materials_scatter` is a sheet, and one that sends all
/// light on is what `KHR_materials_diffuse_transmission` says.
#[test]
fn without_a_volume_it_is_a_sheet() {
	let Some(gpu) = gpu() else { return };
	let sheet = r#""KHR_materials_transmission":{"transmissionFactor":0.4},"KHR_materials_scatter":{"scatterStrengthFactor":1,"multiscatterColorFactor":[0.8,0.8,0.8],"scatterAnisotropy":0.999}"#;
	let leaf = r#""KHR_materials_diffuse_transmission":{"diffuseTransmissionFactor":0.4,"diffuseTransmissionColorFactor":[0.8,0.8,0.8]}"#;

	for from in [Vec3::Z, Vec3::NEG_Z] {
		let [sheet, leaf] = [sheet, leaf]
			.map(|extensions| lit(gpu, &card(0.5, extensions, "", &[]).load(), sun(from)));
		assert!(sheet.furthest(&leaf) <= 1);
		assert!(sheet.middle()[0] > 50, "{:?}", sheet.middle());
	}
}

/// A lamp's light spreads under skin and comes through it as the sun's does.
#[test]
fn lamps_light_skin_too() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let night = Light {
		intensity: 0.0,
		..sun(Vec3::Z)
	};
	let by_lamp = |model: &Arc<Asset>, at: [f32; 3]| {
		let lamp = PunctualLight::point(at, [1.0; 3], 60.0, 20.0);
		let lamps = Op::SetPunctualLights(vec![lamp]);
		draw_after(gpu, model, &View::NEAR, night, &[lamps], SIDE)
	};

	// It is to the right, and close enough that a plain ball is dark in the middle.
	let [plain, skin] = [None, Some(0.03)].map(|depth| {
		let drawn = by_lamp(&ball(0.6, depth), [8.0, 0.0, 0.0]);
		let row = drawn.row(SIDE / 2);
		[SIDE as usize / 2, SIDE as usize / 4].map(|x| colors(row[x]))
	});
	assert_eq!(plain, [[0.0; 3]; 2]);
	let [red, green, _] = skin[0];
	assert!(red > 0.002 && red > green * 1.5, "{red} {green}");
	assert_eq!(skin[1], [0.0; 3], "the far side is dark");

	let thin = card(0.5, &body(0.5, 0.005, ""), "", &[]).load();
	let [red, green, _] = colors(by_lamp(&thin, [0.0, 0.0, -4.0]).middle());
	assert!(red > 0.05 && red > green * 1.5, "{red} {green}");
}

/// The thickness needs the glow's place, so skin that glows is as thick everywhere.
#[test]
fn skin_that_glows_still_draws() {
	let Some(gpu) = gpu() else { return };
	let half = Picture::new(SIDE, SIDE, |_, _| [128; 4]);
	let extensions = body(0.5, 0.005, r#","thicknessTexture":{"index":0}"#);
	let glow = r#","emissiveFactor":[0,0.5,0],"emissiveTexture":{"index":1}"#;
	let white = Picture::new(SIDE, SIDE, |_, _| [255; 4]);
	let model = card(0.5, &extensions, glow, &[half, white]).load();
	let [red, green, _] = colors(lit(gpu, &model, sun(Vec3::Z)).middle());
	assert!(green > 0.4 && red > 0.05, "{red} {green}");
}

/// Skin is drawn before everything else, whatever stands where. So a hand still hides a
/// face, a face hides another, and cloth hides skin and is hidden by it.
#[test]
fn what_is_nearest_hides_skin_and_skin_hides_the_rest() {
	let Some(gpu) = gpu() else { return };
	let light = sun(Vec3::NEG_Z);
	let hand = card(0.5, &body(0.5, 1.0, ""), "", &[]).load();
	let face = card(0.2, &body(0.2, 1.0, ""), "", &[]).load();
	let cloth = card(0.8, "", "", &[]).load();
	let things = [hand, face, cloth];
	let alone = things
		.each_ref()
		.map(|thing| lit(gpu, thing, light).middle());

	// The first is in the scene before the second. One of them is moved to the right and
	// towards the camera, so that it hides half of the other.
	for [first, second] in [[0, 1], [1, 0], [0, 2], [2, 0], [1, 2], [2, 1]] {
		for is_first_nearer in [true, false] {
			let nearer = Op::SetTransform {
				node: NodeId(if is_first_nearer { 1 } else { 2 }),
				transform: Transform::from_translation(0.5, 0.0, 0.1),
			};
			let mut renderer = stage(gpu, &things[first], &View::NEAR, light, &[]);
			let world = renderer.world_mut();
			world.apply([
				Op::LoadAsset {
					asset: AssetId(2),
					path: "second.glb".to_owned(),
				},
				Op::Spawn {
					node: NodeId(2),
					asset: Some(AssetId(2)),
					parent: None,
				},
				nearer,
			]);
			world.take_loads();
			world.asset_loaded(AssetId(2), Ok(things[second].clone()));
			world.take_events();
			renderer.advance(0.0);
			let pixels = renderer.render_to_rgba(SIDE, SIDE).unwrap();
			let drawn = Drawn::new(&renderer, &pixels, SIDE);
			let row = drawn.row(SIDE / 2);
			let [left, right] = [row[SIDE as usize / 4], row[SIDE as usize * 3 / 4]];
			let [back, front] = if is_first_nearer {
				[second, first]
			} else {
				[first, second]
			};
			assert_eq!(left, alone[back], "{back} behind {front}");
			assert_eq!(right, alone[front], "{front} before {back}");
		}
	}
}
