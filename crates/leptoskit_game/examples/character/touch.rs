//! Films of hands on things: a post, a shoulder, a basket, a mango and a stone that
//! go along, and a mango that is given away.

use std::f32::consts::TAU;
use std::sync::Arc;

use glam::Quat;
use glam::Vec2;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Character;
use leptoskit_game::Entity;
use leptoskit_game::Gaze;
use leptoskit_game::Hand;
use leptoskit_game::Mesh3d;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;
use leptoskit_game::World;

use crate::give;

/// Half of how wide the post is, its height, and where it stands.
const POST: Vec3 = Vec3::new(0.07, 1.7, 0.07);
pub const POST_AT: Vec3 = Vec3::new(-0.22, 0.0, 2.93);
/// Where on the post the hand goes, over the ground.
const HIGH: f32 = 1.38;

/// How high the stump is, and the basket's radius, height, and rim.
const STUMP: f32 = 0.75;
pub const STUMP_AT: Vec3 = Vec3::new(0.0, 0.0, 0.37);
/// How high the one is that small things lie on.
const HIGH_STUMP: f32 = 0.95;
const BASKET: f32 = 0.17;
const DEEP: f32 = 0.24;
/// How far under its rim the hands are around it, how wide it is there, and how
/// it is curved along fingers that point down a little.
const UNDER: f32 = 0.055;
const GIRTH: f32 = 0.16;
const CURVE: f32 = 0.25;
const RIM: f32 = 0.011;
/// Out of its left side, where he holds it, and where his fingers point there.
const OUT: Vec3 = Vec3::new(1.0, -0.2, -0.25);
const FINGERS: Vec3 = Vec3::new(0.0, -0.6, 0.8);
/// How far he lifts it, and how far it sways meanwhile: aside in metres, and
/// around in radians.
const LIFT: f32 = 0.22;
const SWAYS: f32 = 0.05;
const TURNS: Vec3 = Vec3::new(0.0, 0.15, 0.12);

/// How far over the joint of the boy's arm his skin is, in metres, and how round
/// his shoulder is.
const SKIN: f32 = 0.03;
const ROUND: f32 = 0.045;

/// Something small that he picks up from the stump: half of how large it is,
/// lying across the hand, and how he holds it.
struct Small {
	hand: Hand,
	half: Vec3,
	/// Where it lies, and where he holds it up to look at it.
	lies: Vec3,
	shown: Vec3,
	/// The side of it that his palm is on then, and where his fingers point.
	palm: Vec3,
	fingers: Vec3,
	/// When he reaches for it, and when he has seen enough, in seconds.
	from: f32,
	until: f32,
	/// How his hand closes: around its half height, and a little wider around
	/// something flat, with the palm in as much nearer.
	radius: f32,
	above: f32,
	colour: [f32; 4],
}

const SMALL: [Small; 2] = [
	// A bush mango.
	Small {
		hand: Hand::Right,
		half: Vec3::new(0.04, 0.025, 0.03),
		lies: Vec3::new(-0.14, HIGH_STUMP, 0.3),
		shown: Vec3::new(-0.12, 1.22, 0.36),
		palm: Vec3::new(-1.0, -0.4, -0.2),
		fingers: Vec3::new(0.0, 0.6, 0.8),
		from: 0.5,
		until: 5.9,
		radius: 0.025,
		above: 0.0,
		colour: [0.5, 0.32, 0.06, 1.0],
	},
	// A flat stone.
	Small {
		hand: Hand::Left,
		half: Vec3::new(0.04, 0.015, 0.03),
		lies: Vec3::new(0.14, HIGH_STUMP, 0.3),
		shown: Vec3::new(0.12, 1.22, 0.36),
		palm: Vec3::new(1.0, -0.4, -0.2),
		fingers: Vec3::new(0.0, 0.6, 0.8),
		from: 1.0,
		until: 6.1,
		radius: 0.0195,
		above: -0.0045,
		colour: [0.32, 0.3, 0.29, 1.0],
	},
];

impl Small {
	fn put(&self, world: &mut World, at: Vec3) -> Entity {
		let skin = ProceduralMaterial::new()
			.base_color(self.colour)
			.roughness(0.6);
		let round = Mesh3d::new(Arc::new(Asset::sphere(1.0, 48, 32, skin)));
		let at = Transform3d::from_translation(at + Vec3::Y * self.half.y);

		world.spawn((at.with_scale(self.half), round))
	}
}

/// Things that hands go to, and what is done with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
	Post,
	Shoulder,
	Basket,
	Carry,
	Give,
}

impl Scene {
	/// Puts the things in the world.
	pub fn build(self, world: &mut World) -> Vec<Entity> {
		let wood = ProceduralMaterial::new()
			.base_color([0.3, 0.2, 0.12, 1.0])
			.roughness(0.85);
		let mut put = |at: Vec3, model: Asset| {
			world.spawn((
				Transform3d::from_translation(at),
				Mesh3d::new(Arc::new(model)),
			))
		};

		match self {
			Self::Post => {
				let post = Asset::box_mesh((POST * Vec3::new(2.0, 1.0, 2.0)).to_array(), wood);
				vec![put(POST_AT + Vec3::Y * POST.y / 2.0, post)]
			}
			Self::Shoulder => Vec::new(),
			Self::Give => {
				let stump = Asset::cylinder(0.2, 0.18, give::STUMP, 40, wood);
				put(give::STUMP_AT + Vec3::Y * give::STUMP / 2.0, stump);
				vec![SMALL[0].put(world, give::LIES)]
			}
			Self::Carry => {
				let stump = Asset::cylinder(0.24, 0.22, HIGH_STUMP, 40, wood);
				put(STUMP_AT + Vec3::Y * HIGH_STUMP / 2.0, stump);

				SMALL
					.iter()
					.map(|small| small.put(world, small.lies))
					.collect()
			}
			Self::Basket => {
				let stump = Asset::cylinder(0.24, 0.22, STUMP, 40, wood);
				put(STUMP_AT + Vec3::Y * STUMP / 2.0, stump);
				vec![put(STUMP_AT + Vec3::Y * STUMP, basket())]
			}
		}
	}

	/// What happens after `time` seconds to these people and things. `clips` is
	/// the file with the first one's motions.
	pub fn direct(
		self,
		world: &mut World,
		clips: &Asset,
		(people, things): (&[Entity], &[Entity]),
		time: f32,
	) {
		match self {
			Self::Post => hand_on_a_post(world, people[0], time),
			Self::Shoulder => hand_on_a_shoulder(world, people, time),
			Self::Basket => lift_a_basket(world, people[0], things[0], time),
			Self::Carry => carry_away(world, people[0], things, time),
			Self::Give => {
				let passes = give::passes(clips);
				give::hand_over(world, [people[0], people[1]], things[0], (time, passes));
			}
		}
	}
}

/// He reaches for the post when it is near enough, and lets go in the end.
fn hand_on_a_post(world: &mut World, dad: Entity, time: f32) {
	let side = POST_AT + Vec3::new(0.0, HIGH, -POST.z);
	let Some(dad) = world.get_component_mut::<Character>(dad) else {
		return;
	};

	if time < 5.6 {
		dad.reach_for(Hand::Right, Touch::at(side).facing(Vec3::NEG_Z));
		dad.look_at(Gaze::at(side + Vec3::Y * 0.1));
	} else {
		dad.let_go(Hand::Right);
		dad.look_freely();
	}
}

/// The father puts a hand on his son's shoulder, and the boy looks up at him.
fn hand_on_a_shoulder(world: &mut World, people: &[Entity], time: f32) {
	let [dad, boy] = [people[0], people[1]];

	if let Some(character) = world.get_component_mut::<Character>(dad) {
		if (0.8..4.6).contains(&time) {
			let shoulder = Touch::on_bone(boy, "upperarm_r").facing(Vec3::Y);
			character.reach_for(Hand::Left, shoulder.above(SKIN - ROUND).grip(ROUND));
		} else {
			character.let_go(Hand::Left);
		}

		if time > 0.5 {
			character.look_at(boy);
		}
	}

	if let Some(character) = world.get_component_mut::<Character>(boy)
		&& time > 1.6
	{
		character.look_at(dad);
	}
}

/// Both hands take the basket by its rim. The game lifts it once they are there,
/// and puts it back.
fn lift_a_basket(world: &mut World, dad: Entity, basket: Entity, time: f32) {
	let lifted = lift(time);
	let mut are_there = true;
	let basket_at = world.get_component::<Transform3d>(basket);
	let far_rim = basket_at.map_or(STUMP_AT, |basket| {
		basket.translation + Vec3::new(0.0, DEEP, BASKET)
	});

	if let Some(character) = world.get_component_mut::<Character>(dad) {
		if (0.6..5.4).contains(&time) {
			for (hand, side) in [(Hand::Left, 1.0), (Hand::Right, -1.0)] {
				let out = (OUT * Vec3::new(side, 1.0, 1.0)).normalize();
				let side = Touch::at(basket)
					.offset(Vec3::Y * (DEEP - UNDER) - out * (CURVE - GIRTH))
					.facing(out)
					.pointing(FINGERS)
					.grip(CURVE);
				character.reach_for(hand, side);
				are_there &= character.hand(hand) == Reach::There;
			}
		} else {
			character.let_go(Hand::Left);
			character.let_go(Hand::Right);
		}

		// It is too close below him to look into, so he looks at its far side.
		character.look_at(Gaze::at(far_rim));
	}

	if let Some(place) = world.get_component_mut::<Transform3d>(basket)
		&& (are_there || lifted == 0.0)
	{
		let sway = (time * 2.6).sin() * lifted;
		let up = Vec3::Y * (STUMP + LIFT * lifted);
		place.translation = STUMP_AT + up + Vec3::X * SWAYS * sway;
		place.rotation = Quat::from_scaled_axis(TURNS * sway);
	}
}

/// He takes something in each hand, looks at it, and goes away with both.
fn carry_away(world: &mut World, dad: Entity, things: &[Entity], time: f32) {
	let place = world.get_component::<Transform3d>(dad).copied();
	let Some((dad, place)) = world.get_component_mut::<Character>(dad).zip(place) else {
		return;
	};

	for (small, thing) in SMALL.iter().zip(things) {
		let Small { hand, .. } = *small;
		let touch = Touch::at(*thing)
			.facing(Vec3::new(0.0, 0.8, -0.6))
			.pointing(Vec3::new(0.0, -0.6, 0.8))
			.above(small.above)
			.grip(small.radius);
		// Over the stump he turns away from, wherever he looks.
		let shown = Touch::at(place.translation + place.rotation * small.shown)
			.facing(place.rotation * small.palm)
			.pointing(place.rotation * small.fingers);

		if dad.held(hand).is_none() {
			if dad.hand(hand) == Reach::There {
				dad.hold(hand, touch);
				dad.look_at(*thing);
			} else if time > small.from {
				dad.reach_for(hand, touch);
				dad.look_at(*thing);
			}
		} else if time < small.until {
			dad.reach_for(hand, shown);
		} else {
			// His arm goes back to what it was doing, and takes it along.
			dad.hold(hand, touch);
			dad.look_freely();
		}
	}
}

/// How far the basket is lifted: up, held for a while, and down again.
fn lift(time: f32) -> f32 {
	let smooth = |share: f32| {
		let share = share.clamp(0.0, 1.0);
		share * share * (3.0 - 2.0 * share)
	};
	smooth((time - 1.6) / 1.0) - smooth((time - 4.2) / 0.9)
}

/// A basket that stands on its place, turned on a wheel.
fn basket() -> Asset {
	const AROUND: usize = 48;
	let wall = 0.008;
	let foot = BASKET * 0.7;
	let mut outline = vec![
		Vec2::ZERO,
		Vec2::new(foot, 0.0),
		Vec2::new(foot, 0.0),
		Vec2::new(BASKET + wall / 2.0, DEEP),
	];
	outline.extend((0..=12_u8).map(|step| {
		let angle = -0.5 + TAU * f32::from(step) / 12.0;
		Vec2::new(BASKET, DEEP) + Vec2::from_angle(angle) * RIM
	}));
	outline.extend([
		Vec2::new(BASKET - wall / 2.0, DEEP),
		Vec2::new(foot - wall, wall),
		Vec2::new(foot - wall, wall),
		Vec2::new(0.0, wall),
	]);

	let (mut places, mut faces, mut uvs, mut triangles) = (vec![], vec![], vec![], vec![]);
	let count = outline.len();

	for around in 0..=AROUND {
		let angle = around as f32 / AROUND as f32 * TAU;
		let (sine, cosine) = angle.sin_cos();

		for (index, at) in outline.iter().enumerate() {
			let (before, after) = (
				outline[index.max(1) - 1],
				outline[(index + 1).min(count - 1)],
			);
			let along = if index % 2 == 1 {
				*at - before
			} else {
				after - *at
			};
			let along = if along == Vec2::ZERO {
				after - before
			} else {
				along
			};
			let out = -along.perp();
			places.push(Vec3::new(at.x * cosine, at.y, at.x * sine));
			faces.push(Vec3::new(out.x * cosine, out.y, out.x * sine));
			uvs.push(Vec2::new(angle, index as f32));
		}
	}

	for around in 0..AROUND {
		for index in 0..count - 1 {
			let [a, b] = [around * count + index, around * count + index + 1].map(|at| at as u32);
			let next = count as u32;
			triangles.extend([a, b, a + next, b, b + next, a + next]);
		}
	}

	let straw = ProceduralMaterial::new()
		.base_color([0.55, 0.38, 0.17, 1.0])
		.roughness(0.9);
	Asset::from_mesh_data("basket", &places, &faces, &uvs, &triangles, straw)
}
