//! The tone curve a game asks for in its settings is the one it is drawn
//! with. `leptoskit_3d`'s `tests/tone_curve.rs` checks the curve itself.
#![cfg(not(target_arch = "wasm32"))]

use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::World;
use leptoskit_game::leptoskit_3d::Backdrop;
use leptoskit_game::leptoskit_3d::ToneMapper;

#[test]
fn a_game_can_ask_for_blenders_tone_curve() {
	let Ok(device) = GpuHub::global().device(None) else {
		eprintln!("skipping: no GPU");
		return;
	};

	if !device.capabilities().is_modern() || !device.capabilities().supports_hdr_rgba16f_render {
		eprintln!("skipping: the GPU draws no HDR target");
		return;
	}

	let mut renderer = GameRenderer3d::new().unwrap();
	let mut world = World::new();
	let settings = world.get_or_insert_default::<Render3dSettings>();
	settings.backdrop = Backdrop::Color([0.9, 0.55, 0.38, 1.0]);
	settings.post_process.tonemap = ToneMapper::AgXMediumHighContrast;
	let picture = renderer.render_frame(&mut world, None, 8, 8).unwrap();

	// What Blender 5.1 shows for this colour.
	for (shown, expected) in picture.iter().zip([206_u8, 181, 167, 255]) {
		assert!(shown.abs_diff(expected) <= 2, "{:?}", &picture[..4]);
	}
}
