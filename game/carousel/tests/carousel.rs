//! The game runs without a window: its shapes ride round, and its button turns
//! them back.

use carousel::Meter;
use leptoskit::game::GameSession;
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
	let interface = carousel::hud(Meter::default());
	assert!(interface.validate().is_ok());
}

/// Where the inner ring's first shape is, as an angle round the dancer.
fn angle(world: &World) -> f32 {
	let place = places(world)
		.into_iter()
		.find(|place| (place.with_y(0.0).length() - 4.2).abs() < 1.0e-3)
		.expect("the inner ring has shapes");
	place.z.atan2(place.x)
}

#[test]
fn pressing_the_button_turns_the_rings_back() {
	let app = carousel::app().expect("the dancer loads");
	let mut session = GameSession::new(app, 640, 360);
	// Which way the ring went in one frame.
	let frame = |session: &mut GameSession| {
		let before = angle(session.app().world());
		let pixels = session.step_and_render(1.0 / 60.0, |_| carousel::hud(Meter::default()))?;
		let pixels = pixels.as_chunks::<4>().0;
		assert!(pixels.iter().any(|pixel| *pixel != pixels[0]));
		Ok::<_, leptoskit::game::Error>(angle(session.app().world()) - before)
	};

	let forwards = match frame(&mut session) {
		Ok(turned) => turned,
		// A machine with no GPU cannot draw the frame.
		Err(error) => {
			eprintln!("skipping: {error}");
			return;
		}
	};
	session.tap_hud_point(140.0, 194.0);

	let mut turned = forwards;
	for _ in 0..100 {
		turned = frame(&mut session).expect("later frames draw too");
	}

	assert!(forwards * turned < 0.0, "{forwards} then {turned}");
}
