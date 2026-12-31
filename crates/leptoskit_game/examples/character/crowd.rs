//! What a frame costs with people at a distance.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_game::Body;
use leptoskit_game::Camera3d;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Cue;
use leptoskit_game::DirectionalLight3d;
use leptoskit_game::GameApp;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Mesh3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::Transform3d;
use leptoskit_game::leptoskit_3d::ShadowConfig;
use leptoskit_game::propagate_transforms;

use crate::Cast;
use crate::STEP;

const PEOPLE: u8 = 20;
/// How far away the first of them is, and the last, in metres.
const NEAR: f32 = 10.0;
const FAR: f32 = 30.0;
/// How many stand in a row, and how far apart.
const ROW: u8 = 4;
const APART: f32 = 1.4;
const EYES: f32 = 1.6;
const PICTURE: [u32; 2] = [1920, 1080];
/// Frames that are not timed, in which everything gets to the GPU.
const WARM_UP: usize = 40;
const TIMED: usize = 160;

/// Prints what a frame takes with nobody there, with everybody in the levels
/// that suit them, and with everybody in the finest.
pub fn time(cast: &Cast, motion: &str) -> Result<(), Box<dyn Error>> {
	let finest = Arc::new(Body::new(cast.body.model())?);
	let mut renderer = GameRenderer3d::new()?;

	for (what, body, people) in [
		("nobody", &cast.body, 0),
		("levels", &cast.body, PEOPLE),
		("finest", &finest, PEOPLE),
		("levels again", &cast.body, PEOPLE),
		("finest again", &finest, PEOPLE),
	] {
		let character = Character::new(body, cast.motions());
		let times = frames(&mut renderer, &character, motion, people)?;
		let at = |share: f32| {
			let [step, frame] = times[(TIMED as f32 * share) as usize];
			[step, frame].map(|time| time.as_secs_f64() * 1.0e3)
		};
		let ([step, middle], [_, slow]) = (at(0.5), at(0.95));
		println!(
			"{what:<13} {middle:6.2} ms a frame, 95th {slow:6.2} ms, of which steps {step:.3} ms"
		);
	}

	Ok(())
}

/// How long the steps and the whole of each frame take, the shortest first.
/// Drawing one waits for the GPU, and reads the picture back.
fn frames(
	renderer: &mut GameRenderer3d,
	character: &Character,
	motion: &str,
	people: u8,
) -> Result<Vec<[Duration; 2]>, Box<dyn Error>> {
	let mut app = GameApp::new();
	app.add_plugin(CharacterPlugin);
	let world = app.world_mut();
	world.insert(Render3dSettings {
		shadows: ShadowConfig {
			enabled: true,
			..ShadowConfig::default()
		},
		..Render3dSettings::default()
	});
	world.spawn((DirectionalLight3d::default(),));
	world.spawn((Transform3d::from_xyz(0.0, EYES, 0.0), Camera3d::default()));

	for person in 0..people {
		let row = person / ROW;
		let aside = f32::from(person % ROW) - f32::from(ROW - 1) / 2.0;
		let away = NEAR + (FAR - NEAR) * f32::from(row) / f32::from((people - 1) / ROW);
		let cue = Cue::new(motion.to_owned()).from(f32::from(person) / f32::from(people));
		world.spawn((
			Transform3d::from_xyz(aside * APART, 0.0, -away),
			Mesh3d::new(Arc::clone(character.body().model())),
			character.clone().playing(cue),
		));
	}

	let mut times = Vec::new();
	let [width, height] = PICTURE;

	for _ in 0..WARM_UP + TIMED {
		let start = Instant::now();
		app.update(STEP);
		propagate_transforms(app.world_mut());
		let stepped = start.elapsed();
		renderer.render_frame(app.world_mut(), None, width, height)?;
		times.push([stepped, start.elapsed()]);
	}

	times.drain(..WARM_UP);
	times.sort_unstable_by_key(|[_, frame]| *frame);

	Ok(times)
}
