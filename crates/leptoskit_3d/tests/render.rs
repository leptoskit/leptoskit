//! Renders small scenes on the GPU and checks their pixels. Machines with no
//! GPU adapter (some CI runners) skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
#![recursion_limit = "256"]

mod support;

use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit_3d::glam::Mat3;
use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::*;
use support::fixture;

const SIZE: u32 = 64;

/// One device for every test, as an app has one per process.
fn gpu() -> Option<&'static Gpu> {
	static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
	GPU.get_or_init(|| match Gpu::headless() {
		Ok(gpu) => Some(gpu),
		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}

		Err(error) => panic!("{error}"),
	})
	.as_ref()
}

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
}

fn near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) -> bool {
	actual
		.iter()
		.zip(expected)
		.all(|(a, e)| a.abs_diff(e) <= tolerance)
}

/// What the shader writes for a linear colour on an 8-bit target without
/// sRGB encoding: Khronos PBR Neutral, then sRGB.
fn displayed(color: [f32; 3]) -> [u8; 4] {
	let x = color[0].min(color[1]).min(color[2]);
	let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
	let mut mapped = color.map(|value| value - offset);
	let peak = mapped[0].max(mapped[1]).max(mapped[2]);

	if peak >= 0.76 {
		let d = 1.0 - 0.76;
		let new_peak = 1.0 - d * d / (peak + d - 0.76);
		mapped = mapped.map(|value| value * new_peak / peak);

		let g = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
		mapped = mapped.map(|value| value + (new_peak - value) * g);
	}

	let encode = |value: f32| {
		let value = value.clamp(0.0, 1.0);
		let srgb = if value <= 0.003_130_8 {
			value * 12.92
		} else {
			1.055 * value.powf(1.0 / 2.4) - 0.055
		};

		(srgb * 255.0).round() as u8
	};
	[encode(mapped[0]), encode(mapped[1]), encode(mapped[2]), 255]
}

/// A renderer looking at the origin from 3 m along +z.
fn renderer(gpu: &Gpu) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	renderer.world_mut().apply([Op::SetCamera {
		transform: Transform::from_translation(0.0, 0.0, 3.0),
		fov_y: 0.8,
		near: 0.1,
		far: 50.0,
	}]);
	renderer
}

/// Loads `bytes` as asset `id` and spawns it as `node`.
fn spawn(renderer: &mut Renderer, id: u32, node: u32, bytes: &[u8]) -> Arc<Asset> {
	let asset = Arc::new(Asset::from_slice(bytes).unwrap());
	let world = renderer.world_mut();
	world.apply([
		Op::LoadAsset {
			asset: AssetId(id),
			path: format!("models/{id}.glb"),
		},
		Op::Spawn {
			node: NodeId(node),
			asset: Some(AssetId(id)),
			parent: None,
		},
	]);
	world.take_loads();
	world.asset_loaded(AssetId(id), Ok(asset.clone()));
	world.take_events();
	asset
}

fn draw(renderer: &mut Renderer) -> Image {
	renderer.advance(0.0);
	let pixels = renderer.render_to_rgba(SIZE, SIZE).unwrap();
	Image {
		pixels,
		width: SIZE,
	}
}

#[test]
fn an_unlit_cube_draws_its_colour_and_nothing_else() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([0.5, 0.25, 0.1, 1.0], false),
	);
	let image = draw(&mut renderer);
	let expected = displayed([0.5, 0.25, 0.1]);
	assert!(
		near(image.at(32, 32), expected, 2),
		"{:?} vs {expected:?}",
		image.at(32, 32)
	);
	assert_eq!(image.at(1, 1), [0; 4], "the background is transparent");
	let stats = renderer.stats();

	assert_eq!((stats.draws, stats.instances, stats.triangles), (1, 1, 12));
}

#[test]
fn the_backdrop_colour_clears_the_target() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	renderer
		.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 1.0, 1.0]))]);
	let image = draw(&mut renderer);
	assert_eq!(image.at(5, 5), [0, 0, 255, 255]);
	// The camera backdrop with no camera image is transparent.
	renderer
		.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Camera)]);
	assert_eq!(draw(&mut renderer).at(5, 5), [0; 4]);
}

#[test]
fn lit_faces_turned_to_the_light_are_brighter() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_cube());
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 2.0, 2.5)
				.with_rotation(glam::Quat::from_rotation_x(-0.67).to_array()),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		Op::SetLight(Light {
			direction: [0.0, -1.0, 0.0],
			shadow: 0.0,
			..Light::default()
		}),
	]);
	let image = draw(&mut renderer);
	// The top face fills the upper middle of the view; the front face the
	// lower middle.
	let top = image.at(32, 20);
	let front = image.at(32, 46);
	assert_eq!(top[3], 255);

	assert_eq!(front[3], 255);
	assert!(top[0] > front[0] + 40, "top {top:?} front {front:?}");
	assert!(front[0] > 10, "the environment lights the front: {front:?}");
}

#[test]
fn blended_and_faded_parts_are_translucent() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([1.0, 1.0, 1.0, 0.5], true),
	);
	let alpha = draw(&mut renderer).at(32, 32)[3];
	assert!((120..=136).contains(&alpha), "{alpha}");

	let mut renderer = self::renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetMaterial {
		node: NodeId(1),
		part: None,
		material: MaterialOverride {
			opacity: Some(0.25),
			..MaterialOverride::default()
		},
	}]);
	let alpha = draw(&mut renderer).at(32, 32)[3];
	assert!((56..=72).contains(&alpha), "{alpha}");
}

#[test]
fn additive_parts_add_their_light_to_what_is_behind() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	renderer
		.world_mut()
		.apply([Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.5, 1.0]))]);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([0.5, 0.0, 0.0, 1.0], false),
	);
	let backdrop = draw(&mut renderer).at(2, 2);
	// Drawn normally, the red cube covers the blue.
	let covered = draw(&mut renderer).at(32, 32);
	assert!(covered[2] < 8, "{covered:?}");

	renderer.world_mut().apply([Op::SetBlend {
		node: NodeId(1),
		part: None,
		blend: Blend::Additive,
	}]);
	let added = draw(&mut renderer).at(32, 32);
	assert!(
		near(added, [covered[0], 0, backdrop[2], 255], 2),
		"{added:?}"
	);

	// Its opacity scales the light it adds.
	renderer.world_mut().apply([Op::SetMaterial {
		node: NodeId(1),
		part: None,
		material: MaterialOverride {
			opacity: Some(0.5),
			..MaterialOverride::default()
		},
	}]);
	let dimmer = draw(&mut renderer).at(32, 32);
	assert!(dimmer[0] < added[0] && dimmer[0] > 8, "{dimmer:?}");
	assert_eq!(dimmer[2], backdrop[2]);

	// Over nothing it writes light with no alpha, for a premultiplied
	// compositor to add; back to normal, it covers again.
	let mut renderer = self::renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetBlend {
		node: NodeId(1),
		part: Some("cube".into()),
		blend: Blend::Additive,
	}]);
	let light = draw(&mut renderer).at(32, 32);
	assert!(light[0] > 200 && light[3] == 0, "{light:?}");
	renderer.world_mut().apply([Op::SetBlend {
		node: NodeId(1),
		part: None,
		blend: Blend::Normal,
	}]);
	assert_eq!(draw(&mut renderer).at(32, 32)[3], 255);
}

#[test]
fn material_overrides_tint_glow_and_rim() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetMaterial {
		node: NodeId(1),
		part: Some("cube".into()),
		material: MaterialOverride {
			color: Some([0.0, 0.5, 0.0, 1.0]),
			..MaterialOverride::default()
		},
	}]);
	let image = draw(&mut renderer);
	assert!(
		near(image.at(32, 32), displayed([0.0, 0.5, 0.0]), 2),
		"{:?}",
		image.at(32, 32)
	);
	renderer.world_mut().apply([Op::SetMaterial {
		node: NodeId(1),
		part: None,
		material: MaterialOverride {
			emissive: Some([0.0, 0.0, 1.0]),
			emissive_strength: Some(0.5),
			..MaterialOverride::default()
		},
	}]);
	let glowing = draw(&mut renderer).at(32, 32);

	assert!(near(glowing, displayed([0.0, 0.5, 0.5]), 2), "{glowing:?}");
}

#[test]
fn hidden_parts_and_removed_nodes_are_not_drawn() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetPartVisible {
		node: NodeId(1),
		part: "cube".into(),
		visible: false,
	}]);
	assert_eq!(draw(&mut renderer).at(32, 32), [0; 4]);
	renderer.world_mut().apply([
		Op::SetPartVisible {
			node: NodeId(1),
			part: "cube".into(),
			visible: true,
		},
		Op::Remove { node: NodeId(1) },
	]);
	assert_eq!(draw(&mut renderer).at(32, 32), [0; 4]);
	assert_eq!(renderer.stats().draws, 0);
}

#[test]
fn repeated_static_meshes_draw_instanced() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 0, &fixture::unlit_cube([1.0; 4], false));
	let mut ops = Vec::new();

	for index in 1..=99_u32 {
		ops.push(Op::Spawn {
			node: NodeId(index),
			asset: Some(AssetId(1)),
			parent: None,
		});
		ops.push(Op::SetTransform {
			node: NodeId(index),
			transform: Transform::from_translation(
				(index % 10) as f32 * 0.2 - 1.0,
				(index / 10) as f32 * 0.2 - 1.0,
				-2.0,
			)
			.with_scale(0.1),
		});
	}

	renderer.world_mut().apply(ops);

	draw(&mut renderer);
	let stats = renderer.stats();
	assert_eq!(stats.instances, 100);
	assert_eq!(stats.draws, 1, "{stats:?}");
}

#[test]
fn what_no_view_sees_is_culled() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::from_translation(0.0, 0.0, 10.0),
	}]);
	draw(&mut renderer);
	let stats = renderer.stats();
	assert_eq!((stats.draws, stats.culled), (0, 1));
}

#[test]
fn skinned_meshes_follow_their_animation() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::rig());
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 1.0, 4.0),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		Op::SetLight(Light {
			shadow: 0.0,
			..Light::default()
		}),
	]);
	// (-0.65, 0.8) is left of the body at rest and inside it once the arm
	// has turned its top 90° to the left.
	let probe = |renderer: &Renderer| {
		let (view, projection) = (
			glam::camera::rh::view::look_to_mat4(Vec3::new(0.0, 1.0, 4.0), Vec3::NEG_Z, Vec3::Y),
			glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 50.0),
		);
		let _ = renderer;
		let clip = projection * view * Vec3::new(-0.65, 0.8, 0.0).extend(1.0);
		let ndc = clip.truncate() / clip.w;
		(
			((ndc.x * 0.5 + 0.5) * SIZE as f32) as u32,
			((0.5 - ndc.y * 0.5) * SIZE as f32) as u32,
		)
	};
	let (x, y) = probe(&renderer);
	let image = draw(&mut renderer);
	assert_eq!(image.at(x, y)[3], 0, "nothing there at rest");

	assert_eq!(image.at(32, 40)[3], 255, "the body is drawn");
	renderer.world_mut().apply([Op::Play {
		node: NodeId(1),
		play: Play::new("raise").once(),
	}]);

	for _ in 0..70 {
		renderer.advance(1.0 / 60.0);
	}

	let pixels = renderer.render_to_rgba(SIZE, SIZE).unwrap();
	let image = Image {
		pixels,
		width: SIZE,
	};
	assert_eq!(image.at(x, y)[3], 255, "the raised half is there");
	assert!(
		image.at(x, y)[0] > image.at(x, y)[2],
		"it is the red body: {:?}",
		image.at(x, y)
	);
}

#[test]
fn morph_targets_reshape_meshes() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::rig());
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 1.8, 2.0),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		Op::SetPartVisible {
			node: NodeId(1),
			part: "body".into(),
			visible: false,
		},
	]);
	// The head is 0.4 m wide: at 2 m it spans about 12 of 64 pixels; grown,
	// about 18.
	let width = |image: &Image| (0..SIZE).filter(|x| image.at(*x, 32)[3] > 0).count();
	let rest = width(&draw(&mut renderer));
	renderer.world_mut().apply([Op::SetMorphWeight {
		node: NodeId(1),
		part: None,
		target: "grow".into(),
		weight: 1.0,
	}]);
	let grown = width(&draw(&mut renderer));

	assert!(
		grown as f32 > rest as f32 * 1.35,
		"rest {rest} grown {grown}"
	);
	renderer.world_mut().apply([Op::SetMorphWeight {
		node: NodeId(1),
		part: None,
		target: "grow".into(),
		weight: 0.0,
	}]);
	assert_eq!(width(&draw(&mut renderer)), rest);
}

#[test]
fn models_cast_a_soft_shadow_on_their_ground() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(0.0, 0.5, 0.0),
		},
		// Far above, looking straight down, with a narrow view: nearly
		// orthographic, so the shadow on the ground shows around the cube.
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 10.0, 0.0).with_rotation(
				glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2).to_array(),
			),
			fov_y: 0.3,
			near: 0.1,
			far: 50.0,
		},
	]);
	let image = draw(&mut renderer);
	assert_eq!(image.at(32, 32)[3], 255);
	let edge = (0..32)
		.map(|x| image.at(x, 32))
		.find(|pixel| pixel[3] > 0 && pixel[3] < 255);
	assert!(
		edge.is_some_and(|pixel| pixel[0] == 0),
		"a dark, soft edge: {edge:?}"
	);

	assert_eq!(renderer.stats().shadows, 1);
	renderer.world_mut().apply([Op::SetShadow {
		node: NodeId(1),
		cast: false,
	}]);
	draw(&mut renderer);
	assert_eq!(renderer.stats().shadows, 0);
}

fn solid_texture(gpu: &Gpu, format: wgpu::TextureFormat, texel: &[u8]) -> wgpu::TextureView {
	let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: None,
		size: wgpu::Extent3d {
			width: 4,
			height: 4,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});
	let bytes = texel.repeat(16);
	gpu.queue().write_texture(
		texture.as_image_copy(),
		&bytes,
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(texel.len() as u32 * 4),
			rows_per_image: None,
		},
		texture.size(),
	);
	texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Renders into a fresh target with these views, background, and
/// occlusion.
fn render_with(
	renderer: &mut Renderer,
	views: &[ViewParams],
	background: Background<'_>,
	occlusion: Option<Occlusion<'_>>,
) -> Image {
	renderer.advance(0.0);
	let texture = renderer.offscreen(SIZE, SIZE).unwrap();
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget {
		views,
		background,
		occlusion,
		..RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, SIZE, SIZE)
	};
	renderer.render(&target).unwrap();
	Image {
		pixels: renderer.read_back(&texture).unwrap(),
		width: SIZE,
	}
}

#[test]
fn camera_images_draw_behind_the_scene() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([0.5, 0.25, 0.1, 1.0], false),
	);
	let rgba = solid_texture(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, &[0, 255, 0, 255]);
	let background = Background::Camera(CameraImage {
		planes: CameraPlanes::Rgba(&rgba),
		transform: Mat3::IDENTITY,
	});
	let image = render_with(&mut renderer, &[], background, None);
	assert!(
		near(image.at(2, 2), [0, 255, 0, 255], 1),
		"{:?}",
		image.at(2, 2)
	);
	assert!(
		near(image.at(32, 32), displayed([0.5, 0.25, 0.1]), 2),
		"the scene draws over it"
	);

	// Luma 0.5 with neutral chroma is mid grey in sRGB.
	let y = solid_texture(gpu, wgpu::TextureFormat::R8Unorm, &[128]);
	let cbcr = solid_texture(gpu, wgpu::TextureFormat::Rg8Unorm, &[128, 128]);
	let background = Background::Camera(CameraImage {
		planes: CameraPlanes::YCbCr { y: &y, cbcr: &cbcr },
		transform: Mat3::IDENTITY,
	});
	let image = render_with(&mut renderer, &[], background, None);
	assert!(
		near(image.at(2, 2), [128, 128, 128, 255], 2),
		"{:?}",
		image.at(2, 2)
	);
}

#[test]
fn real_world_depth_hides_what_is_behind_it() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	// The cube's front face is 2.5 m from the camera.
	let near_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &1.0_f32.to_le_bytes());
	let far_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &10.0_f32.to_le_bytes());
	let unknown = solid_texture(gpu, wgpu::TextureFormat::R32Float, &0.0_f32.to_le_bytes());

	for (depth, visible) in [(&near_wall, false), (&far_wall, true), (&unknown, true)] {
		let occlusion = Occlusion {
			depth,
			transform: Mat3::IDENTITY,
			scale: 1.0,
			tolerance: 0.05,
		};

		let image = render_with(&mut renderer, &[], Background::Scene, Some(occlusion));
		assert_eq!(image.at(32, 32)[3] == 255, visible);
	}
}

#[test]
fn stereo_views_draw_side_by_side_or_into_layers() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::IDENTITY.with_scale(0.4),
	}]);
	let projection = glam::camera::rh::proj::directx::perspective(0.8, 0.5, 0.1, 50.0);
	let eye = |x: f32, viewport: [f32; 4]| ViewParams {
		view: glam::camera::rh::view::look_to_mat4(Vec3::new(x, 0.0, 3.0), Vec3::NEG_Z, Vec3::Y),
		projection,
		viewport,
	};
	let views = [
		eye(-0.03, [0.0, 0.0, 32.0, 64.0]),
		eye(0.03, [32.0, 0.0, 32.0, 64.0]),
	];
	let image = render_with(&mut renderer, &views, Background::Scene, None);

	assert_eq!(image.at(16, 32)[3], 255, "the left eye");
	assert_eq!(image.at(48, 32)[3], 255, "the right eye");
	assert_eq!(image.at(31, 32)[3], 0, "between them");
	assert_eq!(renderer.stats().draws, 1);

	let left = renderer.offscreen(32, 64).unwrap();
	let right = renderer.offscreen(32, 64).unwrap();
	let views_of = [
		left.create_view(&wgpu::TextureViewDescriptor::default()),
		right.create_view(&wgpu::TextureViewDescriptor::default()),
	];
	let layers = [&views_of[0], &views_of[1]];
	let full = [
		eye(-0.03, [0.0, 0.0, 32.0, 64.0]),
		eye(0.03, [0.0, 0.0, 32.0, 64.0]),
	];
	let target = RenderTarget {
		color: TargetColor::Layers(&layers),
		format: wgpu::TextureFormat::Rgba8Unorm,
		size: [32, 64],
		views: &full,
		background: Background::Color([1.0, 0.0, 0.0, 1.0]),
		occlusion: None,
	};
	renderer.render(&target).unwrap();

	for texture in [&left, &right] {
		let pixels = renderer.read_back(texture).unwrap();
		let image = Image { pixels, width: 32 };
		assert_eq!(image.at(16, 32)[3], 255);
		assert_eq!(image.at(0, 0), [255, 0, 0, 255]);
	}

	let mismatched = RenderTarget {
		views: &full[..1],
		..target
	};
	assert!(matches!(
		renderer.render(&mismatched),
		Err(Error::Target(_))
	));
}

#[test]
fn srgb_targets_show_the_same_colours() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([0.5, 0.25, 0.1, 1.0], false),
	);
	renderer.advance(0.0);
	let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: None,
		size: wgpu::Extent3d {
			width: SIZE,
			height: SIZE,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Bgra8UnormSrgb,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
		view_formats: &[],
	});
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	renderer
		.render(&RenderTarget::new(
			&view,
			wgpu::TextureFormat::Bgra8UnormSrgb,
			SIZE,
			SIZE,
		))
		.unwrap();
	let image = Image {
		pixels: renderer.read_back(&texture).unwrap(),
		width: SIZE,
	};

	assert!(
		near(image.at(32, 32), displayed([0.5, 0.25, 0.1]), 2),
		"{:?}",
		image.at(32, 32)
	);
}

#[test]
fn renderers_on_one_device_share_uploaded_assets() {
	// A device of its own, so other tests' uploads do not count.
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,

		Err(error) if error.is_unavailable() => return eprintln!("skipping: {error}"),
		Err(error) => panic!("{error}"),
	};

	let gpu = &gpu;
	let asset = Arc::new(Asset::from_slice(&fixture::rig()).unwrap());
	let mut first = renderer(gpu);
	let mut second = renderer(gpu);

	for renderer in [&mut first, &mut second] {
		let world = renderer.world_mut();
		world.apply([
			Op::LoadAsset {
				asset: AssetId(1),
				path: "models/rig.glb".into(),
			},
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
		]);

		world.take_loads();
		world.asset_loaded(AssetId(1), Ok(asset.clone()));
		draw(renderer);
	}

	assert_eq!(gpu.uploaded_assets(), 1, "both scenes draw one copy");
	draw(&mut first);
	draw(&mut second);
	assert_eq!(gpu.uploaded_assets(), 1, "drawing again uploads nothing");

	let next = Arc::new(Asset::from_slice(&fixture::rig()).unwrap());
	first.world_mut().prepare_model(&next);
	draw(&mut first);
	assert_eq!(gpu.uploaded_assets(), 2, "one is ready that nothing shows");
	first.world_mut().swap_model(NodeId(1), &next);
	draw(&mut first);
	assert_eq!(gpu.uploaded_assets(), 2);

	drop((first, second, asset, next));
	assert_eq!(gpu.uploaded_assets(), 0, "a copy no scene holds is let go");
}

#[test]
fn degenerate_targets_are_refused_or_skipped() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	let texture = renderer.offscreen(4, 4).unwrap();
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let empty = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, 0, 4);
	assert_eq!(renderer.render(&empty).unwrap(), FrameStats::default());
	let huge = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, 1 << 20, 4);
	assert!(matches!(
		renderer.render(&huge),
		Err(Error::TooLarge { .. })
	));

	let views = [ViewParams {
		view: Mat4::IDENTITY,
		projection: Mat4::IDENTITY,
		viewport: [0.0, 0.0, 4.0, 4.0],
	}; MAX_VIEWS + 1];
	let crowded = RenderTarget {
		views: &views,
		..RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, 4, 4)
	};
	assert!(matches!(renderer.render(&crowded), Err(Error::Target(_))));
}

/// Pure red ink, `pixels` wide on the test's 64-pixel view, with no wobble.
fn red_ink(pixels: f32) -> Ink {
	Ink {
		color: [1.0, 0.0, 0.0],
		width: pixels / SIZE as f32 * 1000.0,
		wobble: 0.0,
		..Ink::default()
	}
}

fn style(shading: Shading, ink: Option<Ink>) -> Op {
	Op::SetStyle(Style { shading, ink })
}

/// Whether a pixel is mostly red ink: covered at least half way, with red
/// well above green and blue. The line's antialiased edges count.
fn is_ink(pixel: [u8; 4]) -> bool {
	pixel[3] >= 128
		&& pixel[0] >= pixel[1].saturating_add(60)
		&& pixel[0] >= pixel[2].saturating_add(60)
}

/// The runs of ink along row `y`, as their first column and length.
fn ink_runs(image: &Image, y: u32) -> Vec<(u32, u32)> {
	let mut runs: Vec<(u32, u32)> = Vec::new();

	for x in 0..image.width {
		if !is_ink(image.at(x, y)) {
			continue;
		}

		match runs.last_mut() {
			Some((start, length)) if *start + *length == x => *length += 1,
			_ => runs.push((x, 1)),
		}
	}

	runs
}

fn ink_count(image: &Image) -> usize {
	image
		.pixels
		.as_chunks::<4>()
		.0
		.iter()
		.filter(|pixel| is_ink(**pixel))
		.count()
}

/// The lit sphere, twice its size, lit from +x (the right of the view)
/// with no shadow under it.
fn lit_sphere(gpu: &Gpu, ink: Option<f32>) -> Renderer {
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(48, ink));
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_scale(2.0),
		},
		Op::SetLight(Light {
			direction: [-1.0, 0.0, 0.0],
			shadow: 0.0,
			..Light::default()
		}),
	]);
	renderer
}

fn flat_toon(bands: u8) -> Toon {
	Toon {
		bands,
		specular: 0.0,
		..Toon::default()
	}
}

#[test]
fn the_default_style_draws_as_before() {
	let Some(gpu) = gpu() else { return };

	for bytes in [
		fixture::lit_cube(),
		fixture::rig(),
		fixture::lit_sphere(48, Some(1.0)),
	] {
		let mut renderer = renderer(gpu);
		spawn(&mut renderer, 1, 1, &bytes);
		renderer.world_mut().apply([Op::SetCamera {
			transform: Transform::from_translation(0.3, 1.0, 3.5),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		}]);
		let before = draw(&mut renderer).pixels;
		renderer.world_mut().apply([Op::SetStyle(Style::default())]);
		assert_eq!(draw(&mut renderer).pixels, before);
		assert_eq!(renderer.stats().outlines, 0);

		// A style set and taken away leaves nothing behind.
		renderer
			.world_mut()
			.apply([Op::SetStyle(Style::hand_drawn())]);
		assert_ne!(draw(&mut renderer).pixels, before);
		renderer.world_mut().apply([Op::SetStyle(Style::default())]);
		assert_eq!(draw(&mut renderer).pixels, before);
	}
}

#[test]
fn toon_shading_bands_the_light() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	let plateaus = |image: &Image| {
		let row: Vec<[u8; 4]> = (0..SIZE)
			.map(|x| image.at(x, 32))
			.filter(|pixel| pixel[3] == 255)
			.collect();
		let mut levels: Vec<[u8; 4]> = Vec::new();
		let mut steps = 0;

		for pair in row.windows(2) {
			if !near(pair[0], pair[1], 2) {
				steps += 1;
			}
		}

		for pixel in &row {
			if !levels.iter().any(|level| near(*level, *pixel, 2)) {
				levels.push(*pixel);
			}
		}

		(levels.len(), steps, row.len())
	};
	let smooth = draw(&mut renderer);
	let (levels, ..) = plateaus(&smooth);
	assert!(
		levels > 10,
		"physically based light is a gradient: {levels}"
	);

	for bands in [2, 3, 4] {
		renderer
			.world_mut()
			.apply([style(Shading::Toon(flat_toon(bands)), None)]);
		let image = draw(&mut renderer);
		let (levels, steps, width) = plateaus(&image);
		assert!(width > 40, "{width}");
		// One level a band, and between them edges a pixel or two wide.
		assert!(
			levels >= usize::from(bands)
				&& levels <= usize::from(bands) + 2 * (usize::from(bands) - 1),
			"{bands} bands: {levels} levels"
		);
		assert!(
			steps <= 2 * (usize::from(bands) - 1),
			"{bands} bands: {steps} steps"
		);
		// The lit side is the brighter.
		assert!(image.at(52, 32)[0] > image.at(12, 32)[0] + 20);
	}
}

#[test]
fn toon_shadow_takes_the_shade_tint() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_cube());
	// The light comes from behind, so the face the camera sees is in shade.
	renderer.world_mut().apply([Op::SetLight(Light {
		direction: [0.0, 0.0, 1.0],
		shadow: 0.0,
		..Light::default()
	})]);
	let grey = draw(&mut renderer).at(32, 32);
	assert!(
		grey[0].abs_diff(grey[2]) <= 6,
		"physically based shade is grey: {grey:?}"
	);
	renderer.world_mut().apply([style(
		Shading::Toon(Toon {
			shade: [0.2, 0.3, 0.9],
			..flat_toon(3)
		}),
		None,
	)]);
	let tinted = draw(&mut renderer).at(32, 32);

	assert!(tinted[2] > tinted[0] + 40, "{tinted:?}");
	assert!(tinted[2] > tinted[1] + 20, "{tinted:?}");
}

#[test]
fn outlines_ring_the_silhouette_in_ink() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	let image = draw(&mut renderer);
	assert!(!is_ink(image.at(32, 32)), "the middle is the sphere");
	assert_eq!(image.at(1, 1), [0; 4], "outside the line is clear");
	let runs = ink_runs(&image, 32);
	assert_eq!(runs.len(), 2, "{runs:?}");

	for (_, length) in &runs {
		assert!((2..=4).contains(length), "a 3-pixel line: {runs:?}");
	}

	// The line is outside the sphere's own silhouette: the sphere, with
	// no ink, ends where the line begins.
	renderer.world_mut().apply([Op::SetStyle(Style::default())]);
	let plain = draw(&mut renderer);
	let (left, _) = runs[0];
	let (right, length) = runs[1];
	assert_eq!(plain.at(left, 32)[3], 0, "{runs:?}");
	assert_eq!(plain.at(right + length - 1, 32)[3], 0, "{runs:?}");
	let stats = renderer.stats();
	assert_eq!(stats.outlines, 0);

	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	draw(&mut renderer);
	assert_eq!(renderer.stats().outlines, 1);
	assert_eq!(
		renderer.stats().draws,
		1,
		"the line is not a draw of its own"
	);

	// Ink of no width draws no outline.
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(0.0)))]);
	assert_eq!(ink_count(&draw(&mut renderer)), 0);
	assert_eq!(renderer.stats().outlines, 0);
}

#[test]
fn outline_width_holds_in_screen_space() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	let near_runs = ink_runs(&draw(&mut renderer), 32);
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::from_translation(0.0, 0.0, -3.0).with_scale(2.0),
	}]);
	let far_runs = ink_runs(&draw(&mut renderer), 32);
	assert_eq!(near_runs.len(), 2);
	assert_eq!(far_runs.len(), 2);

	assert!(
		far_runs[0].0 > near_runs[0].0 + 5,
		"the sphere is smaller: {far_runs:?}"
	);

	for (near_run, far_run) in near_runs.iter().zip(&far_runs) {
		assert!(
			near_run.1.abs_diff(far_run.1) <= 1,
			"{near_runs:?} {far_runs:?}"
		);
	}
}

#[test]
fn heavier_lines_fall_on_the_shadow_side() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([style(
		Shading::Pbr,
		Some(Ink {
			shade_weight: 2.0,
			..red_ink(2.0)
		}),
	)]);
	let runs = ink_runs(&draw(&mut renderer), 32);
	let [(_, shaded), (_, lit)] = runs[..] else {
		panic!("{runs:?}")
	};
	assert!(shaded >= lit + 2, "{runs:?}");
}

#[test]
fn hard_edged_meshes_outline_without_gaps() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::unlit_cube([1.0; 4], false));
	// Corner on: the (1, 1, 1) diagonal points at the camera.
	let rotation = glam::Quat::from_rotation_arc(Vec3::ONE.normalize(), Vec3::Z);
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_rotation(rotation.to_array()),
		},
		style(Shading::Pbr, Some(red_ink(3.0))),
		Op::SetInk {
			node: NodeId(1),
			part: None,
			ink: PartInk {
				weight: Some(1.0),
				color: None,
			},
		},
	]);
	let image = draw(&mut renderer);
	let mut touching = Vec::new();

	for y in 1..SIZE - 1 {
		for x in 1..SIZE - 1 {
			let pixel = image.at(x, y);

			if pixel[3] != 255 || pixel[1] < 150 {
				continue;
			}

			let clear = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
				.into_iter()
				.any(|(x, y)| image.at(x, y)[3] < 128);

			if clear {
				touching.push((x, y));
			}
		}
	}

	assert!(
		touching.is_empty(),
		"the cube meets the background at {touching:?}"
	);
	assert!(ink_count(&image) > 100);
}

#[test]
fn skinned_and_morphed_parts_carry_their_outline() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::character(4));
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 1.0, 3.0),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		style(Shading::Pbr, Some(red_ink(2.0))),
	]);
	let weigh = |renderer: &mut Renderer, weight: f32| {
		renderer.world_mut().apply([Op::SetMorphWeight {
			node: NodeId(1),
			part: None,
			target: "wide".into(),
			weight,
		}]);
		ink_runs(&draw(renderer), 32)
	};
	let thin = weigh(&mut renderer, 0.0);
	let wide = weigh(&mut renderer, 1.0);
	assert_eq!(thin.len(), 2, "{thin:?}");

	assert_eq!(wide.len(), 2, "{wide:?}");
	assert!(wide[0].0 + 2 <= thin[0].0, "{thin:?} {wide:?}");
	assert!(wide[1].0 >= thin[1].0 + 2, "{thin:?} {wide:?}");

	for (thin, wide) in thin.iter().zip(&wide) {
		assert!(thin.1.abs_diff(wide.1) <= 1, "the line keeps its width");
	}

	// Swaying, the line goes with the skin.
	renderer.world_mut().apply([Op::Play {
		node: NodeId(1),
		play: Play::new("sway"),
	}]);
	renderer.advance(0.2);
	let image = draw(&mut renderer);
	assert!(ink_count(&image) > 50);
	assert_eq!(renderer.stats().outlines, 1);
}

#[test]
fn blended_additive_unlit_and_unweighted_parts_draw_no_line() {
	let Some(gpu) = gpu() else { return };
	let weight = |weight| Op::SetInk {
		node: NodeId(1),
		part: None,
		ink: PartInk {
			weight: Some(weight),
			color: None,
		},
	};
	let cases: [(Vec<u8>, Vec<Op>, bool); 7] = [
		(fixture::lit_cube(), Vec::new(), true),
		(fixture::lit_cube(), vec![weight(0.0)], false),
		(fixture::unlit_cube([1.0; 4], false), Vec::new(), false),
		(
			fixture::unlit_cube([1.0; 4], false),
			vec![weight(1.0)],
			true,
		),
		(
			fixture::unlit_cube([1.0, 1.0, 1.0, 0.5], true),
			Vec::new(),
			false,
		),
		(
			fixture::lit_cube(),
			vec![Op::SetMaterial {
				node: NodeId(1),
				part: None,
				material: MaterialOverride {
					opacity: Some(0.5),
					..MaterialOverride::default()
				},
			}],
			false,
		),
		(
			fixture::lit_cube(),
			vec![Op::SetBlend {
				node: NodeId(1),
				part: None,
				blend: Blend::Additive,
			}],
			false,
		),
	];

	for (index, (bytes, ops, lined)) in cases.into_iter().enumerate() {
		let mut renderer = renderer(gpu);
		spawn(&mut renderer, 1, 1, &bytes);
		renderer
			.world_mut()
			.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
		renderer.world_mut().apply(ops);
		let image = draw(&mut renderer);
		assert_eq!(ink_count(&image) > 0, lined, "case {index}");
		assert_eq!(renderer.stats().outlines, u32::from(lined), "case {index}");
	}
}

#[test]
fn per_vertex_weights_taper_the_line() {
	let Some(gpu) = gpu() else { return };
	let mut widths = Vec::new();

	for red in [0.0, 0.5, 1.0] {
		let mut renderer = lit_sphere(gpu, Some(red));
		renderer
			.world_mut()
			.apply([style(Shading::Pbr, Some(red_ink(2.0)))]);
		let runs = ink_runs(&draw(&mut renderer), 32);
		widths.push(runs.iter().map(|(_, length)| *length).sum::<u32>());
	}

	assert_eq!(widths[0], 0, "a red of 0 draws no line: {widths:?}");
	assert!(
		(4..=7).contains(&widths[1]),
		"0.5 is the part's line: {widths:?}"
	);
	assert!(
		widths[2] >= widths[1] + 3,
		"1 is twice as heavy: {widths:?}"
	);
}

#[test]
fn parts_too_small_to_see_are_not_outlined() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_cube());
	renderer.world_mut().apply([
		style(Shading::Pbr, Some(red_ink(2.0))),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_scale(0.02),
		},
	]);
	draw(&mut renderer);
	let stats = renderer.stats();
	assert_eq!((stats.draws, stats.outlines), (1, 0));
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::IDENTITY.with_scale(0.5),
	}]);

	draw(&mut renderer);
	assert_eq!(renderer.stats().outlines, 1);
}

#[test]
fn real_world_depth_hides_lines_too() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_cube());
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	let near_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &1.0_f32.to_le_bytes());
	let far_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &10.0_f32.to_le_bytes());

	for (depth, visible) in [(&near_wall, false), (&far_wall, true)] {
		let occlusion = Occlusion {
			depth,
			transform: Mat3::IDENTITY,
			scale: 1.0,
			tolerance: 0.05,
		};
		let image = render_with(&mut renderer, &[], Background::Scene, Some(occlusion));
		assert_eq!(ink_count(&image) > 0, visible);
	}
}

#[test]
fn the_boil_steps_and_holds() {
	let Some(gpu) = gpu() else { return };
	let boiling = style(
		Shading::Pbr,
		Some(Ink {
			wobble: 1.0,
			boil: 4.0,
			seed: 3,
			..red_ink(4.0)
		}),
	);
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([boiling.clone()]);

	for _ in 0..4 {
		renderer.advance(0.25);
	}

	// One second in: step 4 of a boil at 4 a second.
	let first = draw(&mut renderer).pixels;
	assert_eq!(
		draw(&mut renderer).pixels,
		first,
		"the same time, the same line"
	);
	assert!(!renderer.world().needs_frame(), "a boil asks for no frames");
	renderer.advance(0.2);
	assert_eq!(draw(&mut renderer).pixels, first, "held within a step");
	renderer.advance(0.1);
	let next = draw(&mut renderer).pixels;
	assert_ne!(next, first, "drawn afresh at the next step");

	// Another scene at the same time draws the same line.
	let mut again = lit_sphere(gpu, None);
	again.world_mut().apply([boiling]);

	for _ in 0..4 {
		again.advance(0.25);
	}

	assert_eq!(draw(&mut again).pixels, first);
}

#[test]
fn wobble_varies_the_line_along_the_surface() {
	let Some(gpu) = gpu() else { return };
	let widths = |wobble: f32| {
		let mut renderer = lit_sphere(gpu, None);
		renderer.world_mut().apply([style(
			Shading::Pbr,
			Some(Ink {
				wobble,
				..red_ink(4.0)
			}),
		)]);
		let image = draw(&mut renderer);
		(8..56)
			.filter_map(|y| ink_runs(&image, y).first().map(|(_, length)| *length))
			.collect::<Vec<_>>()
	};
	let even = widths(0.0);
	let wobbly = widths(1.0);
	let spread = |widths: &[u32]| widths.iter().max().unwrap() - widths.iter().min().unwrap();
	assert!(spread(&wobbly) > spread(&even), "{even:?} {wobbly:?}");
}

#[test]
fn inner_lines_and_hatching_ink_the_surface() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	let toon = Shading::Toon(flat_toon(3));
	renderer
		.world_mut()
		.apply([style(toon, Some(red_ink(2.0)))]);
	let plain = ink_count(&draw(&mut renderer));

	// The facing line inks the sphere's rim inside its outline.
	renderer.world_mut().apply([style(
		toon,
		Some(Ink {
			facing: 1.0,
			..red_ink(2.0)
		}),
	)]);
	let image = draw(&mut renderer);
	assert!(
		ink_count(&image) > plain + 20,
		"{plain} {}",
		ink_count(&image)
	);
	assert!(!is_ink(image.at(32, 32)));

	// Hatching inks the darkest band, on the left, and nothing on the
	// right. Its lines are fixed to the surface, 60 to a metre of the
	// model, and fade out where they would crowd closer than a few pixels:
	// at 64 pixels the sphere is too small to hatch, so this draws it at
	// 512.
	let mut hatched = |hatch: f32| {
		renderer.world_mut().apply([style(
			Shading::Toon(Toon {
				hatch,
				..flat_toon(3)
			}),
			Some(red_ink(2.0)),
		)]);
		renderer.advance(0.0);
		Image {
			pixels: renderer.render_to_rgba(512, 512).unwrap(),
			width: 512,
		}
	};
	let count = |image: &Image, columns: std::ops::Range<u32>| {
		columns
			.flat_map(|x| (160..352).map(move |y| (x, y)))
			.filter(|(x, y)| is_ink(image.at(*x, *y)))
			.count()
	};
	let clean = hatched(0.0);
	let image = hatched(1.0);
	assert_eq!(count(&clean, 112..224), 0);
	assert!(
		count(&image, 112..224) > 1000,
		"{}",
		count(&image, 112..224)
	);
	assert_eq!(count(&image, 320..400), 0, "the lit side is clear");

	// Lines come and go along a row in the shade: they are lines, not a
	// tint.
	let row: Vec<bool> = (112..224).map(|x| is_ink(image.at(x, 256))).collect();
	let changes = row.windows(2).filter(|pair| pair[0] != pair[1]).count();
	assert!(changes >= 8, "{changes}");
}

#[test]
fn stereo_views_ink_each_eye() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_scale(0.8),
		},
		style(Shading::Pbr, Some(red_ink(3.0))),
	]);
	let projection = glam::camera::rh::proj::directx::perspective(0.8, 0.5, 0.1, 50.0);
	let eye = |x: f32, viewport: [f32; 4]| ViewParams {
		view: glam::camera::rh::view::look_to_mat4(Vec3::new(x, 0.0, 3.0), Vec3::NEG_Z, Vec3::Y),
		projection,
		viewport,
	};
	let views = [
		eye(-0.03, [0.0, 0.0, 32.0, 64.0]),
		eye(0.03, [32.0, 0.0, 32.0, 64.0]),
	];
	let image = render_with(&mut renderer, &views, Background::Scene, None);
	let runs = ink_runs(&image, 32);

	assert_eq!(runs.len(), 4, "two edges in each eye: {runs:?}");

	for (_, length) in &runs {
		assert!((2..=4).contains(length), "{runs:?}");
	}

	assert_eq!(
		renderer.stats().outlines,
		1,
		"one outline draw for both eyes"
	);
}

/// A single lit quad at z = 0 facing -z (back-facing to a camera at +z),
/// double-sided, with optional `COLOR_1` red weight and alpha mode.
fn back_facing_quad(color: [f32; 4], alpha_mode: &str, ink_red: Option<f32>) -> Vec<u8> {
	let mut builder = fixture::Builder::default();
	// Wound clockwise when viewed from +z (so outward normal is -z, front face
	// away from camera).
	let positions: Vec<f32> = vec![
		-0.5, -0.5, 0.0, -0.5, 0.5, 0.0, 0.5, 0.5, 0.0, 0.5, -0.5, 0.0,
	];
	let normals: Vec<f32> = vec![
		0.0, 0.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, -1.0,
	];
	let indices: Vec<u16> = vec![0, 1, 2, 0, 2, 3];
	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let color_1 = ink_red.map_or(String::new(), |red| {
		let values: Vec<f32> = (0..4).flat_map(|_| [red, 0.0, 0.0, 1.0]).collect();
		format!(r#","COLOR_1":{}"#, builder.floats(&values, 4, false))
	});

	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"quad","mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}{color_1}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"mat","pbrMetallicRoughness":{{"baseColorFactor":{color:?},"metallicFactor":0,"roughnessFactor":0.7}},"alphaMode":"{alpha_mode}","alphaCutoff":0.5,"doubleSided":true}}]"#
	);
	builder.glb(&json)
}

#[test]
fn double_sided_zero_weight_does_not_paint_solid_ink() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&back_facing_quad([0.5, 0.5, 0.5, 1.0], "OPAQUE", Some(0.0)),
	);
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	let image = draw(&mut renderer);
	assert!(
		!is_ink(image.at(32, 32)),
		"center of zero-weight double-sided quad painted ink: {:?}",
		image.at(32, 32)
	);
}

#[test]
fn alpha_mask_cutout_is_not_filled_by_outline() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	// Fully cut-out masked quad (alpha = 0.0 < cutoff 0.5): fs_mesh discards
	// all pixels, so nothing should be visible, including no ink hull.
	spawn(
		&mut renderer,
		1,
		1,
		&back_facing_quad([0.5, 0.5, 0.5, 0.0], "MASK", None),
	);
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(3.0)))]);
	let image = draw(&mut renderer);
	assert_eq!(
		ink_count(&image),
		0,
		"cut-out MASK quad painted {} solid ink pixels; center={:?}",
		ink_count(&image),
		image.at(32, 32)
	);
	assert_eq!(renderer.stats().outlines, 0);
}

#[test]
fn mirrored_negative_scale_keeps_outline() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform {
				scale: [-2.0, 2.0, 2.0],
				..Transform::IDENTITY
			},
		},
		style(Shading::Pbr, Some(red_ink(3.0))),
	]);
	let image = draw(&mut renderer);
	let runs = ink_runs(&image, 32);
	assert_eq!(
		runs.len(),
		2,
		"mirrored sphere lost its outline: runs={runs:?}, total ink={}",
		ink_count(&image)
	);
	assert!(!is_ink(image.at(32, 32)), "center must be the lit sphere");
}

#[test]
fn fading_part_ink_weight_does_not_clamp_to_one_pixel() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		style(Shading::Pbr, Some(red_ink(3.0))),
		Op::SetInk {
			node: NodeId(1),
			part: None,
			ink: PartInk {
				weight: Some(0.001),
				color: None,
			},
		},
	]);
	let image = draw(&mut renderer);
	// Requested width is 3.0 * 0.001 = 0.003 px: weights below 1 taper the
	// floor smoothly to 0 rather than clamping to a full 1 px ring.
	assert_eq!(
		ink_count(&image),
		0,
		"weight=0.001 (0.003 px) still drew {} ink pixels; row 32 runs={:?}",
		ink_count(&image),
		ink_runs(&image, 32)
	);
}

#[test]
fn toon_softness_widens_the_band_transition() {
	let Some(gpu) = gpu() else { return };
	let distinct_levels = |softness: f32| {
		let mut renderer = lit_sphere(gpu, None);
		renderer.world_mut().apply([style(
			Shading::Toon(Toon {
				softness,
				..flat_toon(2)
			}),
			None,
		)]);
		let image = draw(&mut renderer);
		let mut levels: Vec<[u8; 4]> = Vec::new();

		for x in 0..SIZE {
			let pixel = image.at(x, 32);

			if pixel[3] == 255 && !levels.iter().any(|level| near(*level, pixel, 2)) {
				levels.push(pixel);
			}
		}

		levels.len()
	};
	let crisp = distinct_levels(0.0);
	let soft = distinct_levels(1.0);
	assert!(crisp <= 4, "crisp 2-band toon should be flat: {crisp}");
	assert!(
		soft >= 10,
		"softness=1.0 should blend smoothly across the band edge: crisp={crisp} soft={soft}"
	);
}

#[test]
fn toon_specular_draws_a_hard_highlight_spot() {
	let Some(gpu) = gpu() else { return };
	let peak_red = |specular: f32| {
		let mut renderer = lit_sphere(gpu, None);
		renderer.world_mut().apply([
			Op::SetLight(Light {
				direction: [-0.3, -0.3, -1.0],
				shadow: 0.0,
				..Light::default()
			}),
			Op::SetMaterial {
				node: NodeId(1),
				part: None,
				material: MaterialOverride {
					color: Some([0.2, 0.2, 0.2, 1.0]),
					..MaterialOverride::default()
				},
			},
			style(
				Shading::Toon(Toon {
					bands: 2,
					specular,
					..Toon::default()
				}),
				None,
			),
		]);
		let image = draw(&mut renderer);
		image
			.pixels
			.as_chunks::<4>()
			.0
			.iter()
			.filter(|pixel| pixel[3] == 255)
			.map(|pixel| pixel[0])
			.max()
			.unwrap_or(0)
	};
	let plain = peak_red(0.0);
	let shiny = peak_red(2.0);
	assert!(
		shiny > plain + 40,
		"toon specular=2.0 should brighten the highlight spot: plain={plain} shiny={shiny}"
	);
}

#[test]
fn toon_rim_is_hard_edged_rather_than_soft() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		style(Shading::Toon(flat_toon(2)), None),
		Op::SetMaterial {
			node: NodeId(1),
			part: None,
			material: MaterialOverride {
				color: Some([0.2, 0.2, 0.2, 1.0]),
				rim: Some(Rim {
					color: [0.0, 1.0, 0.0],
					strength: 1.5,
					power: 1.0,
				}),
				..MaterialOverride::default()
			},
		},
	]);
	let image = draw(&mut renderer);
	let opaque: Vec<u32> = (0..SIZE).filter(|&x| image.at(x, 32)[3] == 255).collect();
	let left = *opaque.first().unwrap();
	let right = *opaque.last().unwrap();
	let half = (right - left) / 2;

	let center = u32::midpoint(left, right);
	// With power = 1.0, hard toon rim starts at facing = 0.5.
	// At ~60% of the radius from center, facing is ~0.2 (< 0.5): a soft rim
	// adds 1.5 * 0.2 = 0.3 linear green (> +70 sRGB), while hard toon rim adds
	// 0.
	let interior = image.at(center + half * 3 / 5, 32);
	let edge = image.at(right - 1, 32);
	assert!(
		edge[1] > edge[0].saturating_add(60),
		"silhouette should carry the bright green rim: edge={edge:?}"
	);
	assert!(
		interior[1] <= interior[0].saturating_add(15),
		"interior below rim threshold must not get soft rim glow: interior={interior:?}"
	);
}

/// A sphere with the same world-space radius (0.5) as `fixture::lit_sphere`,
/// stored in quantized-style mesh coordinates multiplied by `1 / scale` with
/// node scale `scale`, so `rest_units` equals `scale`.
fn quantized_scale_sphere(segments: usize, scale: f32) -> Vec<u8> {
	let mut builder = fixture::Builder::default();
	let rings = segments / 2;
	let mut positions = Vec::new();
	let mut normals = Vec::new();
	let mut indices = Vec::new();
	let inv_scale = 1.0 / scale;

	for ring in 0..=rings {
		let (sin_theta, cos_theta) = (ring as f32 / rings as f32 * std::f32::consts::PI).sin_cos();

		for step in 0..=segments {
			let (sin_phi, cos_phi) =
				(step as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
			let normal = [sin_theta * cos_phi, cos_theta, sin_theta * sin_phi];
			positions.extend(normal.map(|value| value * 0.5 * inv_scale));
			normals.extend(normal);
		}
	}

	for ring in 0..rings {
		for step in 0..segments {
			let a = (ring * (segments + 1) + step) as u16;
			let b = a + 1;
			let c = a + segments as u16 + 1;
			let d = c + 1;
			indices.extend_from_slice(&[a, b, c, b, d, c]);
		}
	}

	let position = builder.floats(&positions, 3, true);
	let normal = builder.floats(&normals, 3, false);
	let index = builder.u16s(&indices, 1);
	let json = format!(
		r#""asset":{{"version":"2.0"}},
"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"sphere","mesh":0,"scale":[{scale},{scale},{scale}]}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{position},"NORMAL":{normal}}},"indices":{index},"material":0}}]}}],
"materials":[{{"name":"grey","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1],"metallicFactor":0,"roughnessFactor":0.7}}}}]"#
	);
	builder.glb(&json)
}

#[test]
fn quantized_scale_mesh_hatches_at_rest_pose_density() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	// 5e-5 matches gltfpack-quantized models (below f16::MIN_POSITIVE).
	spawn(&mut renderer, 1, 1, &quantized_scale_sphere(48, 5.0e-5));
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_scale(2.0),
		},
		Op::SetLight(Light {
			direction: [-1.0, 0.0, 0.0],
			shadow: 0.0,
			..Light::default()
		}),
		style(
			Shading::Toon(Toon {
				hatch: 1.0,
				..flat_toon(3)
			}),
			Some(red_ink(2.0)),
		),
	]);
	renderer.advance(0.0);
	let image = Image {
		pixels: renderer.render_to_rgba(512, 512).unwrap(),
		width: 512,
	};
	let shaded_ink = (112..224)
		.flat_map(|x| (160..352).map(move |y| (x, y)))
		.filter(|(x, y)| is_ink(image.at(*x, *y)))
		.count();
	assert!(
		shaded_ink > 1000,
		"quantized sphere should hatch in rest-pose metres, got only {shaded_ink} ink pixels"
	);

	let row: Vec<bool> = (112..224).map(|x| is_ink(image.at(x, 256))).collect();
	let changes = row.windows(2).filter(|pair| pair[0] != pair[1]).count();
	assert!(changes >= 8, "expected distinct hatch lines, got {changes}");
}

/// Exact sRGB encoding of a linear colour without exposure or tonemapping, as
/// relief-print surfaces and ink lines output on an `Rgba8Unorm` target.
fn exact_srgb(color: [f32; 3]) -> [u8; 4] {
	let encode = |value: f32| {
		let value = value.clamp(0.0, 1.0);
		let srgb = if value <= 0.003_130_8 {
			value * 12.92
		} else {
			1.055 * value.powf(1.0 / 2.4) - 0.055
		};

		(srgb * 255.0).round() as u8
	};
	[encode(color[0]), encode(color[1]), encode(color[2]), 255]
}

fn print_no_knockout() -> Print {
	Print {
		knockout_width: 0.0,
		..Print::default()
	}
}

#[test]
fn print_bands_output_exact_un_tonemapped_colours_and_flat_mode() {
	let Some(gpu) = gpu() else { return };
	let lit = [0.85, 0.70, 0.15];
	let shade = [0.15, 0.55, 0.20];
	let deep = [0.12, 0.10, 0.60];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetExposure(4.0),
		Op::SetLight(Light {
			direction: [-1.0, 0.0, 0.0],
			intensity: 10.0,
			shadow: 0.0,
			..Light::default()
		}),
		style(
			Shading::Print(Print {
				t_lit: 0.30,
				t_deep: -0.10,
				rim: 0.0,
				..print_no_knockout()
			}),
			None,
		),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(lit),
				shade: Some(shade),
				deep: Some(deep),
				..PrintOverride::default()
			},
		},
	]);

	let image = draw(&mut renderer);
	assert!(
		near(image.at(48, 32), exact_srgb(lit), 2),
		"lit band: {:?} vs {:?}",
		image.at(48, 32),
		exact_srgb(lit)
	);
	assert!(
		near(image.at(32, 32), exact_srgb(shade), 2),
		"shade band: {:?} vs {:?}",
		image.at(32, 32),
		exact_srgb(shade)
	);
	assert!(
		near(image.at(16, 32), exact_srgb(deep), 2),
		"deep band: {:?} vs {:?}",
		image.at(16, 32),
		exact_srgb(deep)
	);

	// Flat mode outputs exact `lit` everywhere regardless of N·L.
	renderer.world_mut().apply([Op::SetPrint {
		node: NodeId(1),
		target: PrintTarget::All,
		print: PrintOverride {
			lit: Some(lit),
			shade: Some(shade),
			deep: Some(deep),
			mode: Some(PrintMode::Flat),
			..PrintOverride::default()
		},
	}]);
	let flat = draw(&mut renderer);

	for x in [16, 32, 48] {
		assert!(
			near(flat.at(x, 32), exact_srgb(lit), 2),
			"flat at x={x}: {:?} vs {:?}",
			flat.at(x, 32),
			exact_srgb(lit)
		);
	}
}

#[test]
fn print_hatching_cross_hatching_and_fade_to_mean_tone() {
	let Some(gpu) = gpu() else { return };
	let lit = [0.90, 0.90, 0.90];
	let shade = [0.50, 0.50, 0.50];
	let deep = [0.05, 0.05, 0.80];
	let ink_color = [0.95, 0.05, 0.05];
	let mut renderer = lit_sphere(gpu, None);
	let render_at = |renderer: &mut Renderer, size: u32| {
		renderer.advance(0.0);
		Image {
			pixels: renderer.render_to_rgba(size, size).unwrap(),
			width: size,
		}
	};

	renderer.world_mut().apply([
		style(
			Shading::Print(Print {
				t_lit: 0.30,
				t_deep: 0.05,
				t_cross: -0.40,
				rim: 0.0,
				hatch_per_m: 32.0,
				hatch_gain: 0.40,
				hatch_max: 0.55,
				cross_duty: 0.35,
				fade_px: [2.5, 4.0],
				..print_no_knockout()
			}),
			Some(Ink {
				color: ink_color,
				width: 0.0,
				..Ink::default()
			}),
		),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(lit),
				shade: Some(shade),
				deep: Some(deep),
				hatch_min: Some(0.25),
				cross_hatch: Some(false),
				..PrintOverride::default()
			},
		},
	]);

	let primary = render_at(&mut renderer, 256);
	let red_count = |image: &Image, cols: std::ops::Range<u32>, rows: std::ops::Range<u32>| {
		cols.flat_map(|x| rows.clone().map(move |y| (x, y)))
			.filter(|(x, y)| {
				let p = image.at(*x, *y);
				u16::from(p[0]) > u16::from(p[2]) + 40
			})
			.count()
	};
	// Lit side (right) stays clear of hatching.
	assert_eq!(red_count(&primary, 165..210, 96..160), 0);
	// Deep side (left) has crisp alternating hatch stripes.
	let primary_deep_red = red_count(&primary, 48..116, 96..160);
	assert!(primary_deep_red > 500, "{primary_deep_red}");
	let row: Vec<bool> = (52..116)
		.map(|x| {
			let p = primary.at(x, 128);
			p[0] > p[2]
		})
		.collect();
	let transitions = row.windows(2).filter(|pair| pair[0] != pair[1]).count();
	assert!(transitions >= 6, "expected discrete stripes: {transitions}");

	// Enabling cross-hatch adds secondary strokes in the deepest shadow (N·L <
	// t_cross).
	renderer.world_mut().apply([Op::SetPrint {
		node: NodeId(1),
		target: PrintTarget::All,
		print: PrintOverride {
			lit: Some(lit),
			shade: Some(shade),
			deep: Some(deep),
			hatch_min: Some(0.25),
			cross_hatch: Some(true),
			..PrintOverride::default()
		},
	}]);
	let crossed = render_at(&mut renderer, 256);
	let crossed_deep_red = red_count(&crossed, 48..92, 96..160);
	let primary_deepest_red = red_count(&primary, 48..92, 96..160);
	assert!(
		crossed_deep_red > primary_deepest_red + 100,
		"cross-hatch adds ink in deepest band: {crossed_deep_red} vs {primary_deepest_red}"
	);

	// Very fine pitch (< fade_lo px) fades cleanly to the mean tone instead of
	// moiré or 0.
	renderer.world_mut().apply([Op::SetPrint {
		node: NodeId(1),
		target: PrintTarget::All,
		print: PrintOverride {
			lit: Some(lit),
			shade: Some(shade),
			deep: Some(deep),
			hatch_min: Some(0.50),
			hatch_per_m: Some(1000.0),
			cross_hatch: Some(false),
			..PrintOverride::default()
		},
	}]);
	let faded = draw(&mut renderer);
	let samples: Vec<[u8; 4]> = (14..22).map(|x| faded.at(x, 32)).collect();
	let min_r = samples.iter().map(|p| p[0]).min().unwrap();
	let max_r = samples.iter().map(|p| p[0]).max().unwrap();
	// Uniform mean blend of red ink into blue deep (noticeably redder than pure
	// deep [62,62,231]).
	let pure_deep = exact_srgb(deep);
	assert!(
		min_r > pure_deep[0] + 60,
		"faded hatch keeps mean ink tone instead of vanishing: {samples:?} vs pure {pure_deep:?}"
	);
	assert!(
		max_r - min_r <= 20,
		"faded hatch stays smooth without moiré stripes: {samples:?}"
	);
}

#[test]
fn print_paper_specular_and_backlit_spot_rim() {
	let Some(gpu) = gpu() else { return };
	let lit = [0.20, 0.25, 0.30];
	let shade = [0.10, 0.12, 0.15];
	let deep = [0.05, 0.05, 0.08];
	let paper = [0.95, 0.90, 0.65];
	let spot = [0.95, 0.15, 0.85];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetLight(Light {
			// Side-key light (matching cel.toml's grazing key angle) so the right turning flank
			// has N·V < 0.5 and N·H > 0.90, while the left silhouette has N·V < rim and N·L < 0.05.
			direction: [-0.95, 0.0, 0.30],
			shadow: 0.0,
			..Light::default()
		}),
		style(
			Shading::Print(Print {
				t_lit: 0.30,
				t_deep: -0.10,
				rim: 0.45,
				paper,
				..print_no_knockout()
			}),
			None,
		),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(lit),
				shade: Some(shade),
				deep: Some(deep),
				spot: Some(spot),
				specular: Some(0.90),
				rim: Some(true),
				..PrintOverride::default()
			},
		},
	]);

	let image = draw(&mut renderer);
	let expected_paper = exact_srgb(paper);
	let expected_spot = exact_srgb(spot);
	let expected_deep = exact_srgb(deep);

	// Center faces camera (N·V ~ 1.0 >= 0.5): must NOT get turning-edge paper
	// specular or rim.
	assert!(
		near(image.at(32, 32), expected_deep, 2),
		"center should be deep (not paper or spot): {:?} vs {expected_deep:?}",
		image.at(32, 32)
	);

	// Scan equator row for paper specular on right turning flank and spot rim
	// on left shadow flank.
	let right_paper = (33..60)
		.filter(|&x| near(image.at(x, 32), expected_paper, 4))
		.count();
	let left_spot = (4..31)
		.filter(|&x| near(image.at(x, 32), expected_spot, 4))
		.count();
	assert!(
		right_paper >= 2,
		"expected paper specular on turning edge, got {right_paper}"
	);
	assert!(
		left_spot >= 2,
		"expected spot rim on shadow silhouette, got {left_spot}"
	);
}

#[test]
fn print_overrides_part_beats_material_beats_all_on_screen() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::multi_material_parts());
	let blue = [0.05, 0.15, 0.85];
	let green = [0.10, 0.80, 0.15];
	let red = [0.85, 0.10, 0.10];

	renderer.world_mut().apply([
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		style(Shading::Print(print_no_knockout()), None),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::Material("cloth".into()),
			print: PrintOverride {
				lit: Some(green),
				..PrintOverride::default()
			},
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::Part("right".into()),
			print: PrintOverride {
				lit: Some(red),
				..PrintOverride::default()
			},
		},
	]);

	let image = draw(&mut renderer);
	// Left-top is `left` with `cloth.001` -> Material("cloth") beats All ->
	// green.
	assert!(
		near(image.at(20, 24), exact_srgb(green), 2),
		"left/cloth.001: {:?} vs {:?}",
		image.at(20, 24),
		exact_srgb(green)
	);
	// Left-bottom is `left` with `gold` -> falls back to All -> blue.
	assert!(
		near(image.at(20, 42), exact_srgb(blue), 2),
		"left/gold: {:?} vs {:?}",
		image.at(20, 42),
		exact_srgb(blue)
	);
	// Right is `right` with `cloth.002` -> Part("right") beats
	// Material("cloth") -> red.
	assert!(
		near(image.at(44, 32), exact_srgb(red), 2),
		"right/cloth.002: {:?} vs {:?}",
		image.at(44, 32),
		exact_srgb(red)
	);
}

#[test]
fn camera_space_light_follows_the_camera() {
	let Some(gpu) = gpu() else { return };
	let lit = [0.90, 0.85, 0.20];
	let deep = [0.10, 0.10, 0.50];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		style(
			Shading::Print(Print {
				t_lit: 0.25,
				t_deep: -0.25,
				rim: 0.0,
				..print_no_knockout()
			}),
			None,
		),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(lit),
				shade: Some([0.4, 0.4, 0.4]),
				deep: Some(deep),
				..PrintOverride::default()
			},
		},
		// Light travels -X in camera space (from camera's right).
		Op::SetLight(Light {
			direction: [-1.0, 0.0, 0.0],
			shadow: 0.0,
			camera_space: true,
			..Light::default()
		}),
	]);

	let front = draw(&mut renderer);
	assert!(near(front.at(48, 32), exact_srgb(lit), 2));
	assert!(near(front.at(16, 32), exact_srgb(deep), 2));

	// Orbit camera 180 deg to the opposite side: camera-space light stays on
	// screen right.
	renderer.world_mut().apply([Op::SetCamera {
		transform: Transform::from_translation(0.0, 0.0, -3.0).with_yaw(std::f32::consts::PI),
		fov_y: 0.8,
		near: 0.1,
		far: 50.0,
	}]);
	let back = draw(&mut renderer);
	assert!(
		near(back.at(48, 32), exact_srgb(lit), 2),
		"camera-space light stayed on right: {:?}",
		back.at(48, 32)
	);
	assert!(
		near(back.at(16, 32), exact_srgb(deep), 2),
		"camera-space shadow stayed on left: {:?}",
		back.at(16, 32)
	);

	// Flip to world-space light: now screen right and left swap.
	renderer.world_mut().apply([Op::SetLight(Light {
		direction: [-1.0, 0.0, 0.0],
		shadow: 0.0,
		camera_space: false,
		..Light::default()
	})]);
	let world = draw(&mut renderer);
	assert!(
		near(world.at(16, 32), exact_srgb(lit), 2),
		"world-space light moved to screen left: {:?}",
		world.at(16, 32)
	);
	assert!(
		near(world.at(48, 32), exact_srgb(deep), 2),
		"world-space shadow moved to screen right: {:?}",
		world.at(48, 32)
	);
}

#[test]
fn print_outline_thins_on_lit_side_and_thickens_on_shadow_side() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	let render_128 = |renderer: &mut Renderer| {
		renderer.advance(0.0);
		Image {
			pixels: renderer.render_to_rgba(128, 128).unwrap(),
			width: 128,
		}
	};

	renderer.world_mut().apply([
		Op::SetLight(Light {
			// Light shines from the right (-X travel, toward +X).
			direction: [-1.0, 0.0, 0.0],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some([0.2, 0.3, 0.8]),
				shade: Some([0.1, 0.2, 0.6]),
				deep: Some([0.05, 0.1, 0.4]),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				side_heavy: 1.40,
				side_drop: 0.90,
				side_from: -0.35,
				side_to: 0.75,
				..print_no_knockout()
			}),
			Some(Ink {
				wobble: 0.0,
				..red_ink(55.0)
			}),
		),
	]);

	let image = render_128(&mut renderer);
	let runs = ink_runs(&image, 64);
	assert_eq!(runs.len(), 2, "two silhouette edges at equator: {runs:?}");
	let shadow_width = runs[0].1;
	let lit_width = runs[1].1;
	assert!(
		shadow_width > lit_width + 3,
		"shadow edge ({shadow_width}px) must be noticeably thicker than lit edge ({lit_width}px): \
		 {runs:?}"
	);

	// Zero side_drop restores symmetric edges.
	renderer.world_mut().apply([style(
		Shading::Print(Print {
			side_heavy: 1.0,
			side_drop: 0.0,
			..print_no_knockout()
		}),
		Some(Ink {
			wobble: 0.0,
			..red_ink(55.0)
		}),
	)]);
	let symmetric = render_128(&mut renderer);
	let sym_runs = ink_runs(&symmetric, 64);
	assert_eq!(sym_runs.len(), 2, "{sym_runs:?}");
	assert!(
		sym_runs[0].1.abs_diff(sym_runs[1].1) <= 1,
		"zero side_drop yields symmetric edges: {sym_runs:?}"
	);
}

#[test]
fn print_outline_wobble_frequency_and_per_figure_three_slot_boil() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = renderer(gpu);
	let sphere = fixture::lit_sphere(32, None);
	spawn(&mut renderer, 1, 1, &sphere);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.05, 0.05, 0.10, 1.0])),
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(-0.65, 0.0, 0.0).with_scale(0.45),
		},
		Op::Spawn {
			node: NodeId(2),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::SetTransform {
			node: NodeId(2),
			transform: Transform::from_translation(0.65, 0.0, 0.0).with_scale(0.45),
		},
		style(
			Shading::Print(Print {
				wobble_frequency: 5.0,
				..print_no_knockout()
			}),
			Some(Ink {
				wobble: 0.45,
				boil: 0.0,
				..red_ink(55.0)
			}),
		),
	]);

	let half = |image: &Image, cols: std::ops::Range<u32>| -> Vec<[u8; 4]> {
		(0..128)
			.flat_map(|y| cols.clone().map(move |x| image.at(x, y)))
			.collect()
	};

	let mut frames = Vec::new();

	for slot in 0..=3_u8 {
		renderer.world_mut().apply([Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some([0.1, 0.3, 0.8]),
				shade: Some([0.1, 0.2, 0.6]),
				deep: Some([0.05, 0.1, 0.4]),
				boil_step: Some(slot),
				..PrintOverride::default()
			},
		}]);
		renderer.advance(0.0);
		frames.push(Image {
			pixels: renderer.render_to_rgba(128, 128).unwrap(),
			width: 128,
		});
	}

	// Boiling figure (left half) differs across slots 0, 1, 2 and wraps back at
	// 3 == 0.
	let left: Vec<_> = frames.iter().map(|img| half(img, 0..64)).collect();
	assert_ne!(left[0], left[1], "slot 0 and 1 must differ");
	assert_ne!(left[1], left[2], "slot 1 and 2 must differ");
	assert_ne!(left[0], left[2], "slot 0 and 2 must differ");
	assert_eq!(left[0], left[3], "slot 3 wraps back to slot 0");

	// Static sibling (right half) is byte-for-byte identical across all frames.
	let right: Vec<_> = frames.iter().map(|img| half(img, 64..128)).collect();
	assert_eq!(right[0], right[1], "static sibling must not boil");
	assert_eq!(right[0], right[2], "static sibling must not boil");
	assert_eq!(right[0], right[3], "static sibling must not boil");

	// Changing wobble_frequency alters the wobbled outline profile.
	renderer.world_mut().apply([style(
		Shading::Print(Print {
			wobble_frequency: 1.0,
			..print_no_knockout()
		}),
		Some(Ink {
			wobble: 0.45,
			boil: 0.0,
			..red_ink(55.0)
		}),
	)]);
	renderer.advance(0.0);
	let low_freq = Image {
		pixels: renderer.render_to_rgba(128, 128).unwrap(),
		width: 128,
	};
	assert_ne!(
		half(&low_freq, 0..64),
		left[0],
		"wobble_frequency must affect outline wobble"
	);
}

#[test]
fn print_mode_keeps_outlining_small_parts_above_half_pixel() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	// Scale 0.06 at z = 3 projects to ~1.5 px radius (< 4 px Toon cull, >= 0.5
	// px Print floor).
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::IDENTITY.with_scale(0.06),
	}]);

	renderer
		.world_mut()
		.apply([style(Shading::Toon(flat_toon(3)), Some(red_ink(3.0)))]);
	let _ = draw(&mut renderer);
	assert_eq!(
		renderer.stats().outlines,
		0,
		"Toon culls small parts under MIN_OUTLINED_RADIUS"
	);

	renderer.world_mut().apply([style(
		Shading::Print(print_no_knockout()),
		Some(red_ink(3.0)),
	)]);
	let print_small = draw(&mut renderer);
	assert_eq!(
		renderer.stats().outlines,
		1,
		"Print keeps outlining small parts above 0.5 px"
	);
	assert!(ink_count(&print_small) > 0, "small part has visible ink");

	// Sub-pixel speck (~0.12 px radius) is still dropped.
	renderer.world_mut().apply([Op::SetTransform {
		node: NodeId(1),
		transform: Transform::IDENTITY.with_scale(0.005),
	}]);
	let _ = draw(&mut renderer);
	assert_eq!(renderer.stats().outlines, 0, "sub-pixel speck is dropped");
}

const PAPER_COLOR: [f32; 3] = [0.95, 0.90, 0.20];

fn is_paper(pixel: [u8; 4]) -> bool {
	near(pixel, exact_srgb(PAPER_COLOR), 12)
}

fn paper_count(image: &Image) -> usize {
	(0..image.width)
		.flat_map(|y| (0..image.width).map(move |x| (x, y)))
		.filter(|(x, y)| is_paper(image.at(*x, *y)))
		.count()
}

fn render_size(renderer: &mut Renderer, size: u32) -> Image {
	renderer.advance(0.0);
	Image {
		pixels: renderer.render_to_rgba(size, size).unwrap(),
		width: size,
	}
}

#[test]
fn print_paper_knockout_frames_figure_outside_key_line() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.20, 0.85];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 45.0,
				..Print::default()
			}),
			Some(Ink {
				wobble: 0.0,
				..red_ink(35.0)
			}),
		),
	]);

	let image = render_size(&mut renderer, 128);
	// Center is untouched blue fill.
	assert!(near(image.at(64, 64), exact_srgb(blue), 4));
	// Scanning right from center: blue -> red key ink -> yellow paper knockout
	// -> backdrop.
	let mut saw_ink = false;
	let mut saw_paper_after_ink = false;

	for x in 64..128 {
		let p = image.at(x, 64);

		if is_ink(p) {
			assert!(
				!saw_paper_after_ink,
				"key ink must sit inside paper knockout at x={x}"
			);

			saw_ink = true;
		} else if is_paper(p) {
			assert!(saw_ink, "paper knockout must sit outside key ink at x={x}");
			saw_paper_after_ink = true;
		}
	}

	assert!(saw_ink && saw_paper_after_ink);

	// Same ordering scanning left from center.
	let mut saw_ink_l = false;
	let mut saw_paper_l = false;

	for x in (0..=64).rev() {
		let p = image.at(x, 64);

		if is_ink(p) {
			assert!(!saw_paper_l, "left ink inside paper at x={x}");
			saw_ink_l = true;
		} else if is_paper(p) {
			assert!(saw_ink_l, "left paper outside ink at x={x}");
			saw_paper_l = true;
		}
	}

	assert!(saw_ink_l && saw_paper_l);
}

#[test]
fn print_paper_knockout_separates_overlapping_figures() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let mut renderer = renderer(gpu);
	let sphere = fixture::lit_sphere(32, None);
	spawn(&mut renderer, 1, 1, &sphere);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		// Near figure on the left-front.
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(-0.22, 0.0, 0.45).with_scale(0.55),
		},
		// Far figure overlapping directly behind the near figure.
		Op::Spawn {
			node: NodeId(2),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::SetTransform {
			node: NodeId(2),
			transform: Transform::from_translation(0.25, 0.0, -0.75).with_scale(1.05),
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		Op::SetPrint {
			node: NodeId(2),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(green),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 55.0,
				..Print::default()
			}),
			Some(Ink {
				wobble: 0.0,
				..red_ink(25.0)
			}),
		),
	]);

	let image = render_size(&mut renderer, 128);
	// Scan across the equator from the near blue figure into the far green
	// figure: per-figure stencil refs must put a paper knockout border
	// between them.
	let mut seen_blue = false;
	let mut paper_between = 0_usize;
	let mut seen_green_after_paper = false;

	for x in 20..115 {
		let p = image.at(x, 64);

		if near(p, exact_srgb(blue), 12) {
			seen_blue = true;
		} else if seen_blue && is_paper(p) && !seen_green_after_paper {
			paper_between += 1;
		} else if seen_blue && paper_between > 0 && near(p, exact_srgb(green), 12) {
			seen_green_after_paper = true;
		}
	}

	assert!(
		seen_blue && paper_between >= 3 && seen_green_after_paper,
		"expected paper separation between near blue and far green figures \
		 (seen_blue={seen_blue}, paper_between={paper_between}, \
		 seen_green={seen_green_after_paper})"
	);
}

#[test]
fn print_attached_child_shares_stencil_ref_with_no_interior_seam() {
	let Some(gpu) = gpu() else { return };

	// Attached to a part, as a weapon is to a hand, and to the model itself.
	for bone in ["sphere", ""] {
		attached_child_shares_its_figure(gpu, bone);
	}
}

fn attached_child_shares_its_figure(gpu: &Gpu, bone: &str) {
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let mut renderer = renderer(gpu);
	let sphere = fixture::lit_sphere(32, None);
	spawn(&mut renderer, 1, 1, &sphere);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_scale(0.90),
		},
		// A model attached to NodeId(1), crossing right in front of its torso.
		Op::Spawn {
			node: NodeId(2),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::Attach {
			node: NodeId(2),
			target: NodeId(1),
			bone: bone.into(),
		},
		Op::SetTransform {
			node: NodeId(2),
			transform: Transform::from_translation(0.0, 0.0, 0.55).with_scale(0.35),
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		Op::SetPrint {
			node: NodeId(2),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(green),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 60.0,
				..Print::default()
			}),
			None,
		),
	]);

	let image = render_size(&mut renderer, 128);
	// Child sits on top at center; parent surrounds it inside radius 22 px.
	assert!(near(image.at(64, 64), exact_srgb(green), 4));
	assert!(near(image.at(64, 48), exact_srgb(blue), 4));
	// Strictly inside the parent figure's circular disc (radius <= 19 px),
	// the attached child must produce ZERO interior paper seam pixels.
	let interior_paper = (0..128)
		.flat_map(|y| (0..128).map(move |x| (x, y)))
		.filter(|&(x, y)| {
			let dx = x as i32 - 64;
			let dy = y as i32 - 64;
			dx * dx + dy * dy <= 19 * 19 && is_paper(image.at(x, y))
		})
		.count();
	assert_eq!(
		interior_paper, 0,
		"attached child must not draw an interior paper seam over its parent"
	);
	// Outside the combined silhouette, the figure still gets a paper knockout.
	assert!(paper_count(&image) > 100, "outer silhouette has knockout");
}

#[test]
fn print_paper_knockout_frames_open_single_sided_sheet() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::open_sheet());
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetLight(Light {
			direction: [0.0, 0.0, -1.0],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 30.0,
				..Print::default()
			}),
			None,
		),
	]);

	let check_sheet = |image: &Image, label: &str| {
		assert!(
			near(image.at(128, 128), exact_srgb(blue), 4),
			"{label}: center must stay blue, got {:?}",
			image.at(128, 128)
		);
		let left = (0..128).filter(|&x| is_paper(image.at(x, 128))).count();
		let right = (128..256).filter(|&x| is_paper(image.at(x, 128))).count();
		let top = (0..128).filter(|&y| is_paper(image.at(128, y))).count();
		let bottom = (128..256).filter(|&y| is_paper(image.at(128, y))).count();
		assert!(
			left >= 3 && right >= 3 && top >= 3 && bottom >= 3,
			"{label}: all 4 open edges must be framed in paper (left={left}, right={right}, \
			 top={top}, bottom={bottom})"
		);
	};

	check_sheet(&render_size(&mut renderer, 256), "front view");

	// View the same single-sided sheet from the back: all 4 edges stay framed.
	renderer.world_mut().apply([Op::SetCamera {
		transform: Transform::from_translation(0.0, 0.0, -3.0).with_yaw(std::f32::consts::PI),
		fov_y: 0.8,
		near: 0.1,
		far: 50.0,
	}]);
	check_sheet(&render_size(&mut renderer, 256), "back view");
}

#[test]
fn print_knockout_opt_out_draws_no_halo() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let mut renderer = renderer(gpu);
	let sphere = fixture::lit_sphere(32, None);
	spawn(&mut renderer, 1, 1, &sphere);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(-0.65, 0.0, 0.0).with_scale(0.45),
		},
		Op::Spawn {
			node: NodeId(2),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::SetTransform {
			node: NodeId(2),
			transform: Transform::from_translation(0.65, 0.0, 0.0).with_scale(0.45),
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				knockout: Some(true),
				..PrintOverride::default()
			},
		},
		Op::SetPrint {
			node: NodeId(2),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				knockout: Some(false),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 55.0,
				..Print::default()
			}),
			None,
		),
	]);

	let image = render_size(&mut renderer, 128);
	let left_paper = (0..128)
		.flat_map(|y| (0..64).map(move |x| (x, y)))
		.filter(|(x, y)| is_paper(image.at(*x, *y)))
		.count();
	let right_paper = (0..128)
		.flat_map(|y| (64..128).map(move |x| (x, y)))
		.filter(|(x, y)| is_paper(image.at(*x, *y)))
		.count();
	assert!(left_paper > 100, "opted-in figure has paper: {left_paper}");
	assert_eq!(right_paper, 0, "opted-out figure has zero paper");
}

#[test]
fn print_knockout_zero_width_keeps_depth32_and_toggles_cleanly() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 0.0,
				..Print::default()
			}),
			None,
		),
	]);

	let before = draw(&mut renderer);
	assert_eq!(paper_count(&before), 0);

	// Toggle stencil knockout on, then back off: Depth32Float path stays
	// identical.
	renderer.world_mut().apply([style(
		Shading::Print(Print {
			paper: PAPER_COLOR,
			knockout_width: 55.0,
			..Print::default()
		}),
		None,
	)]);
	let with_knockout = draw(&mut renderer);
	assert!(paper_count(&with_knockout) > 40);

	renderer.world_mut().apply([style(
		Shading::Print(Print {
			paper: PAPER_COLOR,
			knockout_width: 0.0,
			..Print::default()
		}),
		None,
	)]);
	let after = draw(&mut renderer);
	assert_eq!(before.pixels, after.pixels);
}

#[test]
fn print_paper_knockout_respects_real_world_depth_occlusion() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 60.0,
				..Print::default()
			}),
			None,
		),
	]);
	let near_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &1.0_f32.to_le_bytes());
	let far_wall = solid_texture(gpu, wgpu::TextureFormat::R32Float, &10.0_f32.to_le_bytes());

	for (depth, visible) in [(&near_wall, false), (&far_wall, true)] {
		let occlusion = Occlusion {
			depth,
			transform: Mat3::IDENTITY,
			scale: 1.0,
			tolerance: 0.05,
		};
		let image = render_with(&mut renderer, &[], Background::Scene, Some(occlusion));
		assert_eq!(
			paper_count(&image) > 0,
			visible,
			"knockout visibility mismatch for visible={visible}"
		);
	}
}

#[test]
fn print_paper_knockout_handles_alpha_mask_and_mirrored_transform() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];

	// (a) AlphaMode::Mask cutout half must NOT be filled with paper knockout.
	let mut masked = renderer(gpu);
	spawn(&mut masked, 1, 1, &fixture::masked_quads());
	masked.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 55.0,
				..Print::default()
			}),
			None,
		),
	]);
	let mask_img = render_size(&mut masked, 128);
	// Center of the right cutout quad (~x=86, y=64) must stay dark backdrop,
	// never filled with paper.
	let right_cutout_paper = (44..84)
		.flat_map(|y| (74..104).map(move |x| (x, y)))
		.filter(|(x, y)| is_paper(mask_img.at(*x, *y)))
		.count();
	assert_eq!(
		right_cutout_paper, 0,
		"AlphaMode::Mask cutout must not be filled with paper knockout"
	);
	let left_paper = (0..128)
		.flat_map(|y| (0..64).map(move |x| (x, y)))
		.filter(|(x, y)| is_paper(mask_img.at(*x, *y)))
		.count();
	assert!(
		left_paper > 40,
		"opaque half of masked mesh still gets paper knockout: {left_paper}"
	);

	// (b) Negative-determinant (mirrored) transform keeps an outer paper ring
	// instead of filling the front of the mesh with solid paper.
	let mut mirrored = renderer(gpu);
	spawn(&mut mirrored, 1, 1, &fixture::double_sided_sphere(32));
	mirrored.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform {
				scale: [-0.8, 0.8, 0.8],
				..Transform::IDENTITY
			},
		},
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(blue),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		},
		style(
			Shading::Print(Print {
				paper: PAPER_COLOR,
				knockout_width: 50.0,
				..Print::default()
			}),
			None,
		),
	]);
	let mir_img = render_size(&mut mirrored, 128);
	assert!(
		near(mir_img.at(64, 64), exact_srgb(blue), 4),
		"mirrored sphere center must stay blue, got {:?}",
		mir_img.at(64, 64)
	);
	let left_ring = (0..64).filter(|&x| is_paper(mir_img.at(x, 64))).count();
	let right_ring = (64..128).filter(|&x| is_paper(mir_img.at(x, 64))).count();
	assert!(
		left_ring >= 3 && right_ring >= 3,
		"mirrored sphere must have outer paper ring (left={left_ring}, right={right_ring})"
	);
}

#[test]
fn outline_smooth_rings_loads_and_renders_closed_smoothed_hull() {
	let Some(gpu) = gpu() else { return };
	// Build a hard-edged 3-band faceted cube (3 rings along Y so middle rings
	// sit 1 hop from the top/bottom 90 deg caps) and compare rings=0 vs
	// rings=2.
	let mut builder = fixture::Builder::default();
	let (mut positions, mut normals, mut indices) = (Vec::new(), Vec::new(), Vec::new());
	let bands: [(f32, f32, f32, f32); 3] = [
		(-0.5, -0.2, 0.5, 0.5),
		(-0.2, 0.2, 0.5, 0.5),
		(0.2, 0.5, 0.5, 0.35),
	];
	let mut push_quad = |quad: [[f32; 3]; 4], normal: [f32; 3]| {
		let base = (positions.len() / 3) as u16;

		for p in quad {
			positions.extend_from_slice(&p);
			normals.extend_from_slice(&normal);
		}

		indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
	};

	for &(y0, y1, r0, r1) in &bands {
		let side_dirs: [([f32; 2], [f32; 2], [f32; 3]); 4] = [
			([-1.0, 1.0], [1.0, 1.0], [0.0, 0.0, 1.0]),
			([1.0, 1.0], [1.0, -1.0], [1.0, 0.0, 0.0]),
			([1.0, -1.0], [-1.0, -1.0], [0.0, 0.0, -1.0]),
			([-1.0, -1.0], [-1.0, 1.0], [-1.0, 0.0, 0.0]),
		];

		for (a, b, n) in side_dirs {
			push_quad(
				[
					[a[0] * r0, y0, a[1] * r0],
					[b[0] * r0, y0, b[1] * r0],
					[b[0] * r1, y1, b[1] * r1],
					[a[0] * r1, y1, a[1] * r1],
				],
				n,
			);
		}
	}

	// Top and bottom caps.
	push_quad(
		[
			[-0.35, 0.5, 0.35],
			[0.35, 0.5, 0.35],
			[0.35, 0.5, -0.35],
			[-0.35, 0.5, -0.35],
		],
		[0.0, 1.0, 0.0],
	);
	push_quad(
		[
			[-0.5, -0.5, -0.5],
			[0.5, -0.5, -0.5],
			[0.5, -0.5, 0.5],
			[-0.5, -0.5, 0.5],
		],
		[0.0, -1.0, 0.0],
	);
	let p = builder.floats(&positions, 3, true);
	let n = builder.floats(&normals, 3, false);
	let i = builder.u16s(&indices, 1);
	let glb = builder.glb(&format!(
		r#""asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],"nodes":[{{"name":"bevel","mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{p},"NORMAL":{n}}},"indices":{i},"material":0}}]}}],"materials":[{{"name":"clay","pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.5,0.5,1]}}}}]"#
	));

	let render_with_rings = |rings: Option<u8>| {
		let asset = Arc::new(
			Asset::from_slice_with_options(
				&glb,
				LoadOptions {
					outline_smooth_rings: rings,
				},
			)
			.unwrap(),
		);
		let mut r = renderer(gpu);
		let world = r.world_mut();
		world.apply([
			Op::LoadAsset {
				asset: AssetId(1),
				path: "bevel.glb".into(),
			},
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
			Op::SetTransform {
				node: NodeId(1),
				transform: Transform::IDENTITY.with_yaw(0.45),
			},
			Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
			Op::SetPrint {
				node: NodeId(1),
				target: PrintTarget::All,
				print: PrintOverride {
					lit: Some([0.1, 0.25, 0.85]),
					mode: Some(PrintMode::Flat),
					..PrintOverride::default()
				},
			},
			style(
				Shading::Print(print_no_knockout()),
				Some(Ink {
					wobble: 0.0,
					..red_ink(30.0)
				}),
			),
		]);
		world.take_loads();
		world.asset_loaded(AssetId(1), Ok(asset));
		world.take_events();
		render_size(&mut r, 128)
	};

	let plain = render_with_rings(None);
	let zero = render_with_rings(Some(0));
	let smooth = render_with_rings(Some(2));
	assert_eq!(plain.pixels, zero.pixels, "None and Some(0) match exactly");
	assert!(ink_count(&smooth) > 200, "smoothed hull draws full outline");
	assert_ne!(
		plain.pixels, smooth.pixels,
		"2 smoothing rings visibly adjust faceted hull corners"
	);
}

/// Loads `bytes` as asset `id` without spawning it.
fn load(renderer: &mut Renderer, id: u32, bytes: &[u8]) {
	let asset = Arc::new(Asset::from_slice(bytes).unwrap());
	let world = renderer.world_mut();
	world.apply([Op::LoadAsset {
		asset: AssetId(id),
		path: format!("models/{id}.glb"),
	}]);
	world.take_loads();
	world.asset_loaded(AssetId(id), Ok(asset));
	world.take_events();
}

/// Prints all of `node` flat in `color`, opting in or out of the knockout.
fn flat_print(node: u32, color: [f32; 3], knockout: Option<bool>) -> Op {
	Op::SetPrint {
		node: NodeId(node),
		target: PrintTarget::All,
		print: PrintOverride {
			lit: Some(color),
			mode: Some(PrintMode::Flat),
			knockout,
			..PrintOverride::default()
		},
	}
}

/// A dark backdrop and a light that casts no shadow, for knockout tests.
fn knockout_stage() -> [Op; 2] {
	[
		Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
		Op::SetLight(Light {
			shadow: 0.0,
			..Light::default()
		}),
	]
}

fn knockout_print(width: f32) -> Op {
	style(
		Shading::Print(Print {
			paper: PAPER_COLOR,
			knockout_width: width,
			..Print::default()
		}),
		None,
	)
}

/// A figure spawned under another model (a stage, a room, a table) is a
/// figure of its own: its paper knockout still draws over that model.
#[test]
fn print_a_figure_spawned_under_a_model_keeps_its_knockout() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let mut paper = Vec::new();

	for parent in [None, Some(NodeId(1))] {
		let mut renderer = renderer(gpu);
		load(
			&mut renderer,
			1,
			&fixture::flat_quad([-2.0; 2], [2.0; 2], -1.0, "stage"),
		);
		load(&mut renderer, 2, &fixture::lit_sphere(32, None));
		renderer.world_mut().apply(knockout_stage());
		renderer.world_mut().apply([
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
			Op::Spawn {
				node: NodeId(2),
				asset: Some(AssetId(2)),
				parent,
			},
			Op::SetTransform {
				node: NodeId(2),
				transform: Transform::IDENTITY.with_scale(0.6),
			},
			flat_print(1, green, Some(false)),
			flat_print(2, blue, None),
			knockout_print(30.0),
		]);
		let image = render_size(&mut renderer, 128);
		assert!(
			near(image.at(64, 64), exact_srgb(blue), 4),
			"{:?}",
			image.at(64, 64)
		);

		assert!(
			near(image.at(4, 4), exact_srgb(green), 4),
			"{:?}",
			image.at(4, 4)
		);
		paper.push(paper_count(&image));
	}

	assert!(
		paper[0] > 40,
		"the figure at the root has paper: {}",
		paper[0]
	);
	assert_eq!(
		paper[1], paper[0],
		"paper around the figure over the stage: at the root {} pixels, under the stage {} pixels",
		paper[0], paper[1]
	);
}

/// Only figures drawn with a knockout this frame take a stencil reference,
/// so figures out of view never use one up: the 256th model in a scene
/// still separates from the first.
#[test]
fn print_knockout_references_go_to_figures_in_view() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let mut renderer = renderer(gpu);
	load(&mut renderer, 1, &fixture::lit_sphere(32, None));
	let mut ops = knockout_stage().to_vec();

	for node in 1..=256_u32 {
		ops.push(Op::Spawn {
			node: NodeId(node),
			asset: Some(AssetId(1)),
			parent: None,
		});

		let transform = match node {
			1 => Transform::from_translation(-0.22, 0.0, 0.45).with_scale(0.55),
			256 => Transform::from_translation(0.25, 0.0, -0.75).with_scale(1.05),
			// Everyone else stands behind the camera.
			_ => Transform::from_translation(0.0, 0.0, 40.0),
		};

		ops.push(Op::SetTransform {
			node: NodeId(node),
			transform,
		});
	}

	ops.push(flat_print(1, blue, None));
	ops.push(flat_print(256, green, None));
	ops.push(style(
		Shading::Print(Print {
			paper: PAPER_COLOR,
			knockout_width: 30.0,
			..Print::default()
		}),
		Some(Ink {
			wobble: 0.0,
			..red_ink(25.0)
		}),
	));
	renderer.world_mut().apply(ops);

	let image = render_size(&mut renderer, 128);
	let mut seen_blue = false;
	let mut seen_green = false;
	let mut paper_between = 0_usize;
	let mut row = Vec::new();

	for x in 20..115 {
		let pixel = image.at(x, 64);
		row.push(pixel);

		if near(pixel, exact_srgb(blue), 12) {
			seen_blue = true;
		} else if seen_blue && !seen_green && near(pixel, exact_srgb(green), 12) {
			seen_green = true;
		} else if seen_blue && !seen_green && is_paper(pixel) {
			paper_between += 1;
		}
	}

	assert!(
		seen_blue && seen_green && paper_between >= 3,
		"figure 1 and figure 256 overlap with no paper between them \
		 (paper_between={paper_between}, seen_green={seen_green}); row: {row:?}"
	);
}

/// The paper knockout sits behind its figure: whatever stands in front of
/// the figure keeps its colour across the paper ring.
#[test]
fn print_knockout_never_paints_over_what_stands_in_front() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let mut renderer = renderer(gpu);
	load(&mut renderer, 1, &fixture::lit_sphere(32, None));
	// A slab 2 m from the camera, over the sphere's right edge and the ring
	// of paper beyond it.
	load(
		&mut renderer,
		2,
		&fixture::flat_quad([0.2, -0.12], [0.62, 0.12], 1.0, "slab"),
	);
	renderer.world_mut().apply(knockout_stage());
	renderer.world_mut().apply([
		Op::Spawn {
			node: NodeId(1),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::Spawn {
			node: NodeId(2),
			asset: Some(AssetId(2)),
			parent: None,
		},
		flat_print(1, blue, None),
		flat_print(2, green, Some(false)),
		knockout_print(60.0),
	]);

	let image = render_size(&mut renderer, 128);
	let left_ring = (0..64).filter(|&x| is_paper(image.at(x, 64))).count();
	assert!(
		left_ring >= 3,
		"the ring shows where nothing stands in front"
	);
	let covered: Vec<[u8; 4]> = (82..104).map(|x| image.at(x, 64)).collect();
	assert!(
		covered
			.iter()
			.all(|&pixel| near(pixel, exact_srgb(green), 4)),
		"the slab in front keeps its colour over the ring: {covered:?}"
	);
}

/// A mirrored figure's paper knockout sits behind it, as an unmirrored
/// figure's does: a slab standing between the figure's front and back keeps
/// its colour beside the figure in both.
#[test]
fn print_mirrored_knockout_sits_behind_the_figure() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let green = [0.10, 0.75, 0.20];
	let render = |scale_x: f32| {
		let mut renderer = renderer(gpu);
		load(&mut renderer, 1, &fixture::lit_cube());
		// Level with the cube's middle, reaching out from inside it.
		load(
			&mut renderer,
			2,
			&fixture::flat_quad([0.2, -0.1], [0.8, 0.1], 0.0, "slab"),
		);
		renderer.world_mut().apply(knockout_stage());
		renderer.world_mut().apply([
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
			Op::Spawn {
				node: NodeId(2),
				asset: Some(AssetId(2)),
				parent: None,
			},
			Op::SetTransform {
				node: NodeId(1),
				transform: Transform {
					scale: [0.6 * scale_x, 0.6, 0.6],
					..Transform::IDENTITY
				},
			},
			flat_print(1, blue, None),
			flat_print(2, green, Some(false)),
			knockout_print(60.0),
		]);
		render_size(&mut renderer, 128)
	};
	let slab_beside = |image: &Image| {
		(60..68)
			.flat_map(|y| (78..96).map(move |x| (x, y)))
			.filter(|&(x, y)| near(image.at(x, y), exact_srgb(green), 4))
			.count()
	};

	let plain = render(1.0);
	let mirrored = render(-1.0);
	assert!(
		near(mirrored.at(64, 64), exact_srgb(blue), 4),
		"the mirrored cube draws its front: {:?}",
		mirrored.at(64, 64)
	);
	assert!(
		slab_beside(&plain) > 0,
		"the slab shows inside the unmirrored cube's ring"
	);
	assert_eq!(
		slab_beside(&mirrored),
		slab_beside(&plain),
		"the mirrored cube's knockout covers the slab as the unmirrored one's does"
	);
}

/// Cross-hatching draws only below `t_cross`: between `t_cross` and
/// `t_deep` the deep band carries its primary strokes alone.
#[test]
fn print_cross_hatching_stays_below_t_cross() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([style(
		Shading::Print(Print {
			t_lit: 0.30,
			t_deep: 0.05,
			t_cross: -0.60,
			rim: 0.0,
			hatch_per_m: 32.0,
			hatch_gain: 0.40,
			hatch_max: 0.55,
			cross_duty: 0.35,
			..print_no_knockout()
		}),
		Some(Ink {
			color: [0.95, 0.05, 0.05],
			width: 0.0,
			..Ink::default()
		}),
	)]);
	let mut render = |cross: bool| {
		renderer.world_mut().apply([Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some([0.90, 0.90, 0.90]),
				shade: Some([0.50, 0.50, 0.50]),
				deep: Some([0.05, 0.05, 0.80]),
				hatch_min: Some(0.25),
				cross_hatch: Some(cross),
				..PrintOverride::default()
			},
		}]);
		render_size(&mut renderer, 256)
	};
	let primary = render(false);
	let crossed = render(true);
	let differing = |columns: std::ops::Range<u32>| {
		columns
			.flat_map(|x| (124..132).map(move |y| (x, y)))
			.filter(|&(x, y)| !near(primary.at(x, y), crossed.at(x, y), 8))
			.count()
	};

	// Lit from +x, so N·L is the normal's x: on the equator, t_cross falls
	// near x = 45 and t_deep near x = 136.
	assert_eq!(differing(60..118), 0, "no cross strokes above t_cross");
	assert!(differing(24..40) > 20, "cross strokes below t_cross");
}

/// Primary hatching thickens deeper into shadow at `hatch_gain`.
#[test]
fn print_hatch_coverage_grows_with_hatch_gain() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([Op::SetPrint {
		node: NodeId(1),
		target: PrintTarget::All,
		print: PrintOverride {
			lit: Some([0.90, 0.90, 0.90]),
			shade: Some([0.50, 0.50, 0.50]),
			deep: Some([0.05, 0.05, 0.80]),
			hatch_min: Some(0.10),
			cross_hatch: Some(false),
			..PrintOverride::default()
		},
	}]);
	let mut render = |gain: f32| {
		renderer.world_mut().apply([style(
			Shading::Print(Print {
				t_lit: 0.30,
				t_deep: 0.05,
				rim: 0.0,
				hatch_per_m: 32.0,
				hatch_gain: gain,
				hatch_max: 0.90,
				..print_no_knockout()
			}),
			Some(Ink {
				color: [0.95, 0.05, 0.05],
				width: 0.0,
				..Ink::default()
			}),
		)]);
		let image = render_size(&mut renderer, 256);
		(24..100)
			.flat_map(|x| (120..136).map(move |y| (x, y)))
			.filter(|&(x, y)| {
				let pixel = image.at(x, y);
				u16::from(pixel[0]) > u16::from(pixel[2]) + 40
			})
			.count()
	};
	let flat = render(0.0);
	let steep = render(1.5);
	assert!(
		steep > flat + 200,
		"deeper shadow carries heavier hatching: {steep} red pixels at gain 1.5, {flat} at gain 0"
	);
}

/// Unlit parts (glows, eyes, screens) print flat by default, as they shade
/// nowhere else: no bands and no hatching across them.
#[test]
fn print_draws_unlit_parts_flat_by_default() {
	let Some(gpu) = gpu() else { return };
	let color = [0.9, 0.6, 0.1];
	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::unlit_cube([color[0], color[1], color[2], 1.0], false),
	);
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::IDENTITY.with_yaw(0.6),
		},
		Op::SetLight(Light {
			direction: [-1.0, 0.0, 0.0],
			shadow: 0.0,
			..Light::default()
		}),
		style(Shading::Print(print_no_knockout()), None),
	]);

	let image = render_size(&mut renderer, 128);

	for x in [44, 52, 72, 80] {
		assert!(
			near(image.at(x, 64), exact_srgb(color), 2),
			"x={x}: {:?} vs {:?}",
			image.at(x, 64),
			exact_srgb(color)
		);
	}
}

/// The ground shadow falls under the paper knockout, never over it: the
/// paper around a figure's feet stays bare paper.
#[test]
fn print_shadows_stay_under_the_paper_knockout() {
	let Some(gpu) = gpu() else { return };
	let blue = [0.10, 0.25, 0.85];
	let render = |shadow: f32| {
		let mut renderer = renderer(gpu);
		spawn(&mut renderer, 1, 1, &fixture::lit_sphere(32, None));
		renderer.world_mut().apply([
			Op::SetBackdrop(Backdrop::Color([0.04, 0.04, 0.08, 1.0])),
			Op::SetLight(Light {
				shadow,
				..Light::default()
			}),
			// Above and in front, looking down at the shadow's disc.
			Op::SetCamera {
				transform: Transform::from_translation(0.0, 2.2, 2.2).with_rotation(
					glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_4).to_array(),
				),
				fov_y: 0.8,
				near: 0.1,
				far: 50.0,
			},
			flat_print(1, blue, None),
			knockout_print(60.0),
		]);
		let image = render_size(&mut renderer, 128);
		(image, renderer.stats().shadows)
	};

	let (bare, _) = render(0.0);
	let (shadowed, shadows) = render(1.0);
	assert_eq!(shadows, 1, "the figure casts its shadow");
	let paper: Vec<(u32, u32)> = (0..128)
		.flat_map(|y| (0..128).map(move |x| (x, y)))
		.filter(|&(x, y)| is_paper(bare.at(x, y)))
		.collect();
	assert!(paper.len() > 100, "the figure has paper: {}", paper.len());
	let darkened: Vec<_> = paper
		.iter()
		.filter(|&&(x, y)| !near(shadowed.at(x, y), bare.at(x, y), 1))
		.map(|&(x, y)| (x, y, bare.at(x, y), shadowed.at(x, y)))
		.collect();
	assert!(
		darkened.is_empty(),
		"the shadow darkens {} paper pixels, such as {:?}",
		darkened.len(),
		darkened.first()
	);
}

/// Print's band edges blend over about a pixel, so the bands hold still on
/// curved surfaces instead of stair-stepping.
#[test]
fn print_band_edges_are_antialiased() {
	let Some(gpu) = gpu() else { return };
	let lit = [0.90, 0.90, 0.90];
	let shade = [0.50, 0.50, 0.50];
	let mut renderer = lit_sphere(gpu, None);
	renderer.world_mut().apply([
		style(
			Shading::Print(Print {
				t_lit: 0.30,
				t_deep: -0.30,
				rim: 0.0,
				hatch_per_m: 0.0,
				..print_no_knockout()
			}),
			None,
		),
		Op::SetPrint {
			node: NodeId(1),
			target: PrintTarget::All,
			print: PrintOverride {
				lit: Some(lit),
				shade: Some(shade),
				deep: Some([0.10, 0.10, 0.10]),
				..PrintOverride::default()
			},
		},
	]);

	let image = render_size(&mut renderer, 256);
	let [lit, shade] = [exact_srgb(lit)[0], exact_srgb(shade)[0]];
	// The lit edge (N·L = 0.3) crosses the equator near x = 171. It blends
	// over one pixel, so a row shows a value clearly between the bands only
	// where a pixel centre falls well inside that pixel; a hard edge never
	// shows one.
	let rows: Vec<u32> = (96..160).collect();
	let blended = rows
		.iter()
		.filter(|&&y| {
			(150..200).any(|x| {
				let value = image.at(x, y)[0];
				value > shade + 4 && value + 4 < lit
			})
		})
		.count();
	assert!(
		blended * 8 >= rows.len(),
		"{blended} of {} rows blend the lit band's edge",
		rows.len()
	);
}

/// Print keeps a blended part's texture alpha, as PBR does: the transparent
/// texels of glass, hair cards, and decals stay clear.
#[test]
fn print_keeps_the_transparent_texels_of_a_blended_texture_clear() {
	let Some(gpu) = gpu() else { return };
	let backdrop = [0.04, 0.04, 0.08];
	let red = [0.9, 0.1, 0.1];
	let mut samples = Vec::new();

	for print in [false, true] {
		let mut renderer = renderer(gpu);
		spawn(&mut renderer, 1, 1, &fixture::blended_textured_quad());
		renderer.world_mut().apply([
			Op::SetBackdrop(Backdrop::Color([
				backdrop[0],
				backdrop[1],
				backdrop[2],
				1.0,
			])),
			flat_print(1, red, None),
		]);

		if print {
			renderer
				.world_mut()
				.apply([style(Shading::Print(print_no_knockout()), None)]);
		}

		let image = render_size(&mut renderer, 256);
		// The quad's left half samples the opaque texel, its right half the
		// transparent one.
		samples.push((image.at(103, 128), image.at(153, 128)));
	}

	let (pbr_left, pbr_right) = samples[0];
	let (print_left, print_right) = samples[1];
	let clear = exact_srgb(backdrop);
	assert!(pbr_left[0] > 100, "PBR draws the opaque half: {pbr_left:?}");
	assert!(
		near(pbr_right, clear, 6),
		"PBR keeps the transparent half clear: {pbr_right:?}"
	);
	assert!(
		near(print_left, exact_srgb(red), 4),
		"Print draws the opaque half: {print_left:?}"
	);
	assert!(
		near(print_right, clear, 6),
		"Print keeps the transparent half clear: {print_right:?} (PBR {pbr_right:?}, backdrop \
		 {clear:?})"
	);
}

fn create_stereo_texture(gpu: &Gpu, label: &str, format: wgpu::TextureFormat) -> wgpu::Texture {
	gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some(label),
		size: wgpu::Extent3d {
			width: SIZE,
			height: SIZE,
			depth_or_array_layers: 2,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
		view_formats: &[],
	})
}

fn read_texture_layer(
	gpu: &Gpu,
	tex: &wgpu::Texture,
	layer: u32,
	aspect: wgpu::TextureAspect,
) -> Vec<u8> {
	let row = SIZE as usize * 4;
	let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
	let buf = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: None,
		size: (padded * SIZE as usize) as u64,
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	let mut enc = gpu
		.device()
		.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	enc.copy_texture_to_buffer(
		wgpu::TexelCopyTextureInfo {
			texture: tex,
			mip_level: 0,
			origin: wgpu::Origin3d {
				x: 0,
				y: 0,
				z: layer,
			},
			aspect,
		},
		wgpu::TexelCopyBufferInfo {
			buffer: &buf,
			layout: wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(padded as u32),
				rows_per_image: None,
			},
		},
		wgpu::Extent3d {
			width: SIZE,
			height: SIZE,
			depth_or_array_layers: 1,
		},
	);
	gpu.queue().submit([enc.finish()]);
	let (tx, rx) = std::sync::mpsc::channel();
	buf.map_async(wgpu::MapMode::Read, .., move |r| {
		let _ = tx.send(r);
	});
	gpu.device()
		.poll(wgpu::PollType::wait_indefinitely())
		.unwrap();
	rx.recv().unwrap().unwrap();
	let mapped = buf.get_mapped_range(..).unwrap();
	let mut out = Vec::with_capacity(row * SIZE as usize);

	for line in mapped.chunks(padded) {
		out.extend_from_slice(&line[..row]);
	}

	drop(mapped);
	buf.unmap();
	out
}

#[test]
fn single_pass_multiview_matches_two_pass_stereo_and_exports_depth() {
	let Some(gpu) = gpu() else { return };

	if !gpu.device().features().contains(wgpu::Features::MULTIVIEW) {
		eprintln!("skipping: adapter lacks Features::MULTIVIEW");

		return;
	}

	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(32, Some(1.0)));
	renderer
		.world_mut()
		.apply([style(Shading::Pbr, Some(red_ink(2.0)))]);
	renderer.advance(0.0);
	check_multiview(gpu, &mut renderer, 0.0);

	// A sky has nothing to hold the eyes together: each works out where its own
	// pixels look.
	renderer.world_mut().apply([
		Op::SetSky(Some(Sky::default())),
		Op::SetBackdrop(Backdrop::Sky),
	]);
	check_multiview(gpu, &mut renderer, 0.1);
}

/// Draws the scene for two eyes in one pass and in two, and compares them. The
/// right eye is turned by `turn` radians.
fn check_multiview(gpu: &Gpu, renderer: &mut Renderer, turn: f32) {
	let projection = glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 50.0);
	let views = [
		ViewParams {
			view: Mat4::from_translation(Vec3::new(0.4, 0.0, -3.5)),
			projection,
			viewport: [0.0, 0.0, SIZE as f32, SIZE as f32],
		},
		ViewParams {
			view: Mat4::from_rotation_y(turn) * Mat4::from_translation(Vec3::new(-0.4, 0.0, -3.5)),
			projection,
			viewport: [0.0, 0.0, SIZE as f32, SIZE as f32],
		},
	];

	let tex_ref = create_stereo_texture(gpu, "stereo ref", wgpu::TextureFormat::Rgba8Unorm);
	let layer0 = tex_ref.create_view(&wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::D2),
		base_array_layer: 0,
		array_layer_count: Some(1),
		..wgpu::TextureViewDescriptor::default()
	});
	let layer1 = tex_ref.create_view(&wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::D2),
		base_array_layer: 1,
		array_layer_count: Some(1),
		..wgpu::TextureViewDescriptor::default()
	});
	let layer_views = [&layer0, &layer1];
	renderer
		.render(&RenderTarget {
			color: TargetColor::Layers(&layer_views),
			format: wgpu::TextureFormat::Rgba8Unorm,
			size: [SIZE, SIZE],
			views: &views,
			background: Background::Scene,
			occlusion: None,
		})
		.expect("two-pass stereo render");

	let tex_mv = create_stereo_texture(gpu, "stereo mv color", wgpu::TextureFormat::Rgba8Unorm);
	let depth_mv = create_stereo_texture(gpu, "stereo mv depth", wgpu::TextureFormat::Depth32Float);
	let array_desc = wgpu::TextureViewDescriptor {
		dimension: Some(wgpu::TextureViewDimension::D2Array),
		base_array_layer: 0,
		array_layer_count: Some(2),
		..wgpu::TextureViewDescriptor::default()
	};
	let mv_color_view = tex_mv.create_view(&array_desc);
	let mv_depth_view = depth_mv.create_view(&array_desc);
	renderer
		.render(&RenderTarget {
			color: TargetColor::Multiview {
				color: &mv_color_view,
				depth: Some(&mv_depth_view),
			},
			format: wgpu::TextureFormat::Rgba8Unorm,
			size: [SIZE, SIZE],
			views: &views,
			background: Background::Scene,
			occlusion: None,
		})
		.expect("single-pass multiview render");

	let read_color = |tex: &wgpu::Texture, layer: u32| Image {
		pixels: read_texture_layer(gpu, tex, layer, wgpu::TextureAspect::All),
		width: SIZE,
	};
	let (ref_left, ref_right) = (read_color(&tex_ref, 0), read_color(&tex_ref, 1));
	let (mv_left, mv_right) = (read_color(&tex_mv, 0), read_color(&tex_mv, 1));

	assert_ne!(
		mv_left.pixels, mv_right.pixels,
		"stereo eyes must show parallax"
	);
	assert!(ink_count(&mv_left) > 20, "multiview left eye must draw ink");
	assert!(
		ink_count(&mv_right) > 20,
		"multiview right eye must draw ink"
	);

	for (eye, (mv_eye, ref_eye)) in [(&mv_left, &ref_left), (&mv_right, &ref_right)]
		.into_iter()
		.enumerate()
	{
		let matched = (0..SIZE)
			.flat_map(|y| (0..SIZE).map(move |x| (x, y)))
			.filter(|&(x, y)| near(mv_eye.at(x, y), ref_eye.at(x, y), 18))
			.count();
		assert!(
			matched > (SIZE * SIZE) as usize * 90 / 100,
			"single-pass multiview eye {eye} must match 2-pass reference ({matched}/{} pixels)",
			SIZE * SIZE
		);
	}

	let depth_bytes = read_texture_layer(gpu, &depth_mv, 1, wgpu::TextureAspect::DepthOnly);
	let min_depth = depth_bytes
		.as_chunks::<4>()
		.0
		.iter()
		.map(|b| f32::from_le_bytes(*b))
		.fold(1.0_f32, f32::min);
	assert!(
		min_depth < 0.99,
		"expected stored depth < 1.0 in eye 1 depth swapchain, got {min_depth}"
	);
}

#[test]
fn csm_real_shadows_darken_occluded_receiver() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let mut renderer = renderer(gpu);
	// Large neutral back wall at z = -1.5 facing +Z, with a blocking cube in front at z = 0.0.
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::flat_quad([-4.0, -4.0], [4.0, 4.0], -1.5, "wall"),
	);
	spawn(&mut renderer, 2, 2, &fixture::lit_cube());
	renderer.world_mut().apply([
		Op::SetTransform {
			node: NodeId(2),
			transform: Transform::from_translation(0.0, 0.0, 0.2).with_scale(0.55),
		},
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 3.8),
			fov_y: 0.9,
			near: 0.1,
			far: 50.0,
		},
		Op::SetLight(Light {
			// Light travelling toward -Z (along camera view) casts shadow straight onto wall behind cube,
			// shifted slightly right (+X) so shadow is clearly visible beside the occluder!
			direction: [0.45, -0.2, -1.0],
			color: [1.0, 1.0, 1.0],
			intensity: 4.0,
			ambient: 0.15,
			shadow: 0.0,
			camera_space: false,
		}),
		Op::SetShadows(ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution: 512,
			max_distance: 30.0,
			depth_bias: 0.001,
			normal_bias: 0.02,
			pcf_radius: 1.5,
			..ShadowConfig::default()
		}),
	]);
	renderer.advance(0.0);
	let shadowed = draw(&mut renderer);
	assert!(
		renderer
			.last_frame_profile()
			.pass_names
			.iter()
			.any(|n| n == "csm_shadows"),
		"RenderGraph must record csm_shadows pass"
	);

	// Disable shadows and render reference; shadow pixels on the right side of the cube must brighten.
	renderer.world_mut().apply([Op::SetShadows(ShadowConfig {
		enabled: false,
		..ShadowConfig::default()
	})]);
	let unshadowed = draw(&mut renderer);

	let mut darkened_pixels = 0_usize;

	for y in 12..SIZE - 12 {
		for x in (SIZE / 2 + 8)..SIZE - 8 {
			let s = shadowed.at(x, y);
			let u = unshadowed.at(x, y);

			if u[0] > 80 && i32::from(u[0]) - i32::from(s[0]) > 40 {
				darkened_pixels += 1;
			}
		}
	}

	assert!(
		darkened_pixels > 40,
		"expected real CSM shadow to darken >40 receiver pixels, got {darkened_pixels}"
	);
}

#[test]
fn clustered_forward_plus_point_and_spot_lights_illuminate_distinct_regions() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let mut renderer = renderer(gpu);
	spawn(
		&mut renderer,
		1,
		1,
		&fixture::flat_quad([-4.0, -4.0], [4.0, 4.0], 0.0, "wall"),
	);
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 4.0),
			fov_y: 0.9,
			near: 0.1,
			far: 50.0,
		},
		// Turn off sun & ambient so ONLY clustered punctual lights illuminate the wall.
		Op::SetLight(Light {
			direction: [0.0, -1.0, 0.0],
			color: [1.0, 1.0, 1.0],
			intensity: 0.0,
			ambient: 0.0,
			shadow: 0.0,
			camera_space: false,
		}),
		Op::SetPunctualLights(vec![
			PunctualLight::point([-1.2, 0.0, 0.8], [1.0, 0.05, 0.05], 8.0, 3.0),
			PunctualLight::spot(
				[1.2, 0.0, 1.2],
				[0.0, 0.0, -1.0],
				[0.05, 0.1, 1.0],
				12.0,
				4.0,
				0.25,
				0.55,
			),
		]),
	]);
	renderer.advance(0.0);
	let img = draw(&mut renderer);
	assert!(
		renderer
			.last_frame_profile()
			.pass_names
			.iter()
			.any(|n| n == "clustered_light_cull")
	);

	let left = img.at(SIZE / 4, SIZE / 2);
	let right = img.at(SIZE * 3 / 4, SIZE / 2);
	assert!(
		left[0] > 90 && left[0] > left[2].saturating_add(50),
		"left side must be lit red by PointLight, got {left:?}"
	);
	assert!(
		right[2] > 90 && right[2] > right[0].saturating_add(50),
		"right side must be lit blue by SpotLight, got {right:?}"
	);
}

/// The scene's own pass comes last, and a copy of the timestamps recorded
/// beside it used to run before it ended, so it read as no time at all.
#[test]
fn every_pass_of_a_timed_frame_reports_how_long_it_took() {
	let Some(gpu) = gpu() else { return };

	if !gpu
		.device()
		.features()
		.contains(wgpu::Features::TIMESTAMP_QUERY)
	{
		return;
	}

	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(64, None));
	renderer.world_mut().apply([Op::SetShadows(ShadowConfig {
		enabled: true,
		..ShadowConfig::default()
	})]);
	let texture = renderer.offscreen(1024, 1024).unwrap();
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, 1024, 1024);
	let assert_timed = |passes: &[PassTiming]| {
		assert!(passes.len() > 1, "{passes:?}");
		assert!(
			passes.iter().all(|pass| pass.duration_ms > 0.0),
			"{passes:?}"
		);
	};

	// Its shadow maps are only drawn in a frame in which it has moved.
	let step = |renderer: &mut Renderer, frame: u8| {
		renderer.world_mut().apply([Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(f32::from(frame) * 0.001, 0.0, 0.0),
		}]);
		renderer.advance(0.0);
	};

	renderer.set_gpu_profiling(true);

	for frame in 0..8 {
		step(&mut renderer, frame);
		renderer.render(&target).unwrap();
		assert_timed(&renderer.last_frame_profile().gpu_timings);
	}

	assert!(renderer.set_gpu_timing(true));
	let mut measured: Vec<u64> = Vec::new();

	for frame in 8..72 {
		step(&mut renderer, frame);
		renderer.render(&target).unwrap();
		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

		// The same measurement is there until the next one comes back.
		if let Some(time) = renderer.gpu_time()
			&& measured.last() != Some(&time.frame)
		{
			assert!(time.duration > std::time::Duration::ZERO);
			assert_timed(&renderer.last_frame_profile().gpu_timings);
			assert!(time.frame <= renderer.frames(), "{time:?} is yet to come");
			measured.push(time.frame);
		}
	}

	assert_eq!(renderer.frames(), 8 + 64);
	assert!(measured.is_sorted(), "{measured:?} went back");
	assert!(measured[0] > 8, "{measured:?} has frames that waited");
	assert!(
		measured.len() > 32,
		"only {} of 64 frames were measured: {measured:?}",
		measured.len()
	);
}

#[test]
fn hdr_bloom_agx_aces_and_auto_exposure_render_via_render_graph() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() || !gpu.capabilities().supports_hdr_rgba16f_render {
		return;
	}

	let mut renderer = renderer(gpu);
	renderer.set_gpu_profiling(true);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(24, None));
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
		Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(0.0, 0.0, 0.0).with_scale(0.35),
		},
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 3.0),
			fov_y: 0.9,
			near: 0.1,
			far: 50.0,
		},
		Op::SetMaterial {
			node: NodeId(1),
			part: None,
			material: MaterialOverride {
				emissive: Some([1.0, 0.6, 0.1]),
				emissive_strength: Some(12.0),
				..MaterialOverride::default()
			},
		},
		Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			tonemap: ToneMapper::AgX,
			bloom: BloomConfig {
				enabled: true,
				threshold: 1.0,
				soft_knee: 0.5,
				intensity: 0.9,
				mip_count: 4,
			},
			auto_exposure: AutoExposureConfig {
				enabled: true,
				..AutoExposureConfig::default()
			},
			..PostProcessConfig::default()
		}),
	]);
	renderer.advance(1.0 / 60.0);
	let bloom_agx = draw(&mut renderer);
	let profile = renderer.last_frame_profile().clone();
	assert!(profile.pass_names.iter().any(|n| n == "hdr_composite"));

	assert!(
		profile
			.pass_names
			.iter()
			.any(|n| n == "auto_exposure_histogram")
	);
	assert!(profile.physical_textures > 0);
	// Check halo outside the small center sphere (radius ~0.35 -> ~20px at SIZE=96) has glow!
	let halo = bloom_agx.at(SIZE / 2 + 12, SIZE / 2);
	assert!(
		halo[0] > 10,
		"expected Dual-Kawase HDR bloom halo outside emissive sphere, got {halo:?}"
	);

	// Also verify ACES Fitted tonemapper renders cleanly without Bloom.
	renderer
		.world_mut()
		.apply([Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			tonemap: ToneMapper::AcesFitted,
			..PostProcessConfig::default()
		})]);
	let no_bloom_aces = draw(&mut renderer);
	let center = no_bloom_aces.at(SIZE / 2, SIZE / 2);
	let halo_off = no_bloom_aces.at(SIZE / 2 + 12, SIZE / 2);
	assert!(
		center[0] > 180,
		"emissive core should stay bright under ACES, got {center:?}"
	);
	assert!(
		halo[0] > halo_off[0] + 8,
		"bloom halo ({halo:?}) must brighten dark surround over no-bloom ({halo_off:?})"
	);
}

#[test]
fn local_exposure_lifts_what_lies_in_the_shade() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() || !gpu.capabilities().supports_hdr_rgba16f_render {
		return;
	}

	let mut renderer = renderer(gpu);
	renderer.set_gpu_profiling(true);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(24, None));
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.8, 0.8, 0.8, 1.0])),
		Op::SetLight(Light {
			intensity: 0.0,
			ambient: 0.06,
			..Light::default()
		}),
	]);
	renderer.advance(0.0);
	// What the sky and the ball in front of it look like, and what drew them.
	let mut shown = |local_exposure, anti_aliasing| {
		let config = PostProcessConfig {
			hdr: true,
			local_exposure,
			anti_aliasing,
			..PostProcessConfig::default()
		};
		renderer.world_mut().apply([Op::SetPostProcess(config)]);
		let picture = draw(&mut renderer);
		let passes = &renderer.last_frame_profile().pass_names;
		let is_local = passes.iter().any(|name| name == "local_exposure");
		assert_eq!(is_local, local_exposure.is_some());
		(picture.at(2, 2)[0], picture.at(SIZE / 2, SIZE / 2)[0])
	};

	for anti_aliasing in [AntiAliasing::Samples, AntiAliasing::OverTime] {
		let (sky, ball) = shown(None, anti_aliasing);
		let (lifted_sky, lifted_ball) = shown(Some(LocalExposure::natural()), anti_aliasing);
		assert!(
			lifted_ball > ball + 20,
			"the ball went from {ball} to {lifted_ball}"
		);
		assert!(
			lifted_sky.abs_diff(sky) <= 6,
			"the sky went from {sky} to {lifted_sky}"
		);
		assert_eq!(shown(None, anti_aliasing), (sky, ball));
	}
}

#[test]
fn gpu_baked_hdr_ibl_and_ar_probe_tint_surface() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().is_modern() {
		return;
	}

	let mut renderer = renderer(gpu);
	spawn(&mut renderer, 1, 1, &fixture::lit_sphere(24, None));
	renderer.world_mut().apply([Op::SetLight(Light {
		direction: [0.0, -1.0, 0.0],
		color: [1.0, 1.0, 1.0],
		intensity: 0.0,
		ambient: 1.5,
		shadow: 0.0,
		camera_space: false,
	})]);
	renderer.advance(0.0);

	// Encode and decode a warm-orange Radiance .hdr sky and bake on GPU!
	let warm_hdr = HdrImage::procedural_sky(
		[2.0, 0.5, 0.05],
		[1.8, 0.4, 0.05],
		[0.6, 0.15, 0.02],
		[0.0, 1.0, 0.0],
		[2.0, 0.6, 0.1],
		4.0,
		64,
		32,
	);
	let decoded = HdrImage::from_radiance_hdr(&warm_hdr.to_radiance_hdr()).expect("valid HDR");
	assert!(renderer.bake_and_set_environment(&decoded, 32).is_some());
	let warm_img = draw(&mut renderer);
	let warm_px = warm_img.at(SIZE / 2, SIZE / 2);
	assert!(
		warm_px[0] > warm_px[2].saturating_add(40),
		"warm HDR IBL must tint sphere orange/red, got {warm_px:?}"
	);

	// Now push a live cool-blue AR spherical-harmonic probe and verify the shift.
	let mut cool_probe = EnvironmentProbe::default();
	cool_probe.sh[0] = [0.05, 0.15, 1.8];
	renderer
		.world_mut()
		.apply([Op::SetEnvironmentProbe(Some(cool_probe))]);
	let cool_img = draw(&mut renderer);
	let cool_px = cool_img.at(SIZE / 2, SIZE / 2);
	assert!(
		cool_px[2] > cool_px[0].saturating_add(40),
		"cool AR probe must tint sphere blue, got {cool_px:?}"
	);
}

#[test]
fn protocol_round_trips_modern_lighting_shadows_post_and_probe_ops() {
	let ops = vec![
		Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			tonemap: ToneMapper::AgX,
			bloom: BloomConfig {
				enabled: true,
				threshold: 1.2,
				soft_knee: 0.4,
				intensity: 0.35,
				mip_count: 5,
			},
			auto_exposure: AutoExposureConfig {
				enabled: true,
				min_ev: -3.0,
				max_ev: 7.0,
				adaptation_speed_up: 2.5,
				adaptation_speed_down: 1.2,
				key_value: 0.18,
			},
			anti_aliasing: AntiAliasing::OverTime,
			local_exposure: Some(LocalExposure::natural()),
			contact_shadows: Some(ContactShadows::natural()),
			adaptation: Some(Adaptation::natural()),
		}),
		Op::SetPunctualLights(vec![
			PunctualLight::point([1.0, 2.0, 3.0], [1.0, 0.8, 0.6], 10.0, 8.0),
			PunctualLight::spot(
				[0.0, 5.0, 0.0],
				[0.0, -1.0, 0.0],
				[0.2, 0.4, 1.0],
				20.0,
				12.0,
				0.3,
				0.6,
			)
			.with_shadow(true),
			PunctualLight::area_rect(
				[0.0, 3.0, 2.0],
				[0.0, 0.0, -1.0],
				[1.0, 1.0, 1.0],
				6.0,
				10.0,
				2.0,
				1.0,
			),
		]),
		Op::SetShadows(ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution: 1024,
			max_distance: 80.0,
			split_lambda: 0.7,
			depth_bias: 0.0008,
			normal_bias: 0.025,
			pcf_radius: 2.0,
			sun_width: 0.5,
		}),
		Op::SetEnvironmentProbe(Some(EnvironmentProbe {
			sh: [[0.5, 0.6, 0.7]; 9],
			intensity: 1.25,
		})),
	];
	let encoded = encode_ops(&ops);
	let decoded = decode_ops(&encoded).expect("valid encoded ops");
	assert_eq!(decoded, ops);
}

fn spawn_asset(renderer: &mut Renderer, id: u32, node: u32, asset: &Arc<Asset>) {
	let world = renderer.world_mut();
	world.apply([
		Op::LoadAsset {
			asset: AssetId(id),
			path: format!("models/proc_{id}.glb"),
		},
		Op::Spawn {
			node: NodeId(node),
			asset: Some(AssetId(id)),
			parent: None,
		},
	]);
	world.take_loads();
	world.asset_loaded(AssetId(id), Ok(asset.clone()));
	world.take_events();
}

/// A scene without a style is drawn with less of the mesh shader than one with
/// lines inside its shapes. These lines are too faint to see.
#[test]
fn every_part_of_the_mesh_shader_draws_a_surface_the_same() {
	let Some(gpu) = gpu() else { return };
	let gloss = ProceduralMaterial::new()
		.base_color([0.6, 0.2, 0.1, 1.0])
		.roughness(0.3);
	let faint = Ink {
		width: 0.0,
		facing: 1.0e-6,
		..Ink::default()
	};

	for (name, material) in [
		("plain", gloss.clone()),
		("another index of refraction", gloss.clone().ior(1.8)),
		("a coat", gloss.clone().clearcoat(1.0, 0.1)),
		("velvet", gloss.clone().sheen([0.2, 0.9, 1.0], 0.4)),
		(
			"glass",
			gloss.clone().transmission(0.9, 0.5, 1.2, [0.3, 0.95, 0.6]),
		),
	] {
		let picture = |ink| {
			let mut renderer = renderer(gpu);
			let sphere = Arc::new(Asset::sphere(0.85, 32, 24, material.clone()));
			spawn_asset(&mut renderer, 1, 1, &sphere);
			renderer.world_mut().apply([style(Shading::Pbr, ink)]);
			draw(&mut renderer).pixels
		};
		let furthest = picture(None)
			.iter()
			.zip(picture(Some(faint)))
			.map(|(a, b)| a.abs_diff(b))
			.max();
		assert!(furthest <= Some(1), "{name}: {furthest:?} levels apart");
	}
}

#[test]
fn extended_pbr_clearcoat_sheen_iridescence_transmission_anisotropy_and_sss_render() {
	let Some(gpu) = gpu() else { return };
	let render_mat = |mat: ProceduralMaterial| -> Image {
		let mut renderer = renderer(gpu);
		let sphere = Arc::new(Asset::sphere(0.85, 32, 24, mat));
		spawn_asset(&mut renderer, 1, 1, &sphere);
		renderer.world_mut().apply([
			Op::SetBackdrop(Backdrop::Color([0.02, 0.02, 0.04, 1.0])),
			Op::SetLight(Light {
				direction: [-0.35, -0.35, -0.85],
				color: [1.0, 1.0, 1.0],
				intensity: 3.5,
				ambient: 1.0,
				shadow: 0.0,
				..Light::default()
			}),
		]);
		draw(&mut renderer)
	};

	let matte = render_mat(
		ProceduralMaterial::new()
			.base_color([0.65, 0.08, 0.08, 1.0])
			.roughness(0.85),
	);
	let coated = render_mat(
		ProceduralMaterial::new()
			.base_color([0.65, 0.08, 0.08, 1.0])
			.roughness(0.85)
			.clearcoat(1.0, 0.06),
	);
	let velvet = render_mat(
		ProceduralMaterial::new()
			.base_color([0.1, 0.1, 0.15, 1.0])
			.roughness(0.9)
			.sheen([0.2, 0.9, 1.0], 0.4),
	);
	let irid = render_mat(
		ProceduralMaterial::new()
			.base_color([0.2, 0.2, 0.2, 1.0])
			.metallic(0.9)
			.roughness(0.25)
			.iridescence(1.0, 1.4, 480.0),
	);
	let glass = render_mat(
		ProceduralMaterial::new()
			.base_color([0.85, 0.98, 0.92, 1.0])
			.roughness(0.08)
			.ior(1.52)
			.transmission(0.95, 0.5, 1.2, [0.3, 0.95, 0.6]),
	);
	let brushed = render_mat(
		ProceduralMaterial::new()
			.base_color([0.85, 0.85, 0.9, 1.0])
			.metallic(1.0)
			.roughness(0.35)
			.anisotropy(0.85, 0.4),
	);
	let skin_sss = render_mat(
		ProceduralMaterial::new()
			.base_color([0.65, 0.5, 0.45, 1.0])
			.roughness(0.75)
			.subsurface(0.9, [1.0, 0.2, 0.1], 0.01),
	);

	// Clearcoat must add a bright specular highlight on top of matte red.
	let max_luma = |img: &Image| -> u32 {
		(16..SIZE - 16)
			.flat_map(|y| (16..SIZE - 16).map(move |x| img.at(x, y)))
			.map(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]))
			.max()
			.unwrap_or(0)
	};
	assert!(
		max_luma(&coated) > max_luma(&matte) + 25,
		"clearcoat should add glossy highlight over matte base ({} vs {})",
		max_luma(&coated),
		max_luma(&matte)
	);
	// Velvet sheen must tint the sphere noticeably cyan/blue.
	let velvet_center = velvet.at(SIZE / 2, SIZE / 2);
	assert!(
		velvet_center[2] > velvet_center[0].saturating_add(15),
		"sheen must add cyan micro-fiber reflection, got {velvet_center:?}"
	);
	// Iridescence, glass transmission, brushed anisotropy, and SSS must all render non-empty lit spheres.
	for (label, img) in [
		("iridescence", &irid),
		("glass", &glass),
		("anisotropy", &brushed),
		("subsurface", &skin_sss),
	] {
		let px = img.at(SIZE / 2, SIZE / 2);
		let sum = u32::from(px[0]) + u32::from(px[1]) + u32::from(px[2]);
		assert!(sum > 40, "{label} sphere must be visibly lit, got {px:?}");
	}
}

#[test]
fn procedural_primitives_and_projected_decal_render_and_raycast() {
	let Some(gpu) = gpu() else { return };
	let floor = Arc::new(Asset::plane(
		4.0,
		4.0,
		4,
		ProceduralMaterial::new()
			.base_color([0.85, 0.85, 0.85, 1.0])
			.roughness(0.8),
	));
	let decal = Arc::new(Asset::project_decal_onto(
		&floor,
		ProjectedDecal {
			position: [0.0, 0.0, 0.0],
			rotation: glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2).to_array(),
			size: [1.4, 1.4, 0.4],
			depth_bias: 0.01,
		},
		ProceduralMaterial::new()
			.base_color([0.95, 0.05, 0.05, 1.0])
			.unlit(true),
	));

	let mut renderer = renderer(gpu);
	spawn_asset(&mut renderer, 1, 1, &floor);
	spawn_asset(&mut renderer, 2, 2, &decal);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.02, 0.02, 0.04, 1.0])),
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 3.0, 0.0).with_rotation(
				glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2).to_array(),
			),
			fov_y: 0.8,
			near: 0.1,
			far: 50.0,
		},
		Op::SetLight(Light {
			direction: [0.0, -1.0, 0.0],
			intensity: 2.5,
			shadow: 0.0,
			..Light::default()
		}),
	]);

	// Center hits the projected red decal; outer floor hits white plane.
	let img = draw(&mut renderer);
	let center = img.at(SIZE / 2, SIZE / 2);
	let outer = img.at(SIZE / 2, 4);
	assert!(
		center[0] > 170 && center[1] < 80,
		"center must show projected red decal, got {center:?}"
	);
	assert!(
		outer[1] > center[1].saturating_add(40),
		"outer floor must remain neutral white/grey, got {outer:?} vs center {center:?}"
	);

	// Raycast downward hits the projected decal (node 2) first since it sits at y = +0.01.
	let hits = renderer
		.world()
		.raycast([0.0, 2.0, 0.0], [0.0, -1.0, 0.0], 10.0);
	assert!(!hits.is_empty(), "raycast must hit decal/floor");
	assert_eq!(hits[0].node, NodeId(2));
}

/// Two models in one encoder, of which the second has fewer vertices.
#[test]
fn a_compute_skinner_deforms_each_model_by_its_own_numbers() {
	let Some(gpu) = gpu() else { return };
	let Some(mut skinner) = ComputeSkinner::new(gpu) else {
		return;
	};
	let device = gpu.device();
	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	let copies = [6, 2].map(|joints| {
		let asset = Arc::new(Asset::from_slice(&fixture::character(joints)).unwrap());
		let pose = vec![Mat4::from_translation(Vec3::X * 100.0); joints];
		let (moved, count) = skinner
			.deform_asset_primitive(gpu, &mut encoder, &asset, 0, 0, &pose)
			.unwrap();
		assert_eq!(count as usize, asset.vertex_count());
		let size = u64::from(count) * 48;
		let copy = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("test moved vertices"),
			size,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		encoder.copy_buffer_to_buffer(moved, 0, &copy, 0, size);
		copy
	});
	gpu.queue().submit([encoder.finish()]);

	for copy in copies {
		copy.slice(..)
			.map_async(wgpu::MapMode::Read, Result::unwrap);
		let _ = device.poll(wgpu::PollType::wait_indefinitely());
		let mapped = copy.slice(..).get_mapped_range().unwrap();
		let vertices: &[[f32; 12]] = bytemuck::cast_slice(&mapped);

		// The character is less than half a metre across.
		for (index, [x, ..]) in vertices.iter().enumerate() {
			assert!((x - 100.0).abs() < 0.5, "vertex {index} is at {x}");
		}
	}
}

#[test]
#[allow(clippy::too_many_lines)]
fn gltf_pbr_extensions_ktx2_texcoord1_and_eight_bone_compute_skinning() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_compute {
		return;
	}

	let mut bin = Vec::new();
	let push_bytes = |buf: &mut Vec<u8>, bytes: &[u8]| -> (usize, usize) {
		while !buf.len().is_multiple_of(4) {
			buf.push(0);
		}

		let off = buf.len();
		buf.extend_from_slice(bytes);
		(off, bytes.len())
	};

	let pos: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
	let norm: [[f32; 3]; 3] = [[0.0, 0.0, 1.0]; 3];
	let uv0: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
	let uv1: [[f32; 2]; 3] = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75]];
	let j0: [[u8; 4]; 3] = [[0, 1, 2, 3]; 3];
	let w0: [[f32; 4]; 3] = [[0.0, 0.0, 0.0, 0.0]; 3];
	let j1: [[u8; 4]; 3] = [[5, 4, 0, 0]; 3];
	let w1: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0]; 3];

	let ibms = [Mat4::IDENTITY.to_cols_array(); 6];
	let green_mip0: Vec<u8> = [20_u8, 240, 30, 255].repeat(16);
	let ktx2_bytes = Ktx2Image::encode(4, 4, Ktx2Format::Rgba8Unorm, &[&green_mip0]);

	let (pos_off, pos_len) = push_bytes(&mut bin, bytemuck::cast_slice(&pos));
	let (norm_off, norm_len) = push_bytes(&mut bin, bytemuck::cast_slice(&norm));
	let (uv0_off, uv0_len) = push_bytes(&mut bin, bytemuck::cast_slice(&uv0));
	let (uv1_off, uv1_len) = push_bytes(&mut bin, bytemuck::cast_slice(&uv1));
	let (j0_off, j0_len) = push_bytes(&mut bin, bytemuck::cast_slice(&j0));
	let (w0_off, w0_len) = push_bytes(&mut bin, bytemuck::cast_slice(&w0));
	let (j1_off, j1_len) = push_bytes(&mut bin, bytemuck::cast_slice(&j1));
	let (w1_off, w1_len) = push_bytes(&mut bin, bytemuck::cast_slice(&w1));

	let (ibm_off, ibm_len) = push_bytes(&mut bin, bytemuck::cast_slice(&ibms));
	let (ktx_off, ktx_len) = push_bytes(&mut bin, &ktx2_bytes);

	let json = format!(
		r#"{{
			"asset":{{"version":"2.0"}},
			"extensionsRequired":[
				"KHR_materials_clearcoat",
				"KHR_materials_sheen",
				"KHR_materials_ior",
				"KHR_materials_iridescence",
				"KHR_materials_transmission",
				"KHR_materials_volume",
				"KHR_texture_basisu"
			],
			"buffers":[{{"byteLength":{bin_len}}}],
			"bufferViews":[
				{{"buffer":0,"byteOffset":{pos_off},"byteLength":{pos_len}}},
				{{"buffer":0,"byteOffset":{norm_off},"byteLength":{norm_len}}},
				{{"buffer":0,"byteOffset":{uv0_off},"byteLength":{uv0_len}}},
				{{"buffer":0,"byteOffset":{uv1_off},"byteLength":{uv1_len}}},
				{{"buffer":0,"byteOffset":{j0_off},"byteLength":{j0_len}}},
				{{"buffer":0,"byteOffset":{w0_off},"byteLength":{w0_len}}},
				{{"buffer":0,"byteOffset":{j1_off},"byteLength":{j1_len}}},
				{{"buffer":0,"byteOffset":{w1_off},"byteLength":{w1_len}}},
				{{"buffer":0,"byteOffset":{ibm_off},"byteLength":{ibm_len}}},
				{{"buffer":0,"byteOffset":{ktx_off},"byteLength":{ktx_len}}}
			],
			"accessors":[
				{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
				{{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
				{{"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}},
				{{"bufferView":3,"componentType":5126,"count":3,"type":"VEC2"}},
				{{"bufferView":4,"componentType":5121,"count":3,"type":"VEC4"}},
				{{"bufferView":5,"componentType":5126,"count":3,"type":"VEC4"}},
				{{"bufferView":6,"componentType":5121,"count":3,"type":"VEC4"}},
				{{"bufferView":7,"componentType":5126,"count":3,"type":"VEC4"}},
				{{"bufferView":8,"componentType":5126,"count":6,"type":"MAT4"}}
			],
			"images":[{{"bufferView":9,"mimeType":"image/ktx2"}}],
			"textures":[{{"extensions":{{"KHR_texture_basisu":{{"source":0}}}}}}],
			"materials":[{{
				"pbrMetallicRoughness":{{
					"baseColorTexture":{{"index":0,"texCoord":1}},
					"metallicFactor":0.0,
					"roughnessFactor":0.4
				}},
				"extensions":{{
					"KHR_materials_clearcoat":{{"clearcoatFactor":0.8,"clearcoatRoughnessFactor":0.1}},
					"KHR_materials_sheen":{{"sheenColorFactor":[0.5,0.5,0.5],"sheenRoughnessFactor":0.3}},
					"KHR_materials_ior":{{"ior":1.6}},
					"KHR_materials_iridescence":{{"iridescenceFactor":0.5,"iridescenceIor":1.3}},
					"KHR_materials_transmission":{{"transmissionFactor":0.2}},
					"KHR_materials_volume":{{"thicknessFactor":0.3,"attenuationDistance":2.0}}
				}}
			}}],
			"meshes":[{{"primitives":[{{
				"attributes":{{
					"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"TEXCOORD_1":3,
					"JOINTS_0":4,"WEIGHTS_0":5,"JOINTS_1":6,"WEIGHTS_1":7
				}},
				"material":0
			}}]}}],
			"skins":[{{"joints":[1,2,3,4,5,6],"inverseBindMatrices":8}}],
			"nodes":[
				{{"mesh":0,"skin":0}},
				{{"name":"j0"}},{{"name":"j1"}},{{"name":"j2"}},
				{{"name":"j3"}},{{"name":"j4"}},{{"name":"j5"}}
			],
			"scenes":[{{"nodes":[0,1,2,3,4,5,6]}}],
			"scene":0
		}}"#,
		bin_len = bin.len()
	);

	let mut json_bytes = json.into_bytes();

	while !json_bytes.len().is_multiple_of(4) {
		json_bytes.push(b' ');
	}

	while !bin.len().is_multiple_of(4) {
		bin.push(0);
	}

	let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
	let mut glb = Vec::with_capacity(total_len);
	glb.extend_from_slice(b"glTF");

	glb.extend_from_slice(&2_u32.to_le_bytes());
	glb.extend_from_slice(&(total_len as u32).to_le_bytes());
	glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
	glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
	glb.extend_from_slice(&json_bytes);
	glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
	glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
	glb.extend_from_slice(&bin);

	let asset = Arc::new(
		Asset::from_slice(&glb)
			.expect("glTF with PBR extensions, KTX2, TEXCOORD_1, and 8-bone skin loads"),
	);
	assert!(asset.has_eight_bone_skin());
	assert_eq!(asset.vertex_count(), 3);

	let mut skinner = ComputeSkinner::new(gpu).expect("compute skinner on Modern GPU");
	let mut joints = [Mat4::IDENTITY; 6];
	joints[5] = Mat4::from_translation(Vec3::new(3.5, -2.0, 1.25));
	let mut encoder = gpu
		.device()
		.create_command_encoder(&wgpu::CommandEncoderDescriptor {
			label: Some("test compute skin"),
		});
	let (deformed_buf, vcount) = skinner
		.deform_asset_primitive(gpu, &mut encoder, &asset, 0, 0, &joints)
		.expect("deform_asset_primitive succeeded");
	assert_eq!(vcount, 3);

	let byte_len = u64::from(vcount) * 48;
	let readback = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: Some("test compute skin readback"),
		size: byte_len,
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	encoder.copy_buffer_to_buffer(deformed_buf, 0, &readback, 0, byte_len);
	gpu.queue().submit([encoder.finish()]);

	let slice = readback.slice(..);
	let (tx, rx) = std::sync::mpsc::channel();
	slice.map_async(wgpu::MapMode::Read, move |res| {
		let _ = tx.send(res);
	});
	let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
	rx.recv().expect("map callback").expect("readback mapped");
	let mapped = slice.get_mapped_range().expect("mapped view");
	let floats: &[f32] = bytemuck::cast_slice(&mapped);
	assert!((floats[0] - 3.5).abs() < 1.0e-4, "deformed x={}", floats[0]);

	assert!((floats[1] + 2.0).abs() < 1.0e-4, "deformed y={}", floats[1]);
	assert!(
		(floats[2] - 1.25).abs() < 1.0e-4,
		"deformed z={}",
		floats[2]
	);
	assert!(
		(floats[12] - 4.5).abs() < 1.0e-4,
		"deformed v1.x={}",
		floats[12]
	);
	drop(mapped);
	readback.unmap();
}

#[test]
#[allow(clippy::too_many_lines)]
fn gpu_meshlet_frustum_hiz_culling_mega_buffer_and_devtools_inspector() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_compute {
		return;
	}

	// 1. Upload sphere into global MegaBufferPool + check BindlessMaterialTable probe.
	let sphere = Arc::new(Asset::sphere(1.0, 24, 16, ProceduralMaterial::new()));
	let mut pool = MegaBufferPool::new(gpu.device(), gpu.capabilities(), 8192, 32768);
	let (va, ia) = pool
		.upload_asset(gpu.queue(), &sphere)
		.expect("mega buffer upload succeeds");
	assert_eq!(pool.usage(), (va.count, ia.count));
	let mut bindless = BindlessMaterialTable::new(gpu.capabilities(), 256);
	let _mat_id = bindless.push_material(BindlessMaterialRecord::default());
	let _mat_buf = bindless.upload_materials(gpu.device());

	// 2. Build 3 synthetic meshlets:
	//    [0] visible in front of camera at z = -3.0
	//    [1] outside frustum at x = +40.0
	//    [2] occluded behind a Hi-Z depth wall (z = -8.0 while Hi-Z depth is 0.975)
	let meshlets = [
		GpuMeshlet {
			draw_info: [0, 36, 0, 0],
			bounds: [0.0, 0.0, -3.0, 0.5],
			cone_apex_cutoff: [0.0, 0.0, -3.0, 1.0],
			cone_axis_error: [0.0, 0.0, 1.0, 0.0],
			lod_meta: [1.0e12, 0.0, 0.0, 0.0],
		},
		GpuMeshlet {
			draw_info: [36, 36, 0, 0],
			bounds: [40.0, 0.0, -3.0, 0.5],
			cone_apex_cutoff: [40.0, 0.0, -3.0, 1.0],
			cone_axis_error: [0.0, 0.0, 1.0, 0.0],
			lod_meta: [1.0e12, 0.0, 0.0, 0.0],
		},
		GpuMeshlet {
			draw_info: [72, 36, 0, 0],
			bounds: [0.0, 0.0, -8.0, 0.4],
			cone_apex_cutoff: [0.0, 0.0, -8.0, 1.0],
			cone_axis_error: [0.0, 0.0, 1.0, 0.0],
			lod_meta: [1.0e12, 0.0, 0.0, 0.0],
		},
	];

	use wgpu::util::DeviceExt;
	let meshlet_buf = gpu
		.device()
		.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("test meshlets"),
			contents: bytemuck::cast_slice(&meshlets),
			usage: wgpu::BufferUsages::STORAGE,
		});
	let indirect_buf = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: Some("test indirect"),
		size: (size_of::<DrawIndexedIndirectArgs>() * 3) as u64,
		usage: wgpu::BufferUsages::STORAGE
			| wgpu::BufferUsages::INDIRECT
			| wgpu::BufferUsages::COPY_SRC,
		mapped_at_creation: false,
	});
	let stats_buf = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: Some("test cull stats"),
		size: size_of::<MeshletCullStats>() as u64,
		usage: wgpu::BufferUsages::STORAGE
			| wgpu::BufferUsages::COPY_DST
			| wgpu::BufferUsages::COPY_SRC,
		mapped_at_creation: false,
	});
	let hiz_tex = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("test hiz"),
		size: wgpu::Extent3d {
			width: 16,
			height: 16,
			depth_or_array_layers: 1,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::R32Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	});
	let hiz_data = vec![0.975_f32; 16 * 16];
	gpu.queue().write_texture(
		wgpu::TexelCopyTextureInfo {
			texture: &hiz_tex,
			mip_level: 0,
			origin: wgpu::Origin3d::ZERO,
			aspect: wgpu::TextureAspect::All,
		},
		bytemuck::cast_slice(&hiz_data),
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(16 * 4),
			rows_per_image: Some(16),
		},
		wgpu::Extent3d {
			width: 16,
			height: 16,
			depth_or_array_layers: 1,
		},
	);
	let hiz_view = hiz_tex.create_view(&wgpu::TextureViewDescriptor::default());

	let culler = GpuMeshletCuller::new(gpu.device());
	let view = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
	let proj = glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 100.0);
	let mut encoder = gpu
		.device()
		.create_command_encoder(&wgpu::CommandEncoderDescriptor {
			label: Some("test meshlet cull"),
		});
	culler.dispatch_cull(
		gpu.device(),
		gpu.queue(),
		&mut encoder,
		proj * view,
		Vec3::ZERO,
		512.0,
		0.8,
		0.0,
		3,
		&meshlet_buf,
		&hiz_view,
		(16, 16, 1),
		true,
		&indirect_buf,
		&stats_buf,
	);
	let readback = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: Some("test cull stats readback"),
		size: size_of::<MeshletCullStats>() as u64,
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	encoder.copy_buffer_to_buffer(&stats_buf, 0, &readback, 0, readback.size());
	gpu.queue().submit([encoder.finish()]);

	let slice = readback.slice(..);
	let (tx, rx) = std::sync::mpsc::channel();
	slice.map_async(wgpu::MapMode::Read, move |res| {
		let _ = tx.send(res);
	});
	let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
	rx.recv().expect("callback").expect("mapped");
	let mapped = slice.get_mapped_range().expect("mapped view");
	let stats: &MeshletCullStats = bytemuck::from_bytes(&mapped);
	assert_eq!(
		stats.visible_count, 1,
		"only meshlet 0 should survive culling: {stats:?}"
	);

	assert_eq!(
		stats.frustum_culled, 1,
		"meshlet 1 must be frustum-culled: {stats:?}"
	);
	assert_eq!(
		stats.hiz_culled, 1,
		"meshlet 2 must be Hi-Z occluded: {stats:?}"
	);
	drop(mapped);
	readback.unmap();

	// 3. Verify Renderer::inspect_snapshot JSON output.
	let mut ren = renderer(gpu);
	spawn_asset(&mut ren, 1, 1, &sphere);
	let _ = draw(&mut ren);
	let snap = ren.inspect_snapshot();
	assert_eq!(snap.node_count, 1);
	assert!(snap.triangles > 0);
	let json = snap.to_json();
	assert!(json.contains("\"render_tier\"") && json.contains("\"triangles\""));
}

#[test]
fn gpu_particles_and_screen_space_taa_gtao_ssr_compute_execute_on_gpu() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_compute {
		return;
	}

	// 1. Simulate 128 GPU particles under gravity + curl noise + floor bounce.
	let initial: Vec<GpuParticle> = (0..128)
		.map(|i| GpuParticle {
			pos_age: [i as f32 * 0.05, 0.1, 0.0, 0.0],
			vel_life: [0.0, -4.0, 0.0, 2.0],
			color: [1.0, 0.6, 0.2, 1.0],
			meta: [0.1, 1.0, i as f32 * 1.37, 0.0],
		})
		.collect();
	let particles = GpuParticleSystem::new(gpu.device(), &initial);
	let sim = ParticleSimParams {
		floor: Some((0.0, 0.8)),
		curl_strength: 0.5,
		..ParticleSimParams::default()
	};
	let mut encoder = gpu
		.device()
		.create_command_encoder(&wgpu::CommandEncoderDescriptor {
			label: Some("test gpu particles"),
		});
	particles.step(gpu.device(), &mut encoder, 0.05, &sim);
	let byte_len = (size_of::<GpuParticle>() * 128) as u64;
	let readback = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: Some("test particle readback"),
		size: byte_len,
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	encoder.copy_buffer_to_buffer(particles.buffer(), 0, &readback, 0, byte_len);

	// 2. Dispatch TAA, GTAO, and Hi-Z SSR compute shaders on 16x16 Rgba16Float targets!
	let ss = ScreenSpacePipelines::new(gpu.device());
	let make_tex = |label, format, usage| {
		gpu.device()
			.create_texture(&wgpu::TextureDescriptor {
				label: Some(label),
				size: wgpu::Extent3d {
					width: 16,
					height: 16,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format,
				usage,
				view_formats: &[],
			})
			.create_view(&wgpu::TextureViewDescriptor::default())
	};
	let color_curr = make_tex(
		"ss curr",
		wgpu::TextureFormat::Rgba16Float,
		wgpu::TextureUsages::TEXTURE_BINDING,
	);
	let color_hist = make_tex(
		"ss hist",
		wgpu::TextureFormat::Rgba16Float,
		wgpu::TextureUsages::TEXTURE_BINDING,
	);
	let vel = make_tex(
		"ss vel",
		wgpu::TextureFormat::Rg16Float,
		wgpu::TextureUsages::TEXTURE_BINDING,
	);
	let depth = make_tex(
		"ss depth",
		wgpu::TextureFormat::R32Float,
		wgpu::TextureUsages::TEXTURE_BINDING,
	);
	let out = make_tex(
		"ss out",
		wgpu::TextureFormat::Rgba16Float,
		wgpu::TextureUsages::STORAGE_BINDING,
	);
	let proj = glam::camera::rh::proj::directx::perspective(0.8, 1.0, 0.1, 100.0);

	let cfg = ScreenSpaceConfig::default();
	ss.dispatch_taa(
		gpu.device(),
		&mut encoder,
		proj,
		16,
		16,
		&cfg,
		&color_curr,
		&color_hist,
		&vel,
		&depth,
		&out,
	);
	ss.dispatch_gtao(
		gpu.device(),
		&mut encoder,
		proj,
		16,
		16,
		&cfg,
		&color_curr,
		&color_hist,
		&vel,
		&depth,
		&out,
	);
	ss.dispatch_ssr(
		gpu.device(),
		&mut encoder,
		proj,
		16,
		16,
		&cfg,
		&color_curr,
		&color_hist,
		&vel,
		&depth,
		&out,
	);
	gpu.queue().submit([encoder.finish()]);

	let slice = readback.slice(..);
	let (tx, rx) = std::sync::mpsc::channel();
	slice.map_async(wgpu::MapMode::Read, move |res| {
		let _ = tx.send(res);
	});
	let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
	rx.recv().expect("callback").expect("mapped");
	let mapped = slice.get_mapped_range().expect("mapped view");
	let out_p: &[GpuParticle] = bytemuck::cast_slice(&mapped);
	// Every particle started at y = 0.1 with vy = -4.0 for dt = 0.05 -> hits y = 0.0 and bounces UP (vy > 0)!
	assert!(
		out_p[0].pos_age[1] >= 0.0 && out_p[0].vel_life[1] > 2.0,
		"particle must bounce off floor y=0 with positive vy, got {:?}",
		out_p[0]
	);

	assert!((out_p[0].pos_age[3] - 0.05).abs() < 1.0e-4);
	drop(mapped);
	readback.unmap();
}

/// Builds a minimal 6-joint 8-bone GLB quad weighted 100% to bone 5 (`JOINTS_1`).
fn eight_bone_quad_glb() -> Vec<u8> {
	let push = |bin: &mut Vec<u8>, data: &[u8]| -> (usize, usize) {
		while !bin.len().is_multiple_of(4) {
			bin.push(0);
		}
		let off = bin.len();
		bin.extend_from_slice(data);
		(off, data.len())
	};

	let pos: [[f32; 3]; 6] = [
		[-0.5, -0.5, 0.0],
		[0.5, -0.5, 0.0],
		[0.5, 0.5, 0.0],
		[-0.5, -0.5, 0.0],
		[0.5, 0.5, 0.0],
		[-0.5, 0.5, 0.0],
	];
	let norm: [[f32; 3]; 6] = [[0.0, 0.0, 1.0]; 6];
	let j0: [[u8; 4]; 6] = [[0, 1, 2, 3]; 6];
	let w0: [[f32; 4]; 6] = [[0.0; 4]; 6];
	let j1: [[u8; 4]; 6] = [[5, 4, 0, 0]; 6];
	let w1: [[f32; 4]; 6] = [[1.0, 0.0, 0.0, 0.0]; 6];
	let ibms = [Mat4::IDENTITY.to_cols_array(); 6];

	let mut bin = Vec::new();
	let (p_off, p_len) = push(&mut bin, bytemuck::cast_slice(&pos));
	let (n_off, n_len) = push(&mut bin, bytemuck::cast_slice(&norm));
	let (j0_off, j0_len) = push(&mut bin, bytemuck::cast_slice(&j0));
	let (w0_off, w0_len) = push(&mut bin, bytemuck::cast_slice(&w0));
	let (j1_off, j1_len) = push(&mut bin, bytemuck::cast_slice(&j1));
	let (w1_off, w1_len) = push(&mut bin, bytemuck::cast_slice(&w1));
	let (ibm_off, ibm_len) = push(&mut bin, bytemuck::cast_slice(&ibms));
	while !bin.len().is_multiple_of(4) {
		bin.push(0);
	}

	let json = format!(
		r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{p_off},"byteLength":{p_len}}},{{"buffer":0,"byteOffset":{n_off},"byteLength":{n_len}}},{{"buffer":0,"byteOffset":{j0_off},"byteLength":{j0_len}}},{{"buffer":0,"byteOffset":{w0_off},"byteLength":{w0_len}}},{{"buffer":0,"byteOffset":{j1_off},"byteLength":{j1_len}}},{{"buffer":0,"byteOffset":{w1_off},"byteLength":{w1_len}}},{{"buffer":0,"byteOffset":{ibm_off},"byteLength":{ibm_len}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":6,"type":"VEC3","min":[-0.5,-0.5,0],"max":[0.5,0.5,0]}},{{"bufferView":1,"componentType":5126,"count":6,"type":"VEC3"}},{{"bufferView":2,"componentType":5121,"count":6,"type":"VEC4"}},{{"bufferView":3,"componentType":5126,"count":6,"type":"VEC4"}},{{"bufferView":4,"componentType":5121,"count":6,"type":"VEC4"}},{{"bufferView":5,"componentType":5126,"count":6,"type":"VEC4"}},{{"bufferView":6,"componentType":5126,"count":6,"type":"MAT4"}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.95,0.2,0.15,1.0],"metallicFactor":0.0,"roughnessFactor":0.8}},"doubleSided":true}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"JOINTS_0":2,"WEIGHTS_0":3,"JOINTS_1":4,"WEIGHTS_1":5}},"material":0}}]}}],"skins":[{{"joints":[1,2,3,4,5,6],"inverseBindMatrices":6}}],"nodes":[{{"mesh":0,"skin":0}},{{"name":"j0"}},{{"name":"j1"}},{{"name":"j2"}},{{"name":"j3"}},{{"name":"j4"}},{{"name":"j5"}}],"scenes":[{{"nodes":[0,1,2,3,4,5,6]}}],"scene":0}}"#,
		bin.len()
	);
	let mut json_bytes = json.into_bytes();
	while !json_bytes.len().is_multiple_of(4) {
		json_bytes.push(b' ');
	}
	let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
	let mut glb = Vec::with_capacity(total);
	glb.extend_from_slice(b"glTF");
	glb.extend_from_slice(&2_u32.to_le_bytes());
	glb.extend_from_slice(&(total as u32).to_le_bytes());
	glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
	glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
	glb.extend_from_slice(&json_bytes);
	glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
	glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
	glb.extend_from_slice(&bin);
	glb
}

#[test]
fn live_eight_bone_compute_skinning_renders_bone_five_translation() {
	let Some(gpu) = gpu() else { return };

	if !gpu.capabilities().supports_compute {
		return;
	}

	let asset = Arc::new(Asset::from_slice(&eight_bone_quad_glb()).expect("8-bone quad loads"));
	assert!(asset.has_eight_bone_skin());

	let mut renderer = Renderer::new(gpu);
	renderer.world_mut().apply([
		Op::SetBackdrop(Backdrop::Color([0.05, 0.08, 0.12, 1.0])),
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 0.0, 3.0),
			fov_y: 0.9,
			near: 0.1,
			far: 50.0,
		},
		Op::LoadAsset {
			asset: AssetId(1),
			path: "eight.glb".into(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(AssetId(1)),
			parent: None,
		},
	]);
	renderer.world_mut().take_loads();
	renderer.world_mut().asset_loaded(AssetId(1), Ok(asset));
	renderer.advance(0.0);

	let (w, h) = (64, 64);
	let tex = renderer.offscreen(w, h).unwrap();
	let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, w, h);

	renderer.render(&target).unwrap();
	let rest_px = renderer.read_back(&tex).unwrap();
	let center = ((h / 2) * w + (w / 2)) as usize * 4;
	assert!(
		rest_px[center] > rest_px[center + 2] + 40,
		"rest 8-bone quad should be red at center, got {:?}",
		&rest_px[center..center + 4]
	);

	// Translate bone 5 (`j5`, stored exclusively in JOINTS_1/WEIGHTS_1) off to the right.
	renderer.world_mut().apply([Op::SetPartOffset {
		node: NodeId(1),
		part: "j5".into(),
		offset: Transform::from_translation(4.0, 0.0, 0.0),
		seconds: 0.0,
	}]);
	renderer.advance(1.0 / 60.0);
	renderer.render(&target).unwrap();
	let moved_px = renderer.read_back(&tex).unwrap();
	assert!(
		moved_px[center] < rest_px[center] - 40,
		"moving bone 5 should move quad away from center: rest={:?} moved={:?}",
		&rest_px[center..center + 4],
		&moved_px[center..center + 4]
	);
}

#[test]
fn skinned_crowds_batch_into_single_instanced_draw_with_shadows() {
	let Some(gpu) = gpu() else { return };

	let character = Arc::new(Asset::from_slice(&fixture::character(12)).expect("character loads"));
	let floor = Arc::new(Asset::plane(
		30.0,
		30.0,
		4,
		ProceduralMaterial::new().base_color([0.4, 0.45, 0.38, 1.0]),
	));

	let mut renderer = Renderer::new(gpu);
	let mut ops = vec![
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 4.0, 12.0),
			fov_y: 0.85,
			near: 0.1,
			far: 100.0,
		},
		Op::SetShadows(ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution: 1024,
			max_distance: 40.0,
			..ShadowConfig::default()
		}),
		Op::LoadAsset {
			asset: AssetId(0),
			path: "floor.glb".into(),
		},
		Op::LoadAsset {
			asset: AssetId(1),
			path: "char.glb".into(),
		},
		Op::Spawn {
			node: NodeId(0),
			asset: Some(AssetId(0)),
			parent: None,
		},
	];

	for i in 0..8_u32 {
		let node = NodeId(1 + i);
		ops.push(Op::Spawn {
			node,
			asset: Some(AssetId(1)),
			parent: None,
		});
		ops.push(Op::SetTransform {
			node,
			transform: Transform::from_translation((i as f32 - 3.5) * 1.4, 0.0, 0.0),
		});
		ops.push(Op::Play {
			node,
			play: Play::new("sway").phase(i as f32 / 8.0),
		});
	}

	renderer.world_mut().apply(ops);
	renderer.world_mut().take_loads();
	renderer.world_mut().asset_loaded(AssetId(0), Ok(floor));
	renderer.world_mut().asset_loaded(AssetId(1), Ok(character));

	let tex = renderer.offscreen(128, 128).unwrap();
	let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, 128, 128);

	let mut stats = FrameStats::default();

	for _ in 0..3 {
		renderer.advance(1.0 / 60.0);
		stats = renderer.render(&target).unwrap();
	}

	assert!(stats.instances >= 8, "expected >= 8 instances: {stats:?}");
	assert!(
		stats.draws <= 2,
		"expected 8 skinned characters + floor to batch into <= 2 draws: {stats:?}"
	);
	assert!(
		stats.shadow_draws <= 8,
		"expected batched shadow caster draws across cascades: {stats:?}"
	);
}
