//! A film of a boy who takes a mango from a stump, carries it to his father, and
//! gives it to him.
//!
//! Every call that a game needs for it is in [`hand_over`].

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_game::Character;
use leptoskit_game::Entity;
use leptoskit_game::Hand;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::World;

use crate::film::Order;

/// How high the stump is, where it stands, and where the mango lies on it.
pub const STUMP: f32 = 0.62;
pub const STUMP_AT: Vec3 = Vec3::new(0.0, 0.0, 0.36);
pub const LIES: Vec3 = Vec3::new(-0.1, STUMP, 0.28);
/// Where the father stands, and how far he is turned to the left, in degrees.
/// That is 0.83 m from where the boy stops, face to face, as the clips of a boy
/// who gives and a man who takes are made for. In both, the hand goes to a point
/// 2 cm to the right of its own hips, so the two stand 4 cm aside.
pub const FATHER_AT: Vec3 = Vec3::new(3.61, 0.0, 0.153);
pub const FATHER_TURNED: f32 = -93.9;
/// How long the film is, in seconds.
pub const SECONDS: f32 = 13.0;
/// Where the camera is at first. It comes nearer as they do.
pub const SEEN_FROM: Vec3 = Vec3::new(-0.3, 1.3, 3.3);
pub const LOOKS: f32 = 0.95;

/// When the boy reaches for the mango, when he turns to his father, and when his
/// father sees him come, in seconds.
const REACHES: f32 = 0.5;
const STANDS: f32 = 1.7;
const NOTICES: f32 = 2.2;
/// How long before it passes the father's hand sets out for the mango itself. His
/// clip brings it near, and how near depends on how he is built.
const COMES: f32 = 0.6;
/// Half of how high it is, which is how far a hand closes around it.
const HALF: f32 = 0.025;
/// Where a hand's fingers point that lies under it, along its own axes.
const FINGERS: Vec3 = Vec3::new(-0.7, 0.0, -0.7);
/// The arm he carries it with, and how long it takes to get there, or away.
const CARRY: &str = "carry_right";
const FADE: f32 = 0.5;
/// How long his father takes to bring it to himself.
const KEEPS: f32 = 1.2;

/// Where the boy goes.
pub fn orders() -> Vec<Order> {
	vec![
		Order::Wait(STANDS),
		Order::Turn,
		Order::Walk(1.0, 1.0),
		Order::Stop,
		Order::Wait(1.5),
	]
}

/// When something passes from the one to the other, in seconds after `give` and
/// `take` begin. The clips have a label there.
pub fn passes(clips: &Asset) -> f32 {
	let mut labels = clips.clip_labels("give").iter();
	let label = labels.find(|label| label.name == "passes");
	label.map_or(0.0, |label| label.start)
}

/// What the two do with the mango after `time` seconds, when it `passes` so long
/// after `give` begins.
pub fn hand_over(
	world: &mut World,
	[boy, father]: [Entity; 2],
	mango: Entity,
	(time, passes): (f32, f32),
) {
	let from_above = Touch::at(mango).grip(HALF).facing(Vec3::Y);
	// The boy's palm is on top of it, so the other side is free for his father's.
	let from_below = Touch::at(mango).facing(Vec3::NEG_Y).pointing(FINGERS);
	let Some(son) = world.get_component_mut::<Character>(boy) else {
		return;
	};
	// He has come to a stop in front of his father.
	let begins = son.motion() == Some("stop") && son.is_finished();
	// How long it takes until the mango passes.
	let mut left = f32::INFINITY;

	if begins {
		son.set_layer(CARRY, 0.0, FADE);
		son.play("give");
		// The clip looks at the mango by itself. A gaze would turn the chest too,
		// and take the hand away from where the other one comes to.
		son.look_freely();
	} else if son.motion() == Some("give") {
		let length = son.motions().duration("give").unwrap_or_default();
		left = passes - son.phase() * length;

		if left <= 0.0 {
			son.look_at(father);
		}
	} else if son.hand(Hand::Right) == Reach::There {
		son.hold(Hand::Right, from_above);
		son.set_layer(CARRY, 1.0, FADE);
		son.look_at(father);
	} else if son.held(Hand::Right).is_none() && (REACHES..STANDS).contains(&time) {
		son.reach_for(Hand::Right, from_above);
		son.look_at(mango);
	}

	let Some(father) = world.get_component_mut::<Character>(father) else {
		return;
	};

	if begins {
		// In the same step, so both are at the same moment from then on.
		father.play("take");
		father.look_freely();
	} else if father.motion() == Some("take") && father.held(Hand::Right).is_none() {
		if left <= 0.0 {
			father.hold(Hand::Right, from_below.grip(HALF));
			father.set_layer(CARRY, 1.0, KEEPS);
		} else if left <= COMES {
			// An open palm under it. It closes when the boy lets go.
			father.reach_for(Hand::Right, from_below.above(HALF).over(COMES));
		}
	} else if time > NOTICES {
		father.look_at(boy);
	}
}
