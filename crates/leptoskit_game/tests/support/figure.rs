//! A person made of bones and boxes, for tests that move one.
//!
//! The clips are worked out, not captured, so that what a test measures is
//! known: through every stance of the walk the foot is still and flat on the
//! ground, exactly.

#![allow(dead_code)]

use std::f32::consts::FRAC_PI_2;
use std::f32::consts::PI;
use std::f32::consts::TAU;
use std::sync::Arc;

use glam::Quat;
use glam::Vec3;
use leptoskit_3d::Asset;

/// Metres a second the adult walks at.
pub const WALK_SPEED: f32 = 1.3;
/// Seconds of a walking cycle: two steps.
pub const WALK_CYCLE: f32 = 1.0;
/// The share of a cycle a foot is on the ground.
pub const STANCE: f32 = 0.6;

const RATE: f32 = 30.0;
const THIGH: f32 = 0.42;
const CALF: f32 = 0.42;
const ANKLE: f32 = 0.06;
const HIPS: f32 = 0.92;
const HIP_DROP: f32 = 0.02;

/// Name, parent, and place in the parent, in metres. The parents of the hips
/// are not here: the hips hang from a root that turns the model upright, as
/// files from tools that have `Z` up do.
const BONES: [(&str, usize, [f32; 3]); 18] = [
	("pelvis", 0, [0.0, HIPS, 0.0]),
	("spine_01", 0, [0.0, 0.1, 0.0]),
	("spine_02", 1, [0.0, 0.2, 0.0]),
	("head", 2, [0.0, 0.3, 0.0]),
	("upperarm_l", 2, [0.2, 0.2, 0.0]),
	("lowerarm_l", 4, [0.0, -0.28, 0.0]),
	("hand_l", 5, [0.0, -0.26, 0.0]),
	("upperarm_r", 2, [-0.2, 0.2, 0.0]),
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
];

/// One moment of a clip: where the hips are, and each bone's turn.
struct Stance {
	hips: Vec3,
	turns: [Quat; BONES.len()],
}

impl Stance {
	fn upright() -> Self {
		Self {
			hips: Vec3::new(0.0, HIPS, 0.0),
			turns: [Quat::IDENTITY; BONES.len()],
		}
	}

	fn turn(&mut self, bone: &str, turn: Quat) {
		let index = BONES.iter().position(|(name, ..)| *name == bone);
		self.turns[index.expect("the figure has the bone")] = turn;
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

/// A figure `size` times as large as an adult, with the clips `stand` (2 s),
/// `walk` (3 cycles), `wave` (1 s), and `turn` (90° left in 0.8 s, 1 s).
pub fn figure(size: f32) -> Arc<Asset> {
	let bytes = glb(
		size,
		&[
			("stand", 2.0, stand),
			("walk", 3.0 * WALK_CYCLE, walk),
			("wave", 1.0, wave),
			("turn", 1.0, turn),
		],
	);
	Arc::new(Asset::from_slice(&bytes).expect("the figure is a valid model"))
}

fn glb(size: f32, clips: &[Clip]) -> Vec<u8> {
	let mut file = File::default();
	let upright = Quat::from_rotation_x(-FRAC_PI_2);
	let corners = [-0.03_f32, 0.03];
	let points: Vec<f32> = (0..8)
		.flat_map(|corner| [corner & 1, corner >> 1 & 1, corner >> 2])
		.map(|side| corners[side] * size)
		.collect();
	let points = file.floats(&points, 3);
	let faces = file.indices(&[
		0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6,
		1, 3, 5, 3, 7, 5,
	]);

	let mut nodes = vec![format!(
		r#"{{"name":"root","children":[1],"rotation":{:?}}}"#,
		upright.to_array()
	)];

	for (index, (name, _, place)) in BONES.iter().enumerate() {
		let children: Vec<usize> = (1..BONES.len())
			.filter(|child| BONES[*child].1 == index)
			.map(|child| child + 1)
			.collect();
		let mut place = Vec3::from_array(*place) * size;
		let mut turn = Quat::IDENTITY;

		if index == 0 {
			place = upright.conjugate() * place;
			turn = upright.conjugate();
		}

		let children = if children.is_empty() {
			String::new()
		} else {
			format!(r#","children":{children:?}"#)
		};
		nodes.push(format!(
			r#"{{"name":"{name}","mesh":0,"translation":{:?},"rotation":{:?}{children}}}"#,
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
				.flat_map(|stance| (upright.conjugate() * stance.hips * size).to_array())
				.collect();
			let mut outputs = vec![(1, "translation", file.floats(&hips, 3))];

			for bone in 0..BONES.len() {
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

	file.finish(&format!(
		r#""asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{points}}},"indices":{faces}}}]}}],
"animations":[{}]"#,
		nodes.join(","),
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
	fn floats(&mut self, values: &[f32], width: usize) -> usize {
		let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][width - 1];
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
