//! The sky a game asks for in its settings is the one its 3D scene stands
//! under. `leptoskit_3d`'s `src/sky/tests.rs` checks the sky itself.
#![cfg(not(target_arch = "wasm32"))]

use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::World;
use leptoskit_game::leptoskit_3d::Backdrop;
use leptoskit_game::leptoskit_3d::Sky;

#[test]
fn a_game_can_change_its_sky_and_take_it_away() {
	if GpuHub::global().device(None).is_err() {
		eprintln!("skipping: no GPU");
		return;
	}

	let mut renderer = GameRenderer3d::new().unwrap();
	let mut world = World::new();
	let mut draw = |sky: Option<Sky>| {
		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.backdrop = Backdrop::Sky;
		settings.sky = sky;
		renderer.render_frame(&mut world, None, 16, 16).unwrap()
	};
	let brightness = |picture: &[u8]| picture.iter().map(|value| u64::from(*value)).sum::<u64>();
	let none = draw(None);
	let noon = draw(Some(Sky::default()));
	let dusk = draw(Some(Sky {
		sky_illuminance: 2_000.0,
		..Sky::default()
	}));
	assert!(
		brightness(&noon) > brightness(&dusk),
		"noon is brighter than dusk"
	);
	assert!(
		brightness(&dusk) > brightness(&none),
		"dusk is brighter than nothing"
	);
	assert_eq!(draw(None), none);
}
