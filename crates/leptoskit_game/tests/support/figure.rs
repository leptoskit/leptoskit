//! A person made of bones and boxes, for tests that move one.
//!
//! The clips are worked out, not captured, so that what a test measures is
//! known: through every stance of the walk the foot is still and flat on the
//! ground, exactly. The clip `amble` is the same walk done badly: its feet
//! slide by [`DRIFT`] while they stand, and its toes go through the ground.

#![allow(dead_code)]

use std::f32::consts::FRAC_PI_2;
use std::f32::consts::PI;
use std::f32::consts::TAU;
use std::sync::Arc;

use glam::Mat3;
use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ClipLabel;

/// Metres a second the adult walks at.
pub const WALK_SPEED: f32 = 1.3;
/// Seconds of a walking cycle: two steps.
pub const WALK_CYCLE: f32 = 1.0;
/// The share of a cycle a foot is on the ground.
pub const STANCE: f32 = 0.6;

/// How far a foot of `amble` slides while it stands, in metres.
pub const DRIFT: f32 = 0.05;
/// The share of a cycle after which its heel comes up.
pub const HEEL_STANCE: f32 = 0.42;
/// How far that heel comes up, in radians.
pub const HEEL_UP: f32 = 0.6;
/// How far the left arm and hand of `roll` are rolled, in radians.
pub const ROLLED: f32 = 1.0;
/// How far the mouth of `talk` opens.
pub const TALK: f32 = 0.5;
/// How far a shape moves all of its mesh to the figure's left at a weight of 1,
/// in metres.
pub const SHAPED: f32 = 0.5;
/// How far down the head of [`sitting`] looks at rest, in radians.
pub const BENT: f32 = 0.6;
/// When the hand of `pick_up` is down, and when that of `throw` is the fastest,
/// in seconds.
pub const TAKES_AFTER: f32 = 1.0;
pub const THROWS_AFTER: f32 = 0.5;
/// How often the walking clips repeat their cycle.
const CYCLES: u8 = 3;

const RATE: f32 = 30.0;
const THIGH: f32 = 0.42;
const CALF: f32 = 0.42;
const ANKLE: f32 = 0.06;
const HIPS: f32 = 0.92;
const HIP_DROP: f32 = 0.02;

/// From the wrist to the knuckle of the middle finger, half of how thick the
/// palm is, the length of a bone in a finger, and half of how thick that is. The
/// arms hang down, and the palms face the body.
pub const KNUCKLES: f32 = 0.085;
pub const PALM: f32 = 0.018;
pub const FINGER: f32 = 0.03;
pub const PAD: f32 = 0.008;

/// Where a bone of the left thumb ends. It is as thick as a finger.
pub const THUMB: [f32; 3] = [-0.01, -0.02, 0.024];

/// Name, parent, and place in the parent, in metres. The parents of the hips
/// are not here: the hips hang from a root that turns the model upright, as
/// files from tools that have `Z` up do.
const BONES: [(&str, usize, [f32; 3]); 52] = [
	("pelvis", 0, [0.0, HIPS, 0.0]),
	("spine_01", 0, [0.0, 0.1, 0.0]),
	("spine_02", 1, [0.0, 0.2, 0.0]),
	("head", 2, [0.0, 0.3, 0.0]),
	("upperarm_l", 22, [0.15, 0.0, 0.0]),
	("lowerarm_l", 4, [0.0, -0.28, 0.0]),
	("hand_l", 5, [0.0, -0.26, 0.0]),
	("upperarm_r", 23, [-0.15, 0.0, 0.0]),
	("lowerarm_r", 7, [0.0, -0.28, 0.0]),
	("hand_r", 8, [0.0, -0.26, 0.0]),
	("thigh_l", 0, [0.1, -HIP_DROP, 0.0]),
	("calf_l", 10, [0.0, -THIGH, 0.0]),
	("foot_l", 11, [0.0, -CALF, 0.0]),
	("ball_l", 12, [0.0, 0.01 - ANKLE, 0.13]),
	("thigh_r", 0, [-0.1, -HIP_DROP, 0.0]),
	("calf_r", 14, [0.0, -THIGH, 0.0]),
	("foot_r", 15, [0.0, -CALF, 0.0]),
	("ball_r", 16, [0.0, 0.01 - ANKLE, 0.13]),
	("upperarm_twist_01_l", 4, [0.0, -0.07, 0.0]),
	("lowerarm_twist_01_l", 5, [0.0, -0.17, 0.0]),
	("thigh_twist_01_l", 10, [0.0, -0.1, 0.0]),
	("eyelashes", 3, [0.0, 0.02, 0.0]),
	("clavicle_l", 2, [0.05, 0.2, 0.0]),
	("clavicle_r", 2, [-0.05, 0.2, 0.0]),
	("eye_l", 3, [0.03, 0.02, 0.02]),
	("eye_r", 3, [-0.03, 0.02, 0.02]),
	("thumb_01_l", 6, [0.0, -0.02, 0.035]),
	("thumb_02_l", 26, THUMB),
	("thumb_03_l", 27, THUMB),
	("index_01_l", 6, [0.0, -0.08, 0.03]),
	("index_02_l", 29, [0.0, -FINGER, 0.0]),
	("index_03_l", 30, [0.0, -FINGER, 0.0]),
	("middle_01_l", 6, [0.0, -KNUCKLES, 0.0]),
	("middle_02_l", 32, [0.0, -FINGER, 0.0]),
	("middle_03_l", 33, [0.0, -FINGER, 0.0]),
	("pinky_01_l", 6, [0.0, -0.07, -0.03]),
	("pinky_02_l", 35, [0.0, -FINGER, 0.0]),
	("pinky_03_l", 36, [0.0, -FINGER, 0.0]),
	("thumb_01_r", 9, [0.0, -0.02, 0.035]),
	("thumb_02_r", 38, [-THUMB[0], THUMB[1], THUMB[2]]),
	("thumb_03_r", 39, [-THUMB[0], THUMB[1], THUMB[2]]),
	("index_01_r", 9, [0.0, -0.08, 0.03]),
	("index_02_r", 41, [0.0, -FINGER, 0.0]),
	("index_03_r", 42, [0.0, -FINGER, 0.0]),
	("middle_01_r", 9, [0.0, -KNUCKLES, 0.0]),
	("middle_02_r", 44, [0.0, -FINGER, 0.0]),
	("middle_03_r", 45, [0.0, -FINGER, 0.0]),
	("pinky_01_r", 9, [0.0, -0.07, -0.03]),
	("pinky_02_r", 47, [0.0, -FINGER, 0.0]),
	("pinky_03_r", 48, [0.0, -FINGER, 0.0]),
	("wrap", 0, [0.0, -0.3, 0.0]),
	("pocket", 0, [0.15, 0.1, 0.0]),
];

/// How the last of them is turned while the figure is upright, unlike all the
/// others.
const POCKET_TURN: f32 = 2.0;

/// The shapes of the face, on the head and on the eyelashes.
const SHAPES: [&str; 10] = [
	"eyeBlinkLeft",
	"eyeBlinkRight",
	"mouthSmileLeft",
	"jawOpen",
	"mouthFunnel",
	"eyeWideLeft",
	"eyeLookUpLeft",
	"eyeLookUpRight",
	"eyeLookDownLeft",
	"eyeLookDownRight",
];

/// The shape of the cloth around the hips, which opens for the knees.
pub const WRAP: &str = "wrap_open";
/// How far it is open in `sit`.
pub const OPEN: f32 = 0.6;

/// The least and the greatest corner of the box a bone wears.
type Shape = [[f32; 3]; 2];

const JOINT: Shape = [[-0.03; 3], [0.03; 3]];
/// From the back of the heel to the ball, with the sole on the ground.
const FOOT: Shape = [[-0.04, -ANKLE, -0.06], [0.04, -0.02, 0.13]];
const TOES: Shape = [[-0.04, -0.01, -0.02], [0.04, 0.02, 0.06]];
const HAND: Shape = [[-PALM, -KNUCKLES, -0.04], [PALM, 0.0, 0.04]];
const DIGIT: Shape = [[-PAD, -FINGER, -PAD], [PAD, 0.0, PAD]];
const SHAPED_BONES: [Shape; 7] = [JOINT, FOOT, TOES, HAND, DIGIT, DIGIT, DIGIT];
/// Which of them the thumbs are, the left one first. They lie along their bones.
const THUMBS: [usize; 2] = [5, 6];

/// The mesh a bone wears: its index in [`SHAPED_BONES`], and after those the one
/// with a face and the cloth.
fn mesh(bone: &str) -> usize {
	match bone.trim_end_matches(['l', 'r']) {
		"foot_" => 1,
		"ball_" => 2,
		"hand_" => 3,
		"head" | "eyelashes" => SHAPED_BONES.len(),
		"wrap" => SHAPED_BONES.len() + 1,
		"thumb_01_" | "thumb_02_" | "thumb_03_" => THUMBS[usize::from(bone.ends_with('r'))],
		finger if is_in_finger(finger) => 4,
		_ => 0,
	}
}

/// The corners of the box this bone of an adult wears, in the bone's space.
pub fn corners(bone: &str) -> [Vec3; 8] {
	corners_of(mesh(bone))
}

fn corners_of(mesh: usize) -> [Vec3; 8] {
	let shape = SHAPED_BONES[mesh];
	let side = THUMBS.iter().position(|thumb| *thumb == mesh);
	let lies = side.map_or(Mat3::IDENTITY, |side| thumb_lies(side == 1));
	std::array::from_fn(|corner| {
		lies * Vec3::from_array(std::array::from_fn(|axis| shape[corner >> axis & 1][axis]))
	})
}

/// How a thumb lies in its bone: `-Y` goes along it, and `-Z` is the side of its
/// pads, which faces the fingers.
pub fn thumb_lies(is_right: bool) -> Mat3 {
	let mirror = Vec3::new(1.0 - 2.0 * f32::from(is_right), 1.0, 1.0);
	let along = (Vec3::from_array(THUMB) * mirror).normalize();
	let back = Vec3::Z.reject_from_normalized(along).normalize();
	Mat3::from_cols(back.cross(along), -along, back)
}

pub fn is_in_finger(bone: &str) -> bool {
	bone.contains("_0") && !bone.starts_with("spine") && !bone.contains("twist")
}

/// Whether a clip has anything to say about a bone. Those that lie over others
/// have not about most.
pub fn turns(clip: &str, bone: &str) -> bool {
	match clip {
		ONLY_FACE => false,
		CARRY => bone.ends_with("_r") && (is_in_finger(bone) || is_in_arm(bone)),
		GRIP => is_in_finger(bone),
		PALM_UP | PALM_DOWN => bone == "hand_r",
		_ => true,
	}
}

fn is_in_arm(bone: &str) -> bool {
	["upperarm_", "lowerarm_", "hand_"]
		.iter()
		.any(|part| bone.starts_with(part) && !bone.contains("twist"))
}

/// One moment of a clip: where the hips are, each bone's turn, the face of the
/// head, and how far the cloth is open. The lashes are left out, as in a file that
/// forgot them.
struct Stance {
	hips: Vec3,
	turns: [Quat; BONES.len()],
	face: [f32; SHAPES.len()],
	open: f32,
}

impl Stance {
	fn upright() -> Self {
		let mut stance = Self {
			hips: Vec3::new(0.0, HIPS, 0.0),
			turns: [Quat::IDENTITY; BONES.len()],
			face: [0.0; SHAPES.len()],
			open: 0.0,
		};
		stance.turn("pocket", Quat::from_rotation_y(POCKET_TURN));
		stance
	}

	fn turn(&mut self, bone: &str, turn: Quat) {
		let index = BONES.iter().position(|(name, ..)| *name == bone);
		self.turns[index.expect("the figure has the bone")] = turn;
	}

	/// Bends every joint of the fingers on one side.
	fn close(&mut self, side: &str, angle: f32) {
		let bones = BONES.iter().map(|(name, ..)| *name);

		for bone in bones.filter(|bone| is_in_finger(bone) && bone.ends_with(side)) {
			self.turn(bone, Quat::from_rotation_z(angle));
		}
	}

	/// The same with the heel up by `pitch` radians, over a ball that stays
	/// down. The toes do not bend, as in a clip nobody has cleaned.
	fn leg_on_its_ball(&mut self, side: &str, ahead: f32, below: f32, pitch: f32) {
		let joint = Vec3::from_array(BONES[13].2);
		let up = joint - Quat::from_rotation_x(pitch) * joint;
		self.leg(side, ahead + up.z, below - up.y);
		let foot = format!("foot_{side}");
		let index = BONES.iter().position(|(name, ..)| *name == foot);
		let turn = self.turns[index.expect("the figure has feet")];
		self.turn(&foot, turn * Quat::from_rotation_x(pitch));
	}

	/// Bends a leg so that its ankle is `ahead` of the hip joint and `below`
	/// it, with the foot flat.
	fn leg(&mut self, side: &str, ahead: f32, below: f32) {
		let reach = ahead.hypot(below);
		assert!(reach < THIGH + CALF, "the leg is too short for the step");
		let knee = PI - law_of_cosines(THIGH, CALF, reach);
		let hip = law_of_cosines(THIGH, reach, CALF);
		let thigh = -ahead.atan2(below) - hip;
		self.turn(&format!("thigh_{side}"), Quat::from_rotation_x(thigh));
		self.turn(&format!("calf_{side}"), Quat::from_rotation_x(knee));
		self.turn(
			&format!("foot_{side}"),
			Quat::from_rotation_x(-thigh - knee),
		);
	}
}

/// The angle between sides `a` and `b` of a triangle, across from `c`.
fn law_of_cosines(a: f32, b: f32, c: f32) -> f32 {
	((a * a + b * b - c * c) / (2.0 * a * b))
		.clamp(-1.0, 1.0)
		.acos()
}

fn walk(time: f32) -> Stance {
	let mut stance = Stance::upright();
	let phase = time / WALK_CYCLE;
	stance.hips = Vec3::new(
		0.0,
		0.8 + 0.01 * (phase * 2.0 * TAU).cos(),
		WALK_SPEED * time,
	);

	let half = WALK_SPEED * WALK_CYCLE * STANCE / 2.0;

	for (side, start) in [("l", 0.0), ("r", 0.5)] {
		let phase = (phase - start).rem_euclid(1.0);
		let (ahead, lift) = if phase < STANCE {
			(half - phase * WALK_SPEED * WALK_CYCLE, 0.0)
		} else {
			let swing = (phase - STANCE) / (1.0 - STANCE);
			let eased = swing * swing * (3.0 - 2.0 * swing);
			(half * (2.0 * eased - 1.0), 0.1 * (swing * PI).sin())
		};

		stance.leg(side, ahead, stance.hips.y - HIP_DROP - ANKLE - lift);
	}

	let swing = 0.5 * (phase * TAU).cos();
	stance.turn("upperarm_l", Quat::from_rotation_x(swing));
	stance.turn("upperarm_r", Quat::from_rotation_x(-swing));
	stance.turn("spine_01", Quat::from_rotation_y(0.1 * (phase * TAU).cos()));
	stance
}

/// The walk again, with feet that slide and heels that come up.
fn amble(time: f32) -> Stance {
	let mut stance = walk(time);
	let phase = time / WALK_CYCLE;
	let half = WALK_SPEED * WALK_CYCLE * STANCE / 2.0;

	for (side, start) in [("l", 0.0), ("r", 0.5)] {
		let phase = (phase - start).rem_euclid(1.0);
		let below = stance.hips.y - HIP_DROP - ANKLE;

		if phase < STANCE {
			let slid = DRIFT * phase / STANCE;
			let late = ((phase - HEEL_STANCE) / (STANCE - HEEL_STANCE)).max(0.0);
			let ahead = half - phase * WALK_SPEED * WALK_CYCLE + slid;
			stance.leg_on_its_ball(side, ahead, below, HEEL_UP * late);
		} else {
			let swing = (phase - STANCE) / (1.0 - STANCE);
			let eased = swing * swing * (3.0 - 2.0 * swing);

			let ahead = half * (2.0 * eased - 1.0) + DRIFT * (1.0 - eased);
			let lift = 0.1 * (swing * PI).sin();
			let pitch = HEEL_UP * (1.0 - swing).powi(3);
			stance.leg_on_its_ball(side, ahead, below - lift, pitch);
		}
	}

	stance
}

/// Stands with the left arm rolled, and the left hand against it.
fn roll(_: f32) -> Stance {
	let mut stance = stand(0.0);
	stance.turn("upperarm_l", Quat::from_rotation_y(ROLLED));
	stance.turn("hand_l", Quat::from_rotation_y(ROLLED));
	stance
}

/// Stands, and opens the mouth once, with the lids down over eyes that look
/// ahead.
fn talk(time: f32) -> Stance {
	let mut stance = stand(0.0);
	stance.face[8..].fill(0.9);
	stance.face[3] = TALK * (time * PI).sin();
	stance
}

fn stand(time: f32) -> Stance {
	let mut stance = Stance::upright();
	let breath = (time / 2.0 * TAU).sin();
	stance.hips.y = HIPS - 0.03;

	for side in ["l", "r"] {
		stance.leg(side, 0.0, stance.hips.y - HIP_DROP - ANKLE);
	}

	stance.turn("spine_02", Quat::from_rotation_x(0.02 * breath));
	stance.turn("upperarm_l", Quat::from_rotation_z(0.1 + 0.02 * breath));
	stance.turn("upperarm_r", Quat::from_rotation_z(-0.1 - 0.02 * breath));
	stance
}

/// Sits on something as high as the knees.
fn sit(_: f32) -> Stance {
	let mut stance = Stance::upright();
	stance.hips.y = CALF + ANKLE + HIP_DROP + 0.02;
	stance.open = OPEN;

	for side in ["l", "r"] {
		stance.leg(side, THIGH, stance.hips.y - HIP_DROP - ANKLE);
	}

	stance
}

/// Sits a little askew, bent over something in the lap.
fn bent(_: f32) -> Stance {
	let mut stance = sit(0.0);
	let askew = Quat::from_rotation_y(0.15) * Quat::from_rotation_x(-0.1);
	stance.hips += Vec3::new(0.05, 0.0, -0.1);
	stance.turn("pelvis", askew);
	stance.turn("spine_02", Quat::from_rotation_x(0.3));
	stance.turn("head", Quat::from_rotation_x(BENT - 0.2));
	stance.turn("lowerarm_l", Quat::from_rotation_y(0.5));
	stance.turn("hand_l", Quat::from_rotation_y(0.7));
	stance.turn("lowerarm_twist_01_l", Quat::from_rotation_y(0.2));
	stance
}

/// Sits as at rest in [`sitting`], and turned to the left on the seat.
fn swivel(_: f32) -> Stance {
	let mut stance = bent(0.0);
	stance.turn("pelvis", Quat::from_rotation_y(0.6));
	stance
}

/// Dances on the spot, and moves all of the body.
fn dance(time: f32) -> Stance {
	let mut stance = stand(0.0);
	let beat = (time * TAU).sin();
	stance.hips.x = 0.1 * beat;
	stance.turn("lowerarm_l", Quat::from_rotation_z(0.06));

	for bone in ["pelvis", "spine_01", "spine_02", "head"] {
		stance.turn(bone, Quat::from_rotation_y(0.2 * beat));
	}

	for eye in ["eye_l", "eye_r"] {
		stance.turn(eye, Quat::from_rotation_y(0.3 * beat));
	}

	stance
}

fn wave(time: f32) -> Stance {
	let mut stance = stand(0.0);
	let raised = (time / 0.4).min(1.0);
	stance.turn("upperarm_r", Quat::from_rotation_z(-2.8 * raised));
	stance.turn(
		"lowerarm_r",
		Quat::from_rotation_z(0.4 * raised * (time * TAU * 2.0).sin()),
	);
	stance
}

/// Bends down until the right hand is just over the ground, after
/// [`TAKES_AFTER`], and comes up again.
fn pick_up(time: f32) -> Stance {
	let mut stance = stand(0.0);
	let down = (time / TAKES_AFTER * PI).cos().mul_add(-0.5, 0.5);
	stance.hips.y -= 0.43 * down;

	for side in ["l", "r"] {
		stance.leg(side, 0.0, stance.hips.y - HIP_DROP - ANKLE);
	}

	stance.turn("spine_01", Quat::from_rotation_x(1.4 * down));
	stance.turn("upperarm_r", Quat::from_rotation_x(-1.5 * down));
	stance.turn("lowerarm_r", Quat::from_rotation_x(-0.3 * down));
	stance
}

/// Swings the right arm from behind to high up in front, the fastest after
/// [`THROWS_AFTER`].
fn throw(time: f32) -> Stance {
	let mut stance = stand(0.0);
	let swing = ((time - THROWS_AFTER) * 12.0).tanh().mul_add(0.5, 0.5);
	stance.turn("upperarm_r", Quat::from_rotation_x(0.8 - 2.8 * swing));
	stance.turn("lowerarm_r", Quat::from_rotation_x(-0.8 * (1.0 - swing)));
	stance
}

/// Holds the right forearm level, and sways with the steps. The fingers close a
/// little.
fn carry(time: f32) -> Stance {
	let mut stance = Stance::upright();
	let sway = 0.1 * (time * TAU).cos();
	stance.turn("upperarm_r", Quat::from_rotation_x(sway - 0.3));
	stance.turn("lowerarm_r", Quat::from_rotation_x(-1.4));
	stance.turn("hand_r", Quat::from_rotation_z(0.3));
	stance.close("_r", 0.4);
	stance
}

/// Closes the fingers of both hands.
fn grip(_: f32) -> Stance {
	let mut stance = Stance::upright();
	stance.close("_l", -1.0);
	stance.close("_r", 1.0);
	stance
}

/// Turns the right hand over, more than half of the way round between the two.
fn palm_up(_: f32) -> Stance {
	let mut stance = Stance::upright();
	stance.turn("hand_r", Quat::from_rotation_y(TURNED_OVER));
	stance
}

fn palm_down(_: f32) -> Stance {
	let mut stance = Stance::upright();
	stance.turn("hand_r", Quat::from_rotation_y(-TURNED_OVER));
	stance
}

fn turn(time: f32) -> Stance {
	let mut stance = stand(0.0);
	let share = (time / 0.8).min(1.0);
	stance.turn(
		"pelvis",
		Quat::from_rotation_y(FRAC_PI_2 * share * share * (3.0 - 2.0 * share)),
	);
	stance
}

/// A clip's name, its length in seconds, and how it stands at any of them.
type Clip = (&'static str, f32, fn(f32) -> Stance);

const CLIPS: [Clip; 9] = [
	("stand", 2.0, stand),
	("walk", CYCLES as f32 * WALK_CYCLE, walk),
	("amble", CYCLES as f32 * WALK_CYCLE, amble),
	("wave", 1.0, wave),
	("turn", 1.0, turn),
	("roll", 1.0, roll),
	("talk", 1.0, talk),
	("sit", 1.0, sit),
	("dance", 1.0, dance),
];

/// How far the root of [`sitting`] is from where it was made, in metres.
const ROOT_MOVED: Vec3 = Vec3::new(0.3, 0.2, 0.0);
/// The clip of [`sitting`] that moves none of the bones.
const ONLY_FACE: &str = "carve";
/// The clips of [`layered`] that move only one arm, and only fingers.
pub const CARRY: &str = "carry";
pub const GRIP: &str = "grip";
/// Those that turn only the right hand, as far to one side as to the other.
pub const PALM_UP: &str = "palm_up";
pub const PALM_DOWN: &str = "palm_down";
const TURNED_OVER: f32 = 1.9;

/// A figure `size` times as large as an adult, with the clips `stand` (2 s),
/// `walk` and `amble` (3 cycles), `wave` (1 s), `turn` (90° left in 0.8 s,
/// 1 s), `roll`, `talk`, `sit`, and `dance` (1 s).
pub fn figure(size: f32) -> Arc<Asset> {
	let file = glb(size, &CLIPS);
	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// The same with a right hand that works: it has two more clips, `pick_up` (2 s)
/// and `throw` (1 s).
pub fn working(size: f32) -> Arc<Asset> {
	let own: [Clip; 2] = [
		("pick_up", 2.0 * TAKES_AFTER, pick_up),
		("throw", 1.0, throw),
	];
	let file = glb(size, &[&CLIPS[..], &own].concat());
	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// The same with clips of 1 s that lie over others: `carry` turns the bones of
/// the right arm and its fingers, `grip` the fingers of both hands, and `palm_up`
/// and `palm_down` the right hand.
pub fn layered() -> Arc<Asset> {
	let own: [Clip; 4] = [
		(CARRY, 1.0, carry),
		(GRIP, 1.0, grip),
		(PALM_UP, 1.0, palm_up),
		(PALM_DOWN, 1.0, palm_down),
	];
	let file = glb(1.0, &[&CLIPS[..], &own].concat());
	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// The same as [`labelled`], in a file that was saved while the figure sat bent
/// over its lap, away from where it was made. It has two more clips of 1 s:
/// `carve` moves nothing but the face, and `swivel` turns on the seat.
pub fn sitting() -> Arc<Asset> {
	let own: [Clip; 2] = [(ONLY_FACE, 1.0, talk), ("swivel", 1.0, swivel)];
	let clips = [&CLIPS[..], &own].concat();
	with_labels(glb_saved(1.0, &clips, Some(&bent(0.0))), all_contacts())
}

/// The same with a face that cannot blink.
pub fn without_eyelids() -> Arc<Asset> {
	renamed(b"eyeBlink", b"eyeOther")
}

/// The same with a mouth that cannot open.
pub fn without_a_jaw() -> Arc<Asset> {
	renamed(b"jawOpen", b"jawLeft")
}

/// The same with another name for a shape, which has to be as long.
fn renamed<const N: usize>(from: &[u8; N], to: &[u8; N]) -> Arc<Asset> {
	let mut file = glb(1.0, &CLIPS);

	while let Some(at) = file.windows(N).position(|name| name == from) {
		file[at..at + N].copy_from_slice(to);
	}

	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// The same with `_L` and `_R` at the end of the names of its shapes.
pub fn with_short_sides() -> Arc<Asset> {
	let mut file = glb(1.0, &CLIPS);

	// The JSON has to stay as long as it is.
	for (long, short) in [("Left\"", "_L\"  "), ("Right\"", "_R\"   ")] {
		let is_long = |name: &[u8]| name == long.as_bytes();

		while let Some(at) = file.windows(long.len()).position(is_long) {
			file[at..at + long.len()].copy_from_slice(short.as_bytes());
		}
	}

	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// A bone of a [`level`]. The hips hang from `root`.
#[derive(Clone, Debug)]
pub struct LevelBone {
	pub name: &'static str,
	pub parent: Option<&'static str>,
	pub place: Vec3,
	pub turn: Quat,
	pub scale: f32,
}

/// The adult figure as another file: it has no clips, its bones are in the
/// opposite order, and it has these shapes of the face and the cloth. `change`
/// says how else its bones differ.
pub fn level(shapes: [&[&str]; 2], change: impl FnOnce(&mut Vec<LevelBone>)) -> Arc<Asset> {
	let upright = Quat::from_rotation_x(-FRAC_PI_2);
	let mut bones = vec![LevelBone {
		name: "root",
		parent: None,
		place: Vec3::ZERO,
		turn: upright,
		scale: 1.0,
	}];

	for (index, (name, parent, place)) in BONES.iter().enumerate() {
		let place = Vec3::from_array(*place);
		let is_hips = index == 0;
		bones.push(LevelBone {
			name,
			parent: Some(if is_hips { "root" } else { BONES[*parent].0 }),
			place: if is_hips {
				upright.conjugate() * place
			} else {
				place
			},
			turn: if is_hips {
				upright.conjugate()
			} else {
				Stance::upright().turns[index]
			},
			scale: 1.0,
		});
	}

	bones.reverse();
	change(&mut bones);

	let at = |name: &str| bones.iter().position(|bone| bone.name == name);
	let nodes: Vec<String> = bones
		.iter()
		.map(|bone| {
			let children: Vec<usize> = (0..bones.len())
				.filter(|child| bones[*child].parent == Some(bone.name))
				.collect();
			let children = match &children[..] {
				[] => String::new(),
				children => format!(r#","children":{children:?}"#),
			};
			let mesh = match bone.name {
				"root" => String::new(),
				name => format!(r#","mesh":{}"#, mesh(name)),
			};
			format!(
				r#"{{"name":"{}","translation":{:?},"rotation":{:?},"scale":{:?}{mesh}{children}}}"#,
				bone.name,
				bone.place.to_array(),
				bone.turn.to_array(),
				[bone.scale; 3]
			)
		})
		.collect();
	let mut file = File::default();
	let (points, faces) = file.boxes(1.0);
	let meshes = file.meshes((&points, faces), 1.0, shapes);
	let file = file.finish(&format!(
		r#""asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{}],
"meshes":[{}]"#,
		at("root").expect("a level has a root"),
		nodes.join(","),
		meshes.join(",")
	));

	Arc::new(Asset::from_slice(&file).expect("the level is a valid model"))
}

/// The same with labels that say when its feet stand, in every clip but
/// `turn`.
pub fn labelled(size: f32) -> Arc<Asset> {
	with_labels(glb(size, &CLIPS), all_contacts())
}

fn all_contacts() -> [(&'static str, Vec<ClipLabel>); 4] {
	[
		("walk", contacts(STANCE)),
		("amble", contacts(HEEL_STANCE)),
		("stand", standing(0.0)),
		("wave", standing(0.0)),
	]
}

/// A figure whose heels come down so many seconds after the balls of its feet
/// when it stands.
pub fn on_its_toes(seconds: f32) -> Arc<Asset> {
	with_labels(glb(1.0, &CLIPS), [("stand", standing(seconds))])
}

fn with_labels<const N: usize>(
	mut file: Vec<u8>,
	clips: [(&str, Vec<ClipLabel>); N],
) -> Arc<Asset> {
	for (clip, labels) in clips {
		file = Asset::label_clip(&file, clip, &labels).expect("the figure has the clip");
	}

	Arc::new(Asset::from_slice(&file).expect("the figure is a valid model"))
}

/// When the feet of a walk stand. Their heels do for a share of the cycle.
pub fn contacts(heels: f32) -> Vec<ClipLabel> {
	let mut labels = Vec::new();

	for (side, first) in [("l", 0.0), ("r", -0.5)] {
		for cycle in 0..=CYCLES {
			let start = first + f32::from(cycle);

			for (part, share) in [("heel", heels), ("ball", STANCE)] {
				labels.push(ClipLabel {
					name: format!("{part}_{side}"),
					start: (start * WALK_CYCLE).max(0.0),
					end: ((start + share) * WALK_CYCLE).min(f32::from(CYCLES) * WALK_CYCLE),
				});
			}
		}
	}

	labels.retain(|label| label.end > label.start);
	labels
}

/// Both feet on the ground, their heels from `heels` seconds on.
fn standing(heels: f32) -> Vec<ClipLabel> {
	[
		("heel_l", heels),
		("ball_l", 0.0),
		("heel_r", heels),
		("ball_r", 0.0),
	]
	.map(|(name, start)| ClipLabel {
		name: name.to_owned(),
		start,
		end: 2.0,
	})
	.into()
}

fn glb(size: f32, clips: &[Clip]) -> Vec<u8> {
	glb_saved(size, clips, None)
}

/// The figure at rest as it was `saved`, with a skin that was put on it while it
/// was upright. Without that it rests upright, and has no skin.
fn glb_saved(size: f32, clips: &[Clip], saved: Option<&Stance>) -> Vec<u8> {
	let mut file = File::default();
	let upright = Quat::from_rotation_x(-FRAC_PI_2);
	let root = saved.map_or(Vec3::ZERO, |_| ROOT_MOVED * size);
	let (points, faces) = file.boxes(size);

	let mut nodes = vec![format!(
		r#"{{"name":"root","children":[1],"translation":{:?},"rotation":{:?}}}"#,
		root.to_array(),
		upright.to_array()
	)];

	for (index, (name, _, place)) in BONES.iter().enumerate() {
		let children: Vec<usize> = (1..BONES.len())
			.filter(|child| BONES[*child].1 == index)
			.map(|child| child + 1)
			.collect();
		let mut place = Vec3::from_array(*place) * size;
		let mut turn = saved.unwrap_or(&Stance::upright()).turns[index];

		if index == 0 {
			place = saved.map_or(place, |saved| saved.hips * size);
			place = upright.conjugate() * (place - root);
			turn = upright.conjugate() * turn;
		}

		let children = if children.is_empty() {
			String::new()
		} else {
			format!(r#","children":{children:?}"#)
		};

		nodes.push(format!(
			r#"{{"name":"{name}","mesh":{},"translation":{:?},"rotation":{:?}{children}}}"#,
			mesh(name),
			place.to_array(),
			turn.to_array()
		));
	}

	let animations: Vec<String> = clips
		.iter()
		.map(|(name, seconds, stance)| {
			let frames = (seconds * RATE).round() as usize + 1;
			let times: Vec<f32> = (0..frames).map(|frame| frame as f32 / RATE).collect();
			let stances: Vec<Stance> = times.iter().map(|time| stance(*time)).collect();
			let times = file.floats(&times, 1);
			let hips: Vec<f32> = stances
				.iter()
				.flat_map(|stance| (upright.conjugate() * (stance.hips * size - root)).to_array())
				.collect();
			let turned = (0..BONES.len()).filter(|bone| turns(name, BONES[*bone].0));
			let turned: Vec<usize> = turned.collect();
			let mut outputs = Vec::new();

			if turned.first() == Some(&0) {
				outputs.push((1, "translation", file.floats(&hips, 3)));
			}

			for bone in turned {
				let turns: Vec<f32> = stances
					.iter()
					.flat_map(|stance| {
						let turn = stance.turns[bone];
						let turn = if bone == 0 {
							upright.conjugate() * turn
						} else {
							turn
						};

						turn.to_array()
					})
					.collect();
				outputs.push((bone + 1, "rotation", file.floats(&turns, 4)));
			}

			if stances
				.iter()
				.any(|stance| stance.face != [0.0; SHAPES.len()])
			{
				let face: Vec<f32> = stances.iter().flat_map(|stance| stance.face).collect();
				outputs.push((4, "weights", file.floats(&face, 1)));
			}

			if stances.iter().any(|stance| stance.open != 0.0) {
				let open: Vec<f32> = stances.iter().map(|stance| stance.open).collect();
				let wrap = BONES.iter().position(|(name, ..)| *name == "wrap");
				let node = wrap.map_or(0, |wrap| wrap + 1);
				outputs.push((node, "weights", file.floats(&open, 1)));
			}

			let channels: Vec<String> = outputs
				.iter()
				.enumerate()
				.map(|(sampler, (node, path, _))| {
					format!(r#"{{"sampler":{sampler},"target":{{"node":{node},"path":"{path}"}}}}"#)
				})
				.collect();
			let samplers: Vec<String> = outputs
				.iter()
				.map(|(.., output)| format!(r#"{{"input":{times},"output":{output}}}"#))
				.collect();
			format!(
				r#"{{"name":"{name}","channels":[{}],"samplers":[{}]}}"#,
				channels.join(","),
				samplers.join(",")
			)
		})
		.collect();

	let mut meshes = file.meshes((&points, faces), size, [&SHAPES, &[WRAP]]);
	let (mut roots, mut skins) = (vec![0], String::new());

	if saved.is_some() {
		let (mesh, skin) = file.skin(points[0], faces, size);
		roots.push(nodes.len());
		nodes.push(format!(
			r#"{{"name":"skin","mesh":{},"skin":0}}"#,
			meshes.len()
		));
		meshes.push(mesh);
		skins = format!(r#""skins":[{skin}],"#);
	}

	file.finish(&format!(
		r#""asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":{roots:?}}}],"nodes":[{}],
{skins}"meshes":[{}],
"animations":[{}]"#,
		nodes.join(","),
		meshes.join(","),
		animations.join(",")
	))
}

/// The binary half of a `.glb`, and the JSON that says what is in it.
#[derive(Default)]
struct File {
	bytes: Vec<u8>,
	views: Vec<String>,
	accessors: Vec<String>,
}

impl File {
	/// The corners of the box each mesh is, and the faces of them all.
	fn boxes(&mut self, size: f32) -> ([usize; SHAPED_BONES.len()], usize) {
		let points = std::array::from_fn(|mesh| {
			let points = corners_of(mesh).map(|corner| (corner * size).to_array());
			self.floats(points.as_flattened(), 3)
		});
		let faces = self.indices(&[
			0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4,
			6, 1, 3, 5, 3, 7, 5,
		]);

		(points, faces)
	}

	/// The meshes of [`Self::boxes`], and after those the one with the first of
	/// these shapes and the one with the others. See [`mesh`].
	fn meshes(
		&mut self,
		(points, faces): (&[usize; SHAPED_BONES.len()], usize),
		size: f32,
		shapes: [&[&str]; 2],
	) -> Vec<String> {
		let plain =
			|points: usize| format!(r#"{{"attributes":{{"POSITION":{points}}},"indices":{faces}"#);
		let mut meshes: Vec<String> = points
			.iter()
			.map(|points| format!(r#"{{"primitives":[{}}}]}}"#, plain(*points)))
			.collect();
		let moved = self.floats(&[SHAPED * size, 0.0, 0.0].repeat(8), 3);

		for names in shapes {
			if names.is_empty() {
				meshes.push(meshes[0].clone());
				continue;
			}

			let targets = vec![format!(r#"{{"POSITION":{moved}}}"#); names.len()].join(",");
			meshes.push(format!(
				r#"{{"primitives":[{},"targets":[{targets}]}}],
"weights":{:?},"extras":{{"targetNames":{names:?}}}}}"#,
				plain(points[0]),
				vec![0; names.len()]
			));
		}

		meshes
	}

	/// A mesh of these `points` that hangs from the hips, and a skin that was put
	/// on all the bones while the figure was upright.
	fn skin(&mut self, points: usize, faces: usize, size: f32) -> (String, String) {
		let places = (0..BONES.len()).map(|bone| {
			let up = |bone: &usize| (*bone > 0).then(|| BONES[*bone].1);
			let chain = std::iter::successors(Some(bone), up);
			chain
				.map(|bone| Vec3::from_array(BONES[bone].2))
				.sum::<Vec3>()
				* size
		});
		let root = Mat4::from_rotation_x(FRAC_PI_2);
		let bones = places.map(|place| Mat4::from_translation(-place));
		let binds: Vec<f32> = [root]
			.into_iter()
			.chain(bones)
			.flat_map(|bind| bind.to_cols_array())
			.collect();
		let binds = self.floats(&binds, 16);
		let joints: Vec<usize> = (0..=BONES.len()).collect();
		let influences = self.accessor(
			&[1, 0, 0, 0].repeat(8),
			r#""componentType":5121,"count":8,"type":"VEC4""#,
		);
		let weights = self.floats(&[1.0, 0.0, 0.0, 0.0].repeat(8), 4);

		(
			format!(
				r#"{{"primitives":[{{"attributes":{{"POSITION":{points},"JOINTS_0":{influences},"WEIGHTS_0":{weights}}},"indices":{faces}}}]}}"#
			),
			format!(r#"{{"joints":{joints:?},"inverseBindMatrices":{binds}}}"#),
		)
	}

	fn floats(&mut self, values: &[f32], width: usize) -> usize {
		let kind = match width {
			1 => "SCALAR",
			3 => "VEC3",
			4 => "VEC4",
			_ => "MAT4",
		};
		let column = |axis: usize| values.iter().skip(axis).step_by(width).copied();
		let least: Vec<f32> = (0..width)
			.map(|axis| column(axis).fold(f32::INFINITY, f32::min))
			.collect();
		let most: Vec<f32> = (0..width)
			.map(|axis| column(axis).fold(f32::NEG_INFINITY, f32::max))
			.collect();
		let bytes: Vec<u8> = values
			.iter()
			.flat_map(|value| value.to_le_bytes())
			.collect();
		self.accessor(
			&bytes,
			&format!(
				r#""componentType":5126,"count":{},"type":"{kind}","min":{least:?},"max":{most:?}"#,
				values.len() / width
			),
		)
	}

	fn indices(&mut self, values: &[u16]) -> usize {
		let bytes: Vec<u8> = values
			.iter()
			.flat_map(|value| value.to_le_bytes())
			.collect();
		self.accessor(
			&bytes,
			&format!(
				r#""componentType":5123,"count":{},"type":"SCALAR""#,
				values.len()
			),
		)
	}

	fn accessor(&mut self, bytes: &[u8], what: &str) -> usize {
		self.views.push(format!(
			r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
			self.bytes.len(),
			bytes.len()
		));
		self.bytes.extend_from_slice(bytes);
		self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
		self.accessors.push(format!(
			r#"{{"bufferView":{},{what}}}"#,
			self.views.len() - 1
		));
		self.accessors.len() - 1
	}

	fn finish(self, json: &str) -> Vec<u8> {
		let mut json = format!(
			r#"{{{json},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}]}}"#,
			self.bytes.len(),
			self.views.join(","),
			self.accessors.join(",")
		)
		.into_bytes();
		json.resize(json.len().next_multiple_of(4), b' ');
		let mut glb = b"glTF".to_vec();
		let words = |glb: &mut Vec<u8>, words: &[usize]| {
			for word in words {
				glb.extend_from_slice(&(*word as u32).to_le_bytes());
			}
		};
		words(&mut glb, &[2, 28 + json.len() + self.bytes.len()]);
		words(&mut glb, &[json.len(), 0x4E4F_534A]);
		glb.extend_from_slice(&json);

		words(&mut glb, &[self.bytes.len(), 0x004E_4942]);
		glb.extend_from_slice(&self.bytes);
		glb
	}
}
