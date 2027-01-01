use crate::util::Result;
use glam::{Quat, Vec3};
use leptoskit_3d::{Asset, AssetId, Backdrop, Gpu, Light, NodeId, Op, Renderer, Transform};
use std::{fs::File, path::Path, sync::Arc};

pub fn render(dir: &Path, asset: Asset) -> Result<()> {
	let gpu = Gpu::headless()?;
	let mut renderer = Renderer::new(&gpu);
	let world = renderer.world_mut();
	// Keep the RPG review eye in metres after the Y-up conversion so that
	// the vertical field of view gives the same projected stone height.
	const EYE: Vec3 = Vec3::new(0.076, 0.11, 0.23);
	let rotation = Quat::from_rotation_y(EYE.x.atan2(EYE.z))
		* Quat::from_rotation_x(-(EYE.y / EYE.length()).asin());
	world.apply([
		Op::LoadAsset {
			asset: AssetId(1),
			path: "beach_stone.glb".into(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(AssetId(1)),
			parent: None,
		},
		Op::SetCamera {
			transform: Transform {
				translation: EYE.to_array(),
				rotation: rotation.to_array(),
				..Transform::IDENTITY
			},
			fov_y: 21_f32.to_radians(),
			near: 0.005,
			far: 2.,
		},
		Op::SetLight(Light {
			direction: [0.15, -0.21, -0.12],
			shadow: 0.,
			..Light::default()
		}),
		Op::SetBackdrop(Backdrop::Color([0.135, 0.125, 0.11, 1.])),
	]);
	world.take_loads();
	world.asset_loaded(AssetId(1), Ok(Arc::new(asset)));

	renderer.advance(0.);

	let pixels = renderer.render_to_rgba(1024, 1024)?;
	let mut png = png::Encoder::new(
		File::create(dir.join("engine_beach_stone.png"))?,
		1024,
		1024,
	);
	png.set_color(png::ColorType::Rgba);
	png.set_depth(png::BitDepth::Eight);
	let mut writer = png.write_header()?;
	writer.write_image_data(&pixels)?;
	writer.finish()?;
	Ok(())
}
