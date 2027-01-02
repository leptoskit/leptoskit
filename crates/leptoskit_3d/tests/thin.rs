//! Draws sheets as thin as a leaf, and checks what light comes through them.
//! Machines with no GPU adapter skip the drawing.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::slice;

use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::card::Card;
use support::card::Drawn;
use support::card::View;
use support::card::draw;
use support::card::draw_after;
use support::card::gpu;
use support::card::normal_texel;

/// Pixels along a side of a picture, and texels along a side of a texture.
const SIDE: u32 = 32;
/// How much of what the sheets scatter goes through.
const SHARE: f32 = 0.4;

const FROM_BEHIND: [f32; 3] = [0.0, 0.0, 1.0];
const FROM_THE_FRONT: [f32; 3] = [0.0, 0.0, -1.0];

/// The sun alone.
fn sun(direction: [f32; 3]) -> Light {
	Light {
		direction,
		color: [1.0; 3],
		intensity: 2.0,
		ambient: 0.0,
		shadow: 0.0,
		..Light::default()
	}
}

/// A square metre that scatters `color` and reflects nothing. `thin` is what
/// `KHR_materials_diffuse_transmission` says of it, if anything.
fn sheet(color: f32, thin: Option<&str>, more: &str, images: &[Picture]) -> Card {
	let thin = thin.map_or_else(String::new, |thin| {
		format!(r#","KHR_materials_diffuse_transmission":{{{thin}}}"#)
	});
	let images: Vec<Vec<u8>> = images.iter().map(Picture::png).collect();
	Card::new(
		1.0,
		1.0,
		&format!(
			r#""pbrMetallicRoughness":{{"baseColorFactor":[{color},{color},{color},1],"metallicFactor":0}},"extensions":{{"KHR_materials_specular":{{"specularFactor":0}}{thin}}}{more}"#
		),
		&images,
	)
}

/// One that lets through [`SHARE`] of what it scatters, in this colour.
fn leaf(color: f32) -> Card {
	let thin = format!(
		r#""diffuseTransmissionFactor":{SHARE},"diffuseTransmissionColorFactor":[{color},{color},{color}]"#
	);
	sheet(0.5, Some(&thin), "", &[])
}

fn plain(texel: [u8; 4]) -> Picture {
	Picture::new(SIDE, SIDE, |_, _| texel)
}

/// Fails unless every channel of the two pictures' middles is within one of
/// 255.
#[track_caller]
fn assert_alike(one: &Drawn, other: &Drawn) {
	let (one, other) = (one.middle(), other.middle());
	let furthest = one.iter().zip(other).map(|(a, b)| a.abs_diff(b)).max();
	assert!(furthest <= Some(1), "{one:?} is not {other:?}");
}

#[test]
fn the_sun_behind_a_leaf_shines_through_it() {
	let Some(gpu) = gpu() else { return };
	let lit = |card: &Card, light| draw(gpu, &card.load(), &View::NEAR, light, SIDE);
	let leaf = leaf(0.8);
	let card = |color| sheet(color, None, "", &[]);

	// It glows as a card of that colour does from the front.
	let glowing = lit(&leaf, sun(FROM_BEHIND));
	assert!(glowing.middle()[1] > 100, "{:?}", glowing.middle());
	assert_alike(&glowing, &lit(&card(SHARE * 0.8), sun(FROM_THE_FRONT)));
	assert_eq!(lit(&card(0.5), sun(FROM_BEHIND)).middle()[..3], [0; 3]);

	// What goes through does not come back.
	assert_alike(
		&lit(&leaf, sun(FROM_THE_FRONT)),
		&lit(&card((1.0 - SHARE) * 0.5), sun(FROM_THE_FRONT)),
	);
}

#[test]
fn a_lamp_behind_a_leaf_shines_through_it() {
	let Some(gpu) = gpu() else { return };
	let night = Light {
		intensity: 0.0,
		..sun(FROM_BEHIND)
	};
	let lit = |card: &Card, z| {
		let lamp = PunctualLight::point([0.0, 0.0, z], [1.0; 3], 2.0, 5.0);
		let lamps = Op::SetPunctualLights(vec![lamp]);
		draw_after(gpu, &card.load(), &View::NEAR, night, &[lamps], SIDE)
	};
	let glowing = lit(&leaf(0.8), -1.0);
	let card = sheet(SHARE * 0.8, None, "", &[]);

	if gpu.capabilities().is_modern() {
		assert!(glowing.middle()[1] > 100, "{:?}", glowing.middle());
	}
	assert_alike(&glowing, &lit(&card, 1.0));
}

/// A leaf overhead is as bright from below as the sky makes it from above.
#[test]
fn the_sky_shines_through_a_leaf_overhead() {
	let Some(gpu) = gpu() else { return };
	let day = Light {
		intensity: 0.0,
		ambient: 1.0,
		..sun(FROM_BEHIND)
	};
	let view = |y| View {
		eye: Vec3::new(0.0, y, 0.0),
		..View::NEAR
	};
	let lit = |mut card: Card, y| {
		card.lying = true;
		card.material += r#","doubleSided":true"#;
		draw(gpu, &card.load(), &view(y), day, SIDE)
	};
	let all = r#""diffuseTransmissionFactor":1,"diffuseTransmissionColorFactor":[0.5,0.5,0.5]"#;
	let card = |thin| sheet(0.5, thin, "", &[]);

	let from_below = lit(card(Some(all)), -3.0);
	assert_alike(&from_below, &lit(card(None), 3.0));
	let without = lit(card(None), -3.0);
	assert!(
		from_below.light() > 1.2 * without.light(),
		"{:?} is no brighter than {:?}",
		from_below.middle(),
		without.middle()
	);
}

/// A leaf does not stand in its own light, but what is behind it does.
#[test]
fn a_leaf_glows_until_something_shades_its_back() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let leaf = leaf(0.8).load();
	let shadows = Op::SetShadows(ShadowConfig {
		enabled: true,
		..ShadowConfig::default()
	});
	let behind = Op::Spawn {
		node: NodeId(2),
		asset: Some(AssetId(1)),
		parent: None,
	};
	let farther = Op::SetTransform {
		node: NodeId(2),
		transform: Transform {
			translation: [0.0, 0.0, -0.5],
			..Transform::default()
		},
	};
	// Slightly from the side, as the sun mostly shines.
	let light = sun([0.1, -0.1, 1.0]);
	let lit = |ops: &[Op]| draw_after(gpu, &leaf, &View::NEAR, light, ops, SIDE);

	let alone = lit(&[]);
	assert_alike(&lit(slice::from_ref(&shadows)), &alone);
	assert_eq!(lit(&[shadows, behind, farther]).middle()[..3], [0; 3]);
}

/// A normal map must not turn the front of a leaf into its back.
#[test]
fn a_bump_lets_through_no_light_from_the_front() {
	let Some(gpu) = gpu() else { return };
	let steep = plain(normal_texel(Vec3::new(-1.0, 0.0, 0.3)));
	let lit = |color: u8| {
		let thin = format!(
			r#""diffuseTransmissionFactor":{SHARE},"diffuseTransmissionColorFactor":[{color},{color},{color}]"#
		);
		let card = sheet(
			0.5,
			Some(&thin),
			r#","normalTexture":{"index":0}"#,
			slice::from_ref(&steep),
		);
		draw(gpu, &card.load(), &View::NEAR, sun([-1.0, 0.0, -0.2]), SIDE)
	};

	assert_eq!(lit(1).furthest(&lit(0)), 0);
}

/// The colour and the share can each come from the base texture, or from one of
/// the leaf's own.
#[test]
fn textures_say_what_comes_through() {
	const RED: [u8; 4] = [255, 0, 0, 255];
	const HALF_GREEN: [u8; 4] = [0, 255, 0, 128];

	let Some(gpu) = gpu() else { return };
	let lit = |thin: &str, more: &str| {
		let mut card = sheet(
			1.0,
			Some(&format!(r#""diffuseTransmissionFactor":0.8,{thin}"#)),
			more,
			&[plain(RED), plain(HALF_GREEN)],
		);
		card.material = card
			.material
			.replace("[1,1,1,1]", r#"[1,1,1,1],"baseColorTexture":{"index":0}"#);
		draw(gpu, &card.load(), &View::NEAR, sun(FROM_BEHIND), SIDE).middle()
	};
	let color = |index| format!(r#""diffuseTransmissionColorTexture":{{"index":{index}}}"#);
	let share = |index| format!(r#""diffuseTransmissionTexture":{{"index":{index}}}"#);
	let white = r#""diffuseTransmissionColorFactor":[1,1,1]"#;

	let [red, green, blue, _] = lit(&color(0), "");
	assert!(red > 150 && green < 50 && blue < 50, "{red} {green} {blue}");
	let [red, whole, blue, _] = lit(&color(1), "");
	assert!(red < 50 && whole > 150 && blue < 50, "{red} {whole} {blue}");

	// Half of it is held back.
	let [_, half, ..] = lit(&format!("{},{}", color(1), share(1)), "");
	assert!(half > 50 && half + 30 < whole, "{half} next to {whole}");
	let [even, _, _, _] = lit(white, "");
	let [held, ..] = lit(&share(1), "");
	assert!(held > 50 && held + 30 < even, "{held} next to {even}");
	assert_eq!(lit(&share(0), ""), lit(white, ""), "its alpha is 1");

	// They leave the colour of its own glow alone.
	let glows = r#","emissiveFactor":[0,0,0.5]"#;
	let [_, green, blue, _] = lit(&color(1), glows);
	assert!(green > 150 && blue > 50, "{green} {blue}");

	// A leaf whose glow has a texture has no room for one more.
	let glows = r#","emissiveFactor":[0,0,0],"emissiveTexture":{"index":0}"#;
	assert_eq!(lit(&color(1), glows), lit(white, ""));
}

/// The colours of a tree's leaves are often in its corners.
#[test]
fn a_leafs_own_colour_colours_the_light() {
	let Some(gpu) = gpu() else { return };
	let mut card = leaf(0.8);
	card.color = Some([0.0, 1.0, 0.0, 1.0]);
	let drawn = draw(gpu, &card.load(), &View::NEAR, sun(FROM_BEHIND), SIDE);
	let [red, green, ..] = drawn.middle();
	assert!(red < 50 && green > 100, "{red} {green}");
}

#[test]
fn metal_lets_nothing_through() {
	let Some(gpu) = gpu() else { return };
	let mut card = leaf(1.0);
	card.material = card
		.material
		.replace(r#""metallicFactor":0"#, r#""metallicFactor":1"#);
	let drawn = draw(gpu, &card.load(), &View::NEAR, sun(FROM_BEHIND), SIDE);
	assert_eq!(drawn.middle()[..3], [0; 3]);
}

/// A pipeline that is wrong stops the test.
#[test]
fn leaves_draw_in_every_way_a_model_can() {
	let Some(gpu) = gpu() else { return };
	let mirrored = Op::SetTransform {
		node: NodeId(1),
		transform: Transform {
			scale: [-1.0, 1.0, 1.0],
			..Transform::default()
		},
	};
	let tinted = Op::SetMaterial {
		node: NodeId(1),
		part: None,
		material: MaterialOverride {
			color: Some([0.0, 1.0, 0.0, 1.0]),
			..MaterialOverride::default()
		},
	};

	for kind in [
		"",
		r#","alphaMode":"BLEND""#,
		r#","alphaMode":"MASK""#,
		r#","doubleSided":true"#,
	] {
		let mut card = leaf(0.8);
		card.material += kind;
		let card = card.load();
		let lit = |op: &Op| {
			let ops = slice::from_ref(op);
			draw_after(gpu, &card, &View::NEAR, sun(FROM_BEHIND), ops, SIDE).middle()
		};

		let [red, green, ..] = lit(&mirrored);
		assert!(red > 100 && green > 100, "{kind:?}: {red} {green}");
		let [red, green, ..] = lit(&tinted);
		assert!(red < 50 && green > 100, "{kind:?} in green: {red} {green}");

		for style in [Style::print(), Style::hand_drawn()] {
			assert_ne!(lit(&Op::SetStyle(style)), [0; 4], "{style:?}");
		}
	}
}
