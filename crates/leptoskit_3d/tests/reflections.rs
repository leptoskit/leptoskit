//! Lights cards of one material each, and checks how much of the light they
//! give back. Machines with no GPU adapter skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::blocks::Picture;
use support::card::Card;
use support::card::Drawn;
use support::card::View;
use support::card::draw;
use support::card::draw_by_lamps;
use support::card::gpu;
use support::card::lamp;
use support::card::normal_texel;

/// Pixels along a side of a drawing.
const PIXELS: u32 = 16;

/// The colour, power, and reach of every lamp.
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const POWER: f32 = 6.0;
const RANGE: f32 = 10.0;

/// No light at all, to add one kind to.
fn dark() -> Light {
	Light {
		intensity: 0.0,
		..lamp()
	}
}

/// The sky alone, `strength` times as bright as usual.
fn sky(strength: f32) -> Light {
	Light {
		ambient: strength,
		..dark()
	}
}

/// A green sun `degrees` above the card's plane, on its right.
fn sun(degrees: f32) -> Light {
	let (up, out) = degrees.to_radians().sin_cos();
	Light {
		direction: [-out, 0.0, -up],
		color: GREEN,
		..lamp()
	}
}

/// A viewer `degrees` above the card's plane, on its left.
fn viewer(degrees: f32) -> View {
	const DISTANCE: f32 = 3.0;

	let (up, out) = degrees.to_radians().sin_cos();
	View {
		eye: Vec3::new(-out, 0.0, up) * DISTANCE,
		height: up / 2.0,
		distance: DISTANCE,
	}
}

/// A black card that is all shine, with a specular strength.
fn shiny(roughness: f32, strength: f32) -> Card {
	let material = format!(
		r#""pbrMetallicRoughness":{{"baseColorFactor":[0,0,0,1],"metallicFactor":0,"roughnessFactor":{roughness}}},"extensions":{{"KHR_materials_specular":{{"specularFactor":{strength}}}}}"#
	);
	Card::new(4.0, 1.0, &material, &[])
}

/// A lamp of each kind on the card's right, where a viewer on its left sees
/// it reflected.
fn lamps() -> [PunctualLight; 3] {
	const PLACE: [f32; 3] = [1.0, 0.0, 1.0];
	const DOWN: [f32; 3] = [-1.0, 0.0, -1.0];

	[
		PunctualLight::point(PLACE, GREEN, POWER, RANGE),
		PunctualLight::spot(PLACE, DOWN, GREEN, POWER, RANGE, 0.5, 0.7),
		PunctualLight::area_rect(PLACE, DOWN, GREEN, POWER, RANGE, 1.0, 1.0),
	]
}

/// Draws a card lit in every way there is, one at a time.
fn in_every_light(gpu: &Gpu, card: &Card, degrees: f32) -> Vec<(&'static str, Drawn)> {
	/// So that the little that a black card gives back can be measured.
	const BRIGHT: f32 = 10.0;

	let card = card.load();
	let view = viewer(degrees);
	let mut drawn = vec![
		("the sun", draw(gpu, &card, &view, sun(degrees), PIXELS)),
		("the sky", draw(gpu, &card, &view, sky(BRIGHT), PIXELS)),
	];

	if gpu.capabilities().is_modern() {
		let names = ["a point light", "a spot light", "an area light"];
		drawn.extend(names.into_iter().zip(lamps()).map(|(name, lamp)| {
			let drawn = draw_by_lamps(gpu, &card, &view, dark(), &[lamp], PIXELS);
			(name, drawn)
		}));
	}

	drawn
}

/// glTF's `specularFactor` scales what is reflected straight on and at a
/// glancing angle alike, so at 0 nothing is.
#[test]
fn specular_strength_scales_every_reflection() {
	const ROUGH: f32 = 0.8;
	const MOST_OFF: f32 = 0.03;

	let Some(gpu) = gpu() else { return };

	for degrees in [90.0, 45.0, 20.0, 5.0] {
		let [none, half, full] =
			[0.0, 0.5, 1.0].map(|strength| in_every_light(gpu, &shiny(ROUGH, strength), degrees));

		for (((light, none), (_, half)), (_, full)) in none.iter().zip(&half).zip(&full) {
			let place = format!("{light} at {degrees} degrees");
			assert!(
				none.texels.iter().all(|texel| texel[..3] == [0; 3]),
				"{place}: {:?}",
				none.middle()
			);
			let share = half.reflected() / full.reflected();
			assert!((share - 0.5).abs() < MOST_OFF, "{place}: {share}");
		}
	}
}

/// The alpha of glTF's `specularTexture` scales `specularFactor`, if the
/// material reads that texture anyway. One that it does not leaves the factor.
#[test]
fn a_shared_texture_says_how_strongly_a_surface_reflects() {
	const ROUGH: f32 = 0.4;
	const FACTOR: f32 = 0.5;
	const DIM: u8 = 102;
	const DIMMED: f32 = FACTOR * 0.4;
	const SHARED: &str = r#""metallicRoughnessTexture":{"index":0}"#;
	const COVERED: &str = r#""occlusionTexture":{"index":0}"#;
	const BESIDE: &str = r#""occlusionTexture":{"index":1}"#;

	let Some(gpu) = gpu() else { return };
	let holding = |alpha: u8| Picture::new(4, 4, |_, _| [255, 255, 0, alpha]).png();
	let images = [holding(DIM), holding(255)];

	for (surface, more, reads, strength) in [
		("", COVERED, r#""index":0"#, DIMMED),
		(SHARED, "", r#""index":0"#, DIMMED),
		(SHARED, COVERED, r#""index":0"#, DIMMED),
		(SHARED, BESIDE, r#""index":0"#, DIMMED),
		(SHARED, BESIDE, r#""index":1"#, FACTOR),
		("", BESIDE, r#""index":0"#, FACTOR),
		("", COVERED, r#""index":0,"texCoord":1"#, FACTOR),
		("", "", r#""index":0"#, FACTOR),
	] {
		let comma = |part: &str| if part.is_empty() { "" } else { "," };
		let material = format!(
			r#""pbrMetallicRoughness":{{"baseColorFactor":[0,0,0,1],"metallicFactor":0,"roughnessFactor":{ROUGH}{}{surface}}},{more}{}"extensions":{{"KHR_materials_specular":{{"specularFactor":{FACTOR},"specularTexture":{{{reads}}}}}}}"#,
			comma(surface),
			comma(more),
		);
		let textured = Card::new(4.0, 1.0, &material, &images);
		let textured = in_every_light(gpu, &textured, 45.0);
		let plain = in_every_light(gpu, &shiny(ROUGH, strength), 45.0);

		for ((light, textured), (_, plain)) in textured.iter().zip(&plain) {
			let most_off = textured.furthest(plain);
			assert!(most_off <= 1, "{light}, {most_off} off: {material}");
		}
	}
}

/// glTF's defaults, written out, look like a material that says nothing.
#[test]
fn default_reflections_can_be_written_out() {
	const PLAIN: &str = r#""pbrMetallicRoughness":{"baseColorFactor":[0.5,0.4,0.3,1],"metallicFactor":0.2,"roughnessFactor":0.4}"#;
	const WRITTEN_OUT: &str = r#","extensions":{"KHR_materials_specular":{"specularFactor":1,"specularColorFactor":[1,1,1]},"KHR_materials_ior":{"ior":1.5}}"#;

	let Some(gpu) = gpu() else { return };

	for degrees in [90.0, 30.0, 5.0] {
		let [plain, written_out] = [PLAIN.to_owned(), format!("{PLAIN}{WRITTEN_OUT}")]
			.map(|material| in_every_light(gpu, &Card::new(4.0, 1.0, &material, &[]), degrees));

		for ((light, plain), (_, written_out)) in plain.iter().zip(&written_out) {
			let most_off = plain.furthest(written_out);
			assert_eq!(most_off, 0, "{light} at {degrees} degrees");
		}
	}
}

/// A card with a normal map that leans all of it `degrees` to its right.
fn leaning(degrees: f32, material: &str) -> Card {
	let (up, out) = degrees.to_radians().sin_cos();
	let map = Picture::new(4, 4, |_, _| normal_texel(Vec3::new(up, 0.0, out)));
	let material = format!(r#"{material},"normalTexture":{{"index":0}}"#);
	Card::new(4.0, 1.0, &material, &[map.png()])
}

const MATTE: &str = r#""pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":1},"extensions":{"KHR_materials_specular":{"specularFactor":0}}"#;

/// A normal map can turn bumps to a light that is behind the surface itself.
#[test]
fn nothing_lights_bumps_from_behind() {
	const LEAN: f32 = 40.0;

	let Some(gpu) = gpu() else { return };
	let bump = leaning(LEAN, MATTE).load();
	let light = |degrees: f32| draw(gpu, &bump, &View::NEAR, sun(degrees), PIXELS).reflected();

	for behind in [-1.0, -10.0, -30.0] {
		assert!(light(behind) == 0.0, "lit from {behind} degrees");
	}

	if gpu.capabilities().is_modern() {
		let below = PunctualLight::point([1.0, 0.0, -0.1], GREEN, POWER, RANGE);
		let lit = draw_by_lamps(gpu, &bump, &View::NEAR, dark(), &[below], PIXELS);
		assert!(lit.reflected() == 0.0, "lit by a lamp behind it");
	}

	// It fades in from there, with no jump, and is all there once the sun is
	// as high over the surface as over the bump.
	let heights = [0.0, 0.5, 2.0, 5.0, 10.0, 20.0, 40.0];
	let lit = heights.map(light);
	assert!(lit.is_sorted(), "{lit:?}");
	assert!(lit[1] < 0.05 * lit[6], "{lit:?}");
	let along_the_bump = light(90.0 - LEAN / 2.0) / light(90.0 - LEAN);
	let expected = (LEAN / 2.0).to_radians().cos();
	assert!(
		(along_the_bump - expected).abs() < 0.02,
		"{along_the_bump}, not {expected}"
	);
}

/// Where the normal is not bent, light follows the plain cosine down to the
/// horizon.
#[test]
fn a_flat_surface_keeps_its_light() {
	let Some(gpu) = gpu() else { return };
	let flat = Card::new(4.0, 1.0, MATTE, &[]).load();
	let light = |degrees: f32| draw(gpu, &flat, &View::NEAR, sun(degrees), PIXELS).reflected();
	let straight_on = light(90.0);

	for degrees in [60.0_f32, 30.0, 10.0, 5.0] {
		let share = light(degrees) / straight_on;
		let expected = degrees.to_radians().sin();
		assert!((share - expected).abs() < 0.02, "{share} at {degrees}");
	}
}

/// A card that shines in the light of the sky, with occlusion of `covered` of
/// 255 all over.
fn in_a_corner(covered: u8, roughness: f32) -> Card {
	let map = Picture::new(4, 4, |_, _| [covered, 255, 0, 255]);
	let material = format!(
		r#""pbrMetallicRoughness":{{"baseColorFactor":[0,0,0,1],"metallicFactor":0,"roughnessFactor":{roughness}}},"occlusionTexture":{{"index":0}}"#
	);
	Card::new(4.0, 1.0, &material, &[map.png()])
}

/// What covers a surface leaves the light from straight ahead, and takes most
/// of what comes in along it.
#[test]
fn a_crease_reflects_least_at_a_glancing_angle() {
	const SKIN: f32 = 0.5;
	const MOSTLY_OPEN: u8 = 200;

	let Some(gpu) = gpu() else { return };
	let share = |covered: u8, degrees: f32| {
		let light = |card: Card| {
			let card = card.load();
			draw(gpu, &card, &viewer(degrees), sky(1.0), PIXELS).reflected()
		};
		light(in_a_corner(covered, SKIN)) / light(shiny(SKIN, 1.0))
	};

	for degrees in [90.0, 45.0, 5.0] {
		assert!(share(0, degrees) == 0.0, "all covered, at {degrees}");
		assert!(share(255, degrees) == 1.0, "open, at {degrees}");
	}

	let straight_on = share(MOSTLY_OPEN, 90.0);
	let glancing = share(MOSTLY_OPEN, 5.0);
	assert!(straight_on > 0.95, "{straight_on} straight on");
	assert!(glancing < 0.25, "{glancing} at a glancing angle");
}

/// A bump can be turned so far that the direction it reflects is below the
/// surface it is on. The sky is not there.
#[test]
fn a_bump_does_not_reflect_the_sky_from_below_its_surface() {
	let Some(gpu) = gpu() else { return };
	let metal = r#""pbrMetallicRoughness":{"metallicFactor":1,"roughnessFactor":0.1}"#;
	let light = |lean: f32| {
		let card = leaning(lean, metal).load();
		draw(gpu, &card, &View::NEAR, sky(0.5), PIXELS).reflected()
	};
	let above = light(30.0);
	let below = light(80.0);
	assert!(
		below < 0.02 * above,
		"{below} from below, {above} from above"
	);
}

/// Runs the shader's own function on the GPU, over the whole range it is for.
#[test]
fn fast_angles_are_as_close_as_the_shader_says() {
	const STEPS: u32 = 4096;
	const FURTHEST: f32 = 0.000_07;
	const RUN: &str = "
const PI: f32 = 3.14159265;
@group(0) @binding(0) var<storage, read_write> angles: array<f32>;
@compute @workgroup_size(1)
fn run(@builtin(global_invocation_id) id: vec3<u32>) {
	angles[id.x] = fast_acos(f32(id.x) / 4096.0);
}
";

	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_compute {
		return;
	}

	let device = gpu.device();
	let size = u64::from(STEPS + 1) * size_of::<f32>() as u64;
	let buffer = |usage| {
		device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("angles"),
			size,
			usage,
			mapped_at_creation: false,
		})
	};
	let angles = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
	let readable = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
	let source = [include_str!("../src/shader/brdf.wgsl"), RUN].concat();
	let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some("angles"),
		source: wgpu::ShaderSource::Wgsl(source.into()),
	});
	let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
		label: Some("angles"),
		layout: None,
		module: &module,
		entry_point: Some("run"),
		compilation_options: wgpu::PipelineCompilationOptions::default(),
		cache: None,
	});
	let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: Some("angles"),
		layout: &pipeline.get_bind_group_layout(0),
		entries: &[wgpu::BindGroupEntry {
			binding: 0,
			resource: angles.as_entire_binding(),
		}],
	});

	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
	pass.set_pipeline(&pipeline);
	pass.set_bind_group(0, &bind_group, &[]);
	pass.dispatch_workgroups(STEPS + 1, 1, 1);
	drop(pass);
	encoder.copy_buffer_to_buffer(&angles, 0, &readable, 0, size);
	gpu.queue().submit([encoder.finish()]);
	readable.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
	device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

	let mapped = readable.get_mapped_range(..).unwrap();
	let angles = mapped.as_chunks::<4>().0.iter().copied();

	for (step, angle) in angles.map(f32::from_le_bytes).enumerate() {
		let cosine = step as f32 / STEPS as f32;
		let off = (angle - cosine.acos()).abs();
		assert!(off < FURTHEST, "{off} radians off at {cosine}");
	}
}
