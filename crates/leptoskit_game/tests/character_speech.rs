//! People who say something. The figure is made in code, and so is the voice; see
//! `support/figure.rs`.

#[path = "support/figure.rs"]
mod figure;
#[path = "support/rig.rs"]
mod rig;

use std::f32::consts::TAU;
use std::sync::Arc;

use leptoskit_3d::Asset;
use leptoskit_game::AudioClip;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::Letter;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Speech;
use rig::Rig;
use rig::STEP;
use rig::still;

fn standing(model: &Arc<Asset>) -> Rig {
	let body = Arc::new(Body::new(model).unwrap());
	let motions = Motions::new().with(&body, &Motion::new("stand")).unwrap();
	let character = Character::new(&body, &Arc::new(motions)).playing("stand");

	Rig::new(character, still)
}

/// A second of a voice that says "aha".
fn aha() -> Arc<Speech> {
	const HERTZ: u32 = 48_000;
	let samples = (0..HERTZ).map(|index| (TAU * 1000.0 * index as f32 / HERTZ as f32).sin());
	let letters = [('a', 0.0, 0.4), ('h', 0.4, 0.5), ('a', 0.5, 1.0)];
	let letters = letters.map(|(letter, start, end)| Letter { letter, start, end });

	Arc::new(Speech::new(
		&AudioClip::new(HERTZ, samples.collect()),
		&letters,
	))
}

fn face(rig: &mut Rig, shape: &str) -> f32 {
	rig.character().face(shape).unwrap()
}

#[test]
fn someone_says_a_line_and_shuts_their_mouth() {
	let mut rig = standing(&figure::figure(1.0));
	assert_eq!(rig.character().saying(), None);
	rig.character_mut().say(&aha());
	assert_eq!(rig.character().saying(), Some(0.0));

	rig.seconds(0.25);
	assert!(face(&mut rig, "jawOpen") > 0.25);
	let second = rig.character().saying().unwrap();
	assert!((second - (0.25 - STEP)).abs() < 1.0e-3, "{second}");

	rig.seconds(1.0);
	assert_eq!(rig.character().saying(), None);
	assert_eq!(face(&mut rig, "jawOpen"), 0.0);
}

#[test]
fn someone_can_be_hushed_and_can_begin_half_way() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().say_from(&aha(), 0.6);
	assert_eq!(rig.character().saying(), Some(0.6));
	rig.seconds(0.2);
	assert!(face(&mut rig, "jawOpen") > 0.25);

	rig.character_mut().hush();
	assert_eq!(rig.character().saying(), None);
	rig.steps(1);
	assert!(
		face(&mut rig, "jawOpen") > 0.2,
		"a mouth does not snap shut"
	);
	rig.seconds(0.2);
	assert_eq!(face(&mut rig, "jawOpen"), 0.0);
}

#[test]
fn people_smile_while_they_talk() {
	let mut rig = standing(&figure::figure(1.0));
	rig.character_mut().set_face("mouthSmileLeft", 0.5, 0.0);
	rig.character_mut().say(&aha());
	rig.seconds(0.25);
	let smile = face(&mut rig, "mouthSmileLeft");
	assert!((0.5..0.65).contains(&smile), "{smile}");
	rig.seconds(1.0);
	assert_eq!(face(&mut rig, "mouthSmileLeft"), 0.5);
}

#[test]
fn a_model_that_cannot_open_its_mouth_says_nothing() {
	let mut rig = standing(&figure::without_a_jaw());
	assert_eq!(rig.character().face("jawOpen"), None);
	rig.character_mut().say(&aha());
	assert_eq!(rig.character().saying(), None);
	rig.seconds(0.25);
	assert_eq!(face(&mut rig, "mouthSmileLeft"), 0.0);
}
