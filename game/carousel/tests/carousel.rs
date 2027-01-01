//! The game runs without a window: its shapes ride round, and its button turns
//! them back.

use carousel::Meter;
use leptoskit::game::GameApp;
use leptoskit::game::Mesh3d;
use leptoskit::game::Transform3d;
use leptoskit::game::World;
use leptoskit::game::glam::Vec3;

fn places(world: &World) -> Vec<Vec3> {
	let mut places = Vec::new();
	world.for_each_read::<(&Transform3d, &Mesh3d)>(|(place, _)| places.push(place.translation));
	places
}

#[test]
fn five_hundred_shapes_stand_and_a_third_of_them_ride() {
	let mut app = carousel::app().expect("the dancer loads");
	let before = places(app.world());

	for _ in 0..30 {
		app.update(1.0 / 60.0);
	}

	let after = places(app.world());
	let moved = before
		.iter()
		.zip(&after)
		.filter(|(before, after)| before.distance(**after) > 0.01)
		.count();
	assert!(before.len() > 500, "{} shapes", before.len());
	assert_eq!(moved, 156);
}

#[test]
fn the_interface_lays_out() {
	let interface = carousel::hud(Meter::default(), &GameApp::new().sender());
	assert!(interface.validate().is_ok());
}

/// Where the inner ring's first shape is, as an angle round the dancer.
#[cfg(not(target_arch = "wasm32"))]
fn angle(world: &World) -> f32 {
	let place = places(world)
		.into_iter()
		.find(|place| (place.with_y(0.0).length() - 4.2).abs() < 1.0e-3)
		.expect("the inner ring has shapes");
	place.z.atan2(place.x)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pressing_the_button_turns_the_rings_back() {
	use leptoskit::game::GameSession;
	use leptoskit::game::leptoskit_3d;

	// Only a machine with no GPU is let off. Any other failure is one.
	if let Err(leptoskit_3d::Error::NoAdapter(why)) = leptoskit_3d::Gpu::headless() {
		eprintln!("skipping: {why}");
		return;
	}

	let mut app = carousel::app().expect("the dancer loads");
	let game = app.sender();
	let mut session = GameSession::new(app, 640, 360);
	// Which way the ring went in one frame.
	let frame = |session: &mut GameSession| {
		let before = angle(session.app().world());
		let pixels = session
			.step_and_render(1.0 / 60.0, |_| carousel::hud(Meter::default(), &game))
			.expect("the frame draws");
		let pixels = pixels.as_chunks::<4>().0;
		assert!(pixels.iter().any(|pixel| *pixel != pixels[0]));
		angle(session.app().world()) - before
	};

	let forwards = frame(&mut session);
	session.tap_hud_point(140.0, 194.0);

	let mut turned = forwards;
	for _ in 0..100 {
		turned = frame(&mut session);
	}

	assert!(forwards * turned < 0.0, "{forwards} then {turned}");
}
