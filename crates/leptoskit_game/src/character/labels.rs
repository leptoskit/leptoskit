//! Finds when each foot is on the ground in a captured clip.
//!
//! Captured feet are never quite still and never quite at one height, so what
//! counts as standing is worked out from the clip itself, once, and stored
//! with it as labels. Nothing is guessed while a game runs.

use glam::Mat4;
use glam::Vec2;
use glam::Vec3;
use leptoskit_3d::ClipLabel;
use leptoskit_3d::PartPose;

use super::body::Body;
use crate::Error;

/// The labels of a foot's contacts: the heel and the ball of the left foot,
/// then of the right.
pub(super) const CONTACTS: [[&str; 2]; 2] = [["heel_l", "ball_l"], ["heel_r", "ball_r"]];

/// Frames a second a clip is looked at.
const RATE: f32 = 60.0;
/// Below the first of these speeds, in leg lengths a second, a part of the
/// foot that comes down is on the ground. Above the second it has left.
const SPEEDS: (f32, f32) = (0.25, 0.36);
/// The same for its height over the ground, in leg lengths.
const HEIGHTS: (f32, f32) = (0.03, 0.05);
/// The slowest frames of a part of the foot, as a share of them all, that say
/// where the ground is.
const SURE: f32 = 0.2;
/// Gaps in a contact up to this many frames long are closed.
const GAP: usize = 4;
/// As long as the foot is still within this of where it was, in legs.
const SAME_PLACE: f32 = 0.015;
/// Contacts shorter than this many frames are dropped.
const LEAST: usize = 5;

impl Body {
	/// Works out when each foot is on the ground in `clip`, for
	/// [`Asset::label_clip`](leptoskit_3d::Asset::label_clip) to store in the
	/// file.
	///
	/// The labels are `heel_l`, `ball_l`, `heel_r`, and `ball_r`. A
	/// [`Character`](super::Character) holds its feet to the ground while a
	/// motion has them, and leaves the feet of an unlabelled one alone.
	///
	/// This looks at every frame of the clip, so it belongs in a tool that
	/// prepares models, not in a game. It expects a flat floor.
	pub fn find_contacts(&self, clip: &str) -> Result<Vec<ClipLabel>, Error> {
		let legs = self
			.legs
			.ok_or_else(|| Error::Character("the model has no legs by these names".into()))?;
		let length = self
			.asset
			.clip_duration(clip)
			.ok_or_else(|| Error::Character(format!("the model has no clip named {clip:?}")))?;
		let frames = (length * RATE).round() as usize + 1;
		let mut tracks = [(); 4].map(|()| Vec::with_capacity(frames));

		for frame in 0..frames {
			let pose = self
				.asset
				.clip_pose(clip, frame as f32 / RATE)
				.unwrap_or_default();

			for (leg, tracks) in legs.iter().zip(tracks.chunks_mut(2)) {
				let foot = self.part_to_model(&pose, self.bones[leg.foot].part);
				let toes = self.part_to_model(&pose, self.bones[leg.toes].part);
				let under = |bone: Mat4, point: Vec3| {
					let (_, turn, at) = bone.to_scale_rotation_translation();
					(at + turn * point) / self.leg_length
				};
				tracks[0].push(under(foot, leg.sole.heel));
				tracks[1].push(under(toes, leg.sole.ball));
			}
		}

		let floor = Floor::under(&tracks);
		let mut labels = Vec::new();

		for (track, name) in tracks.iter().zip(CONTACTS.as_flattened()) {
			labels.extend(
				contacts(track, &floor)
					.into_iter()
					.map(|(from, to)| ClipLabel {
						name: (*name).to_owned(),
						start: from as f32 / RATE,
						end: to as f32 / RATE,
					}),
			);
		}

		labels.sort_by(|a, b| a.start.total_cmp(&b.start));

		Ok(labels)
	}

	/// The matrix from a part's space to the model's in `pose`.
	pub(super) fn part_to_model(&self, pose: &[PartPose], part: usize) -> Mat4 {
		let mut to_model = Mat4::IDENTITY;
		let mut next = Some(part);

		while let Some(part) = next {
			let Some(place) = pose.get(part) else {
				break;
			};
			to_model = place.to_matrix() * to_model;
			next = self.parents[part];
		}

		to_model
	}
}

/// The floor of a take, which its capture may have a little askew.
struct Floor {
	/// Its height at the origin, and how much it rises along `X` and `Z`.
	plane: Vec3,
}

impl Floor {
	/// Fits a floor to where the feet are slowest.
	fn under(tracks: &[Vec<Vec3>]) -> Self {
		let mut still: Vec<Vec3> = Vec::new();

		for track in tracks {
			let mut order: Vec<usize> = (0..track.len()).collect();
			order.sort_by(|a, b| speed(track, *a).total_cmp(&speed(track, *b)));
			order.truncate((track.len() as f32 * SURE).ceil() as usize);
			still.extend(order.into_iter().map(|frame| track[frame]));
		}

		let mut floor = Self::fit(&still);

		// A foot held still in the air is no floor: leave out what is off it.
		for _ in 0..3 {
			let near = |point: &Vec3| floor.over(*point).abs() < HEIGHTS.1;
			let kept: Vec<Vec3> = still.iter().copied().filter(near).collect();

			if kept.len() * 2 < still.len() {
				break;
			}

			floor = Self::fit(&kept);
		}

		floor
	}

	/// The plane with the least squares of its distances to `points`. Points
	/// that spread too little to tell a slope give a level one.
	fn fit(points: &[Vec3]) -> Self {
		let count = points.len().max(1) as f32;
		let middle = points.iter().sum::<Vec3>() / count;
		let (mut xx, mut xz, mut zz) = (0.0, 0.0, 0.0);
		let mut rise = Vec2::ZERO;

		for point in points {
			let from = *point - middle;
			xx += from.x * from.x;
			xz += from.x * from.z;
			zz += from.z * from.z;
			rise += Vec2::new(from.x, from.z) * from.y;
		}

		// As if there were a level floor of this many points a leg around.
		let level = count * 0.25;
		let (xx, zz) = (xx + level, zz + level);
		let share = 1.0 / (xx * zz - xz * xz);
		let slope = Vec2::new(zz * rise.x - xz * rise.y, xx * rise.y - xz * rise.x) * share;

		Self {
			plane: Vec3::new(
				slope.x,
				middle.y - slope.dot(Vec2::new(middle.x, middle.z)),
				slope.y,
			),
		}
	}

	/// How high `point` is over the floor.
	fn over(&self, point: Vec3) -> f32 {
		point.y - (self.plane.y + self.plane.x * point.x + self.plane.z * point.z)
	}
}

/// How fast a point on `track` moves at `frame`, in units a second.
fn speed(track: &[Vec3], frame: usize) -> f32 {
	let from = frame.saturating_sub(1);
	let to = (frame + 1).min(track.len() - 1);
	track[to].distance(track[from]) * RATE / (to - from).max(1) as f32
}

/// The first and last frame of every stretch that `track` is on the ground.
fn contacts(track: &[Vec3], floor: &Floor) -> Vec<(usize, usize)> {
	let mut found: Vec<(usize, usize)> = Vec::new();
	let mut down = false;

	for (frame, point) in track.iter().enumerate() {
		let (slow, low) = if down {
			(SPEEDS.1, HEIGHTS.1)
		} else {
			(SPEEDS.0, HEIGHTS.0)
		};

		down = speed(track, frame) < slow && floor.over(*point) < low;

		if !down {
			continue;
		}

		match found.last_mut() {
			Some((_, last))
				if frame - *last <= GAP + 1 && track[*last].distance(*point) < SAME_PLACE =>
			{
				*last = frame;
			}
			_ => found.push((frame, frame)),
		}
	}

	found.retain(|(from, to)| to - from + 1 >= LEAST);
	found
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A part of a foot that comes to a stand at frame 20, and leaves again at
	/// 50, moving `speed` a second over the floor before and after.
	fn track(speed: f32) -> Vec<Vec3> {
		let mut at = 0.0;

		(0..70)
			.map(|frame| {
				if !(20..50).contains(&frame) {
					at += speed / RATE;
				}

				Vec3::Z * at
			})
			.collect()
	}

	const LEVEL: Floor = Floor { plane: Vec3::ZERO };

	#[test]
	fn a_floor_that_was_captured_askew_is_found() {
		let rise = |x: f32, z: f32| Vec3::new(x, 0.1 + 0.05 * x - 0.03 * z, z);
		let points: Vec<Vec3> = (-20..=20)
			.flat_map(|x| (-20..=20).map(move |z| rise(x as f32 * 0.5, z as f32 * 0.25)))
			.collect();
		let floor = Floor::fit(&points);
		assert!(
			points.iter().all(|point| floor.over(*point).abs() < 0.01),
			"{}",
			floor.plane
		);

		// Points in one place say nothing about a slope.
		let spot = Floor::fit(&[rise(1.0, 0.0), rise(1.0, 0.01)]);
		assert!(spot.over(rise(1.0, 0.0)).abs() < 1.0e-3);
		assert!(
			spot.plane.x.abs() < 1.0e-3 && spot.plane.z.abs() < 1.0e-3,
			"{}",
			spot.plane
		);
	}

	#[test]
	fn a_foot_that_skims_the_floor_does_not_stand() {
		// The last frame it stands for is already as fast as half of the next.
		assert_eq!(contacts(&track(1.0), &LEVEL), [(20, 48)]);
		assert_eq!(contacts(&track(0.1), &LEVEL), [(0, 69)]);
	}

	#[test]
	fn a_short_gap_in_a_contact_is_closed_and_a_long_one_is_not() {
		// Lifted and put back in the same place for some frames.
		let lifted = |frames: usize| {
			let mut track = vec![Vec3::ZERO; 40];
			track[15..15 + frames].fill(Vec3::Y * 0.1);
			contacts(&track, &LEVEL)
		};
		// The frame before and the one after a lift are fast ones too.
		assert_eq!(lifted(GAP - 2), [(0, 39)]);
		assert_eq!(lifted(GAP + 4).len(), 2);

		let mut hop = vec![Vec3::ZERO; 40];
		hop[20..].fill(Vec3::X * 0.1);
		assert_eq!(contacts(&hop, &LEVEL).len(), 2, "it stands elsewhere");
	}
}
