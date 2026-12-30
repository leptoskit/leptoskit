use std::sync::Arc;

use crate::AntiAliasing;
use crate::Asset;
use crate::AssetId;
use crate::Backdrop;
use crate::ContactShadows;
use crate::Gpu;
use crate::NodeId;
use crate::Op;
use crate::PostProcessConfig;
use crate::Transform;
use crate::lighting::ModernLightingState;
use crate::renderer::RenderTarget;
use crate::renderer::Renderer;
use crate::renderer::fixture;
use crate::renderer::water::Water;
use crate::shader::MeshShader;
use crate::shader::SurfaceKind;

const SIZE: u32 = 128;
/// A quarter turn, so that a card that lies stands up.
const UPRIGHT: [f32; 4] = [
	std::f32::consts::FRAC_1_SQRT_2,
	0.0,
	0.0,
	std::f32::consts::FRAC_1_SQRT_2,
];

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

/// Three cards full of holes, one behind the other, before a black backdrop.
fn leaves(gpu: &Gpu) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let world = renderer.world_mut();
	let asset = AssetId(1);
	world.apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 3.0),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
		Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			anti_aliasing: AntiAliasing::OverTime,
			contact_shadows: Some(ContactShadows::natural()),
			..PostProcessConfig::default()
		}),
		Op::LoadAsset {
			asset,
			path: "leaves.glb".to_owned(),
		},
	]);

	for index in 0..3u8 {
		let node = NodeId(1 + u32::from(index));
		let nearer = f32::from(index);
		let place = Transform::from_translation(nearer * 0.07, 0.0, nearer * 0.2);
		world.apply([
			Op::Spawn {
				node,
				asset: Some(asset),
				parent: None,
			},
			Op::SetTransform {
				node,
				transform: place.with_rotation(UPRIGHT),
			},
		]);
	}

	let card = fixture::cutout_card(1.6, 64, |column, row| (column / 8 + row / 8) % 2 == 0);
	world.asset_loaded(asset, Ok(Arc::new(Asset::from_slice(&card).unwrap())));
	renderer
}

fn draw(renderer: &mut Renderer, water: Option<&mut Water>) -> Vec<u8> {
	let texture = renderer.offscreen(SIZE, SIZE).unwrap();
	let color = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&color, wgpu::TextureFormat::Rgba8Unorm, SIZE, SIZE);
	renderer.advance(1.0 / 60.0);

	match water {
		Some(water) => renderer.render_with_water(&target, water),
		None => renderer.render(&target),
	}
	.unwrap();
	renderer.read_back(&texture).unwrap()
}

/// The shader of the meshes, but what it would light and then throw away comes out
/// red.
fn shader_that_shows_holes() -> String {
	let edits = [
		(
			"} else if (base.a < cutoff) {\n\t\t\tdiscard;",
			"} else if (base.a < cutoff) {\n\t\t\tis_hole = true;",
		),
		(
			"-> @location(0) vec4<f32> {\n\treturn mesh_fragment(in, front);",
			"-> @location(0) vec4<f32> {\n\tlet drawn = mesh_fragment(in, front);\n\t\
			 return select(drawn, vec4<f32>(0.5, 0.0, 0.0, 1.0), is_hole);",
		),
	];
	let source = MeshShader::Contact.source(SurfaceKind::Material);

	edits.into_iter().fold(source, |source, (from, to)| {
		assert_eq!(source.matches(from).count(), 1, "{from}");
		source.replace(from, to)
	}) + "\nvar<private> is_hole: bool = false;\n"
}

/// Water whose surface cuts through the cards.
fn water(gpu: &Gpu) -> Water {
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
	let mut water = Water::new(&sky.create_view(&wgpu::TextureViewDescriptor::default()));
	water.set_level(-0.3);
	water
}

/// The depth that was drawn first says where a leaf's holes are. To light them again
/// only to throw them away cost as much as the leaf.
#[test]
fn no_hole_in_a_leaf_is_lit() {
	let Some(gpu) = gpu() else { return };
	let shared = gpu.shared();
	let lighting =
		ModernLightingState::new(&gpu, &shared.morph_layout, &shared.material_layout, false)
			.unwrap();
	let source = shader_that_shows_holes();
	shared.set_contact_shader(gpu.device(), &lighting.group3_layout, source);

	for is_reflected in [false, true] {
		let mut water = is_reflected.then(|| water(&gpu));
		let picture = draw(&mut leaves(&gpu), water.as_mut());
		let count = |is: fn(&[u8; 4]) -> bool| {
			let pixels = picture.as_chunks::<4>().0;
			pixels.iter().filter(|pixel| is(pixel)).count()
		};
		let leaves = count(|[red, green, ..]| *green > 20 && green.abs_diff(*red) < 20);
		assert!(
			leaves > 2_000,
			"only {leaves} pixels show a leaf, {is_reflected}"
		);
		let holes = count(|[red, green, ..]| u32::from(*red) > 20 + 2 * u32::from(*green));
		assert_eq!(holes, 0, "pixels of holes are lit, {is_reflected}");
	}
}

/// Its reflection is drawn with the pipelines that the scene already has.
#[test]
fn water_that_comes_in_waits_for_nothing() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = leaves(&gpu);
	draw(&mut renderer, None);
	let pipelines = gpu.shared().only_pipelines();
	draw(&mut renderer, Some(&mut water(&gpu)));
	assert!(Arc::ptr_eq(&pipelines, &gpu.shared().only_pipelines()));
	assert_eq!(renderer.stats().waiting, 0);
}
