//! What a game does with a face, lids that blink and follow the eyes, and what a
//! face never does.
//!
//! A clip's own face is part of the [pose](super::pose), like the turns of its
//! bones. This goes on top of that, after everything else in a step. Last come
//! the [caps](ShapeCap), so that nothing gets past them.

use std::borrow::Cow;

use glam::Vec2;
use leptoskit_3d::Asset;

use super::blend::Spring;
use super::blend::settle;
use super::chance::Rhythm;
use super::voice::Lips;
use super::voice::Voice;

/// How a [`Spring`] is pulled to be there in a second, but for a fiftieth.
const PULL: f32 = 6.0;
/// A shape this close to its goal, and this slow in a second, is there.
const ARRIVED: (f32, f32) = (1.0e-3, 1.0e-2);
/// How the names of the shapes on either side end. `ARKit` writes the side out,
/// and many models made for it do not.
const SIDES: [[&str; 2]; 2] = [["Left", "_L"], ["Right", "_R"]];
/// How far down, and how far up, an eye is turned in the head when the shapes
/// that go with it are at their full weight, in radians. Both are made for
/// about 0.42. Down, the lid would then be faster than the eye and cover it, so
/// that whoever looks down seems to fall asleep.
const LIDS_FOLLOW: [f32; 2] = [0.7, 0.42];
/// How wide eyes open at most.
const WIDEST: f32 = 0.5;
/// How far eyes look up when they are no longer wide.
const LOOKS_UP: f32 = 0.5;
/// How open and how round a mouth is when it leaves nothing of wide eyes.
const ROUND: f32 = 0.3;
/// Seconds the lids take down, stay shut, and take up again.
const BLINK: [f32; 3] = [0.08, 0.04, 0.2];
/// Someone blinks fifteen times a minute, as people do.
const BLINKS: Rhythm = Rhythm {
	every: 4.0,
	takes: 0.32,
	stream: 0,
};

/// A shape a model can take, on every mesh that has a part in it. Most are of
/// the face.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shape {
	pub name: String,
	/// Its place in [`Asset::morph_targets`] for each mesh.
	pub targets: Vec<usize>,
	pub rest: f32,
	/// Whether it moves the head at least as much as all the rest. What nobody
	/// can see of a face is not drawn. A shape that does more elsewhere, such as
	/// one that opens a skirt for a knee, is as large as the body, and so are the
	/// legs that would come through without it.
	pub is_on_head: bool,
}

/// A limit on one shape of a face, for what a face should not do.
///
/// It holds whoever moves the shape: a clip, the game, or both together. The
/// face gets there as softly as the shapes themselves move.
///
/// ```
/// use leptoskit_game::ShapeCap;
///
/// // A smile never shows with a frown.
/// let smile = ShapeCap::new("mouthSmileLeft", 1.0).gives_way_to(["mouthFrownLeft"], 0.5);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeCap {
	/// The shape that gives way.
	pub shape: Cow<'static, str>,
	/// The most it ever weighs.
	pub most: f32,
	/// What it gives way to: these shapes, as far as all of them show.
	pub others: Vec<Cow<'static, str>>,
	/// The weight of those at which nothing is left of it.
	pub gone_at: f32,
}

impl ShapeCap {
	/// `shape` weighs no more than `most`.
	#[must_use]
	pub fn new(shape: impl Into<Cow<'static, str>>, most: f32) -> Self {
		Self {
			shape: shape.into(),
			most,
			others: Vec::new(),
			gone_at: 1.0,
		}
	}

	/// The more of `others` shows, the less may be left of the shape, and
	/// nothing once all of them weigh `gone_at`.
	#[must_use]
	pub fn gives_way_to<T: Into<Cow<'static, str>>>(
		mut self,
		others: impl IntoIterator<Item = T>,
		gone_at: f32,
	) -> Self {
		self.others = others.into_iter().map(Into::into).collect();
		self.gone_at = gone_at;
		self
	}

	/// What keeps the eyes of a person believable. Wide eyes show white over the
	/// iris. They stay short of showing it under the iris too, which looking up
	/// does by itself, and they never come with a round open mouth. Lids that
	/// shut have to meet.
	pub(super) fn of_eyes() -> Vec<Self> {
		let mut caps = Vec::new();

		for side in ["Left", "Right"] {
			let wide = Self::new(format!("eyeWide{side}"), WIDEST);
			let round = |lips: &'static str| wide.clone().gives_way_to(["jawOpen", lips], ROUND);
			let eye = |shape: &str| [format!("eye{shape}{side}")];
			caps.extend([
				round("mouthFunnel"),
				round("mouthPucker"),
				wide.clone().gives_way_to(eye("LookUp"), LOOKS_UP),
				wide.clone().gives_way_to(eye("Blink"), 1.0),
				wide,
			]);
		}

		caps
	}
}

/// A [`ShapeCap`] on a model that has all of its shapes, by their index in
/// [`Body::shapes`](super::Body).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cap {
	shape: usize,
	most: f32,
	others: Vec<usize>,
	gone_at: f32,
}

impl Cap {
	pub fn find(shapes: &[Shape], cap: &ShapeCap) -> Option<Self> {
		let find = |name: &str| find(shapes, name);

		Some(Self {
			shape: find(&cap.shape)?,
			most: cap.most,
			others: cap
				.others
				.iter()
				.map(|name| find(name))
				.collect::<Option<_>>()?,
			gone_at: cap.gone_at.max(1.0e-3),
		})
	}

	fn hold(&self, weights: &mut [f32]) {
		let others = self.others.iter().map(|other| weights[*other]);
		let shown = others.reduce(f32::min).unwrap_or(0.0).max(0.0);
		let left = settle((shown / self.gone_at).min(1.0));

		weights[self.shape] = weights[self.shape].min(self.most * left);
	}
}

/// The shapes `model` has names for. In one without a `head`, all of them count
/// as shapes of the face.
pub(super) fn shapes(model: &Asset, head: Option<usize>) -> Vec<Shape> {
	let mut shapes: Vec<Shape> = Vec::new();
	let targets = model.morph_targets().into_iter().enumerate();

	for (index, target) in targets.filter(|(_, target)| !target.name.is_empty()) {
		match shapes
			.iter_mut()
			.find(|shape| is_same(&shape.name, target.name))
		{
			Some(shape) => shape.targets.push(index),
			None => shapes.push(Shape {
				name: target.name.to_owned(),
				targets: vec![index],
				rest: target.rest,
				is_on_head: true,
			}),
		}
	}

	if let Some(head) = head {
		let reach = model.morph_reach(head);

		for shape in &mut shapes {
			let all =
				|side: usize| -> f32 { shape.targets.iter().map(|at| reach[*at][side]).sum() };
			shape.is_on_head = all(0) >= all(1);
		}
	}

	shapes
}

/// The shape called `name`, however either of them writes its side.
pub(super) fn find(shapes: &[Shape], name: &str) -> Option<usize> {
	shapes.iter().position(|shape| is_same(&shape.name, name))
}

/// Whether two names are the same but for how they write the side.
fn is_same(one: &str, other: &str) -> bool {
	sided(one) == sided(other)
}

/// A name without its side, and which side that is.
fn sided(name: &str) -> (&str, Option<usize>) {
	let ends = SIDES.iter().enumerate();
	let mut ends = ends.flat_map(|(side, ends)| ends.map(|end| (side, end)));

	ends.find_map(|(side, end)| Some((name.strip_suffix(end)?, Some(side))))
		.unwrap_or((name, None))
}

/// Which of `shapes` turn the eyes, and which way: to the left of the face, and
/// down.
pub(super) fn looks(shapes: &[Shape]) -> Vec<(usize, Vec2)> {
	let way = |name: &str| {
		Some(match sided(name.strip_prefix("eyeLook")?) {
			("Out", Some(0)) | ("In", Some(1)) => Vec2::X,
			("In", Some(0)) | ("Out", Some(1)) => Vec2::NEG_X,
			("Down", Some(_)) => Vec2::Y,
			("Up", Some(_)) => Vec2::NEG_Y,
			_ => return None,
		})
	};
	let shapes = shapes.iter().enumerate();

	shapes
		.filter_map(|(index, shape)| Some((index, way(&shape.name)?)))
		.collect()
}

/// The shapes that move the lids of one eye.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Lids {
	/// Shuts them.
	pub blink: Option<usize>,
	/// Takes them along with an eye that looks down, and with one that looks up.
	/// There are none in a face whose shapes turn the eyes as well.
	looks: [Option<usize>; 2],
}

impl Lids {
	/// Those over the left eye, and over the right one. They follow eyes that
	/// have `bones`.
	pub fn both(shapes: &[Shape], bones: bool) -> [Self; 2] {
		["Left", "Right"].map(|side| {
			let find = |shape: &str| find(shapes, &format!("eye{shape}{side}"));

			Self {
				blink: find("Blink"),
				looks: ["LookDown", "LookUp"].map(|look| find(look).filter(|_| bones)),
			}
		})
	}

	/// Whether they go along with the eye.
	pub fn follow_it(&self) -> bool {
		self.looks != [None; 2]
	}

	/// Takes them along with an eye that is turned `down` in the head, in
	/// radians. What the motion does with them gives way, so that they never
	/// belong to another look than the eye does.
	pub fn follow(&self, down: f32, weights: &mut [f32]) {
		let turns = [down, -down].into_iter().zip(LIDS_FOLLOW);

		for (look, (turn, all)) in self.looks.iter().zip(turns) {
			if let Some(look) = look {
				weights[*look] = (turn / all).clamp(0.0, 1.0);
			}
		}
	}

	/// Shuts them by a `share` of what they are open. Where they meet does not
	/// depend on where the eye looks.
	fn shut(&self, share: f32, weights: &mut [f32]) {
		let Some(blink) = self.blink else {
			return;
		};
		let open = (1.0 - weights[blink]).max(0.0);
		weights[blink] += open * share;

		for look in self.looks.iter().flatten() {
			weights[*look] *= (open * (1.0 - share)).min(1.0);
		}
	}
}

/// What goes on top of the face a motion gives.
#[derive(Clone, Debug, Default)]
pub(super) struct Face {
	/// The shapes the game holds.
	set: Vec<Set>,
	/// Seconds of its life so far.
	age: f64,
	/// The age it stopped blinking at.
	stares_from: Option<f64>,
	/// The age it last blinked at for a reason.
	blinked_at: Option<f64>,
	/// What it says.
	pub voice: Voice,
}

/// A shape on its way to a weight, or there.
#[derive(Clone, Copy, Debug)]
struct Set {
	shape: usize,
	weight: Spring,
	goal: f32,
	pull: f32,
}

impl Face {
	/// Takes `shape` to `goal` in about `seconds`, from wherever it is.
	pub fn set(&mut self, shape: usize, goal: f32, seconds: f32) {
		let known = self.set.iter().position(|set| set.shape == shape);
		let index = known.unwrap_or_else(|| {
			self.set.push(Set {
				shape,
				weight: Spring::default(),
				goal,
				pull: 0.0,
			});
			self.set.len() - 1
		});
		let set = &mut self.set[index];
		set.goal = goal;
		set.pull = PULL / seconds.max(1.0e-3);
	}

	/// Lets the eyes blink, or stay as they are once a blink is over.
	pub fn blink(&mut self, blinks: bool) {
		self.stares_from = (!blinks).then(|| self.stares_from.unwrap_or(self.age));
	}

	/// Blinks now, beside the blinks that come by themselves.
	pub fn blink_now(&mut self) {
		let is_over = |at| self.age - at > BLINKS.takes;

		if self.stares_from.is_none() && self.blinked_at.is_none_or(is_over) {
			self.blinked_at = Some(self.age);
		}
	}

	/// Moves on by `step` seconds and puts everything on top of `weights`, the
	/// face the motion gives. The moments of the blinks are drawn from `seed`,
	/// `lids` are what shuts the eyes, and `mouth` what a voice moves.
	pub fn step(
		&mut self,
		step: f32,
		seed: u64,
		(lids, mouth, caps): (&[Lids], &Lips, &[Cap]),
		weights: &mut [f32],
	) {
		self.age += f64::from(step);

		for set in &mut self.set {
			set.weight.follow(set.goal, set.pull, step);

			if (set.weight.at - set.goal).abs() < ARRIVED.0 && set.weight.speed.abs() < ARRIVED.1 {
				set.weight = Spring::still(set.goal);
			}

			let weight = &mut weights[set.shape];
			*weight = (*weight + set.weight.at).clamp(weight.min(0.0), weight.max(1.0));
		}

		self.set
			.retain(|set| set.goal != 0.0 || set.weight.at != 0.0);
		self.voice.step(step, mouth, weights);
		let shut = self.blinks(seed);

		for lids in lids {
			lids.shut(shut, weights);
		}

		for cap in caps {
			cap.hold(weights);
		}
	}

	/// How far a blink has the eyes shut, from 0 to 1.
	fn blinks(&self, seed: u64) -> f32 {
		let (_, passed) = BLINKS.at(seed, self.age);
		let start = self.age - passed;
		let is_kept = self.stares_from.is_some_and(|from| start >= from);
		let by_itself = if is_kept { 0.0 } else { blink(passed) };

		self.blinked_at
			.map_or(by_itself, |at| by_itself.max(blink(self.age - at)))
	}
}

/// How far the eyes are shut in a blink that began `passed` seconds ago.
fn blink(passed: f64) -> f32 {
	let [down, shut, up] = BLINK;
	let passed = passed as f32;

	if passed <= 0.0 {
		0.0
	} else if passed < down {
		1.0 - settle(passed / down)
	} else {
		settle(((passed - down - shut) / up).clamp(0.0, 1.0))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const STEP: f32 = 1.0 / 60.0;
	/// An eye that only shuts, by the first shape.
	const EYE: Lids = Lids {
		blink: Some(0),
		looks: [None; 2],
	};

	/// How far the only shape is at every step of `seconds`, over a clip that
	/// has it at `clip`.
	fn run(face: &mut Face, clip: f32, seconds: f32) -> Vec<f32> {
		let steps = (seconds / STEP).round() as usize;

		(0..steps)
			.map(|_| {
				let mut weights = [clip];
				face.step(STEP, 0, (&[], &Lips::default(), &[]), &mut weights);
				weights[0]
			})
			.collect()
	}

	/// The seconds at which someone starts to blink in ten minutes.
	fn blinks(seed: u64) -> Vec<f32> {
		let mut face = Face::default();
		let mut was_open = true;
		let mut starts = Vec::new();

		for step in 0..36_000 {
			let mut weights = [0.0];
			face.step(STEP, seed, (&[EYE], &Lips::default(), &[]), &mut weights);
			let open = weights[0] == 0.0;

			if was_open && !open {
				starts.push(step as f32 * STEP);
			}

			was_open = open;
		}

		starts
	}

	#[test]
	fn a_shape_eases_there_and_stays_exactly() {
		let mut face = Face::default();
		face.set(0, 0.25, 0.5);
		let way = run(&mut face, 0.0, 1.0);
		assert!(way[0] < 0.01, "it starts softly: {}", way[0]);
		assert!(way.is_sorted(), "it never turns back");
		assert!((way[29] - 0.25).abs() < 0.25 / 50.0, "{}", way[29]);
		assert_eq!(way[59], 0.25);
	}

	#[test]
	fn a_shape_that_is_sent_elsewhere_half_way_does_not_jerk() {
		let mut face = Face::default();
		face.set(0, 1.0, 0.3);
		let mut way = run(&mut face, 0.0, 0.1);
		face.set(0, 0.2, 0.3);
		way.extend(run(&mut face, 0.0, 0.5));
		let speeds: Vec<f32> = way.windows(2).map(|pair| pair[1] - pair[0]).collect();
		let jerk = speeds
			.windows(2)
			.map(|pair| (pair[1] - pair[0]).abs())
			.fold(0.0, f32::max);
		assert!(jerk < 0.1, "{jerk}");
		assert!((way[way.len() - 1] - 0.2).abs() < 0.01);
	}

	#[test]
	fn asking_for_the_same_on_every_step_changes_nothing() {
		let mut once = Face::default();
		once.set(0, 0.6, 0.4);
		let mut always = once.clone();
		let expected = run(&mut once, 0.0, 0.5);
		let asked: Vec<f32> = (0..30)
			.flat_map(|_| {
				always.set(0, 0.6, 0.4);
				run(&mut always, 0.0, STEP)
			})
			.collect();
		assert_eq!(asked, expected);
	}

	#[test]
	fn a_shape_goes_on_top_of_the_clip_but_never_too_far() {
		let mut face = Face::default();
		face.set(0, 0.5, 0.0);
		assert!((run(&mut face, 0.2, 0.1)[5] - 0.7).abs() < 1.0e-6);
		assert_eq!(run(&mut face, 0.8, STEP), [1.0]);
		// The clip itself may go further. Then it is left there.
		assert_eq!(run(&mut face, 1.2, STEP), [1.2]);
		face.set(0, -0.5, 0.0);
		assert_eq!(run(&mut face, 0.2, 0.1)[5], 0.0);
	}

	#[test]
	fn a_shape_that_is_given_back_is_forgotten() {
		let mut face = Face::default();
		face.set(0, 0.5, 0.2);
		run(&mut face, 0.0, 0.5);
		face.set(0, 0.0, 0.2);
		let way = run(&mut face, 0.0, 0.5);
		assert!(way[1] > 0.3, "it lets go softly: {}", way[1]);
		assert_eq!(way[29], 0.0);
		assert!(face.set.is_empty());
	}

	#[test]
	fn a_cap_holds_a_shape_down_by_what_shows_of_all_the_others() {
		let shapes = ["wide", "jaw", "lips"].map(|name| Shape {
			name: name.to_owned(),
			targets: Vec::new(),
			rest: 0.0,
			is_on_head: true,
		});
		let find = |cap: ShapeCap| Cap::find(&shapes, &cap);
		let cap = ShapeCap::new("wide", 0.5).gives_way_to(["jaw", "lips"], 0.4);
		let cap = find(cap).unwrap();
		let hold = |mut weights: [f32; 3]| {
			cap.hold(&mut weights);
			weights[0]
		};
		assert_eq!(hold([0.3, 0.0, 0.0]), 0.3);
		assert_eq!(hold([0.9, 0.0, 0.0]), 0.5);
		assert_eq!(hold([0.9, 1.0, 0.0]), 0.5, "open, but not round");
		assert!((hold([0.9, 1.0, 0.2]) - 0.25).abs() < 1.0e-6);
		assert!((0.4..0.5).contains(&hold([0.9, 1.0, 0.1])));
		assert_eq!(hold([0.9, 0.4, 0.8]), 0.0);
		assert_eq!(hold([0.9, 1.0, 1.0]), 0.0);
		assert_eq!(hold([0.9, 1.0, -1.0]), 0.5);
		assert_eq!(hold([-0.2, 1.0, 1.0]), -0.2);

		assert_eq!(find(ShapeCap::new("frown", 0.5)), None);
		let other = ShapeCap::new("wide", 0.5).gives_way_to(["frown"], 0.4);
		assert_eq!(find(other), None);
	}

	#[test]
	fn a_side_is_the_same_however_it_is_written() {
		let shapes = |names: [&str; 4]| {
			names.map(|name| Shape {
				name: name.to_owned(),
				targets: Vec::new(),
				rest: 0.0,
				is_on_head: true,
			})
		};
		let long = shapes(["eyeBlinkLeft", "eyeBlinkRight", "jawOpen", "eyeLookInLeft"]);
		let short = shapes(["eyeBlink_L", "eyeBlink_R", "jawOpen", "eyeLookIn_L"]);

		for shapes in [&long, &short] {
			let find = |name| find(shapes, name);
			assert_eq!(["eyeBlinkLeft", "eyeBlink_L"].map(find), [Some(0); 2]);
			assert_eq!(["eyeBlinkRight", "eyeBlink_R"].map(find), [Some(1); 2]);
			assert_eq!(["jawOpen", "jaw"].map(find), [Some(2), None]);
			assert_eq!(
				["eyeBlink", "jawOpenLeft", "eyeBlink_l"].map(find),
				[None; 3]
			);
			assert_eq!(looks(shapes), [(3, Vec2::NEG_X)]);
		}
	}

	#[test]
	fn lids_follow_an_eye_until_they_are_shut() {
		let lids = Lids {
			blink: Some(0),
			looks: [Some(1), Some(2)],
		};
		let look = |down: f32, share: f32| {
			// The motion has something else in all of them.
			let mut weights = [0.0, 0.9, 0.9];
			lids.follow(down, &mut weights);
			lids.shut(share, &mut weights);
			weights
		};
		assert_eq!(look(0.35, 0.0), [0.0, 0.5, 0.0]);
		assert_eq!(look(-0.21, 0.0), [0.0, 0.0, 0.5]);
		assert_eq!(look(1.4, 0.0), [0.0, 1.0, 0.0]);
		assert_eq!(look(0.35, 0.5), [0.5, 0.25, 0.0]);
		assert_eq!(look(0.35, 1.0), [1.0, 0.0, 0.0]);

		// Lids that the motion has shut half way, too far, or opened further.
		let blinks = [0.5, 1.25, -0.25];
		let looks = blinks.map(|blink| {
			let mut weights = [blink, 1.0, 0.0];
			lids.shut(0.0, &mut weights);
			assert_eq!(weights[0], blink);
			weights[1]
		});
		assert_eq!(looks, [0.5, 0.0, 1.0]);
	}

	#[test]
	fn people_blink_irregularly_and_each_in_their_own_time() {
		let starts = blinks(7);
		assert_eq!(starts, blinks(7));
		assert!((140..=150).contains(&starts.len()), "{}", starts.len());

		let gaps: Vec<f32> = starts.windows(2).map(|pair| pair[1] - pair[0]).collect();
		let short = gaps.iter().filter(|gap| **gap < 2.0).count();
		let long = gaps.iter().filter(|gap| **gap > 6.0).count();
		assert!(short > 8 && long > 8, "{short} short, {long} long");

		// The next seed over is as different as any other.
		let other = blinks(8);
		let together = starts
			.iter()
			.filter(|start| other.iter().any(|at| (*at - **start).abs() < 0.1))
			.count();
		assert!(together < 25, "{together}");
	}

	#[test]
	fn a_blink_shuts_the_eyes_and_leaves_them_as_they_were() {
		let mut face = Face::default();
		face.set(0, 0.3, 0.0);
		let mut shut = 0;
		let mut most: f32 = 0.0;
		let mut faster: f32 = 0.0;
		let mut last = 0.3;

		for _ in 0..240 {
			let mut weights = [0.0];
			face.step(STEP, 3, (&[EYE], &Lips::default(), &[]), &mut weights);
			let weight = weights[0];

			if face.age > 0.2 {
				shut += usize::from(weight == 1.0);
				most = most.max(weight);
				faster = faster.max((weight - last).abs());
				assert!(weight >= 0.299, "{weight}");
			}

			last = weight;
		}

		assert!(shut >= 2, "the eyes are shut for {shut} steps");
		assert!(most <= 1.0 && faster < 0.4, "{most} {faster}");
	}

	#[test]
	fn no_blink_is_cut_short() {
		let mut face = Face::default();
		let mut last = 0.0;

		// Ten minutes, with blinks at the very end of their stretch.
		for _ in 0..36_000 {
			let mut weights = [0.0];
			face.step(STEP, 7, (&[EYE], &Lips::default(), &[]), &mut weights);
			let opened = last - weights[0];
			assert!(opened < 0.2, "{opened} in a step, at {} s", face.age);
			last = weights[0];
		}
	}

	#[test]
	fn eyes_that_stop_blinking_finish_the_blink() {
		let seed = 11;
		let start = blinks(seed)[0];
		let mut face = Face::default();
		let step = |face: &mut Face| {
			let mut weights = [0.0];
			face.step(STEP, seed, (&[EYE], &Lips::default(), &[]), &mut weights);
			weights[0]
		};

		while face.age < f64::from(start + 0.08) {
			step(&mut face);
		}

		face.blink(false);
		assert!(step(&mut face) > 0.5, "the lids do not jump open");
		face.blink(false);
		let later: Vec<f32> = (0..1200).map(|_| step(&mut face)).collect();
		assert!(later[20..].iter().all(|weight| *weight == 0.0));

		face.blink(true);
		assert!((0..600).any(|_| step(&mut face) > 0.5));
	}
}
