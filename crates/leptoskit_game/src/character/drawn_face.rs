//! Which shapes of a face are drawn. The GPU works each of them out for every
//! vertex of the face, whether anyone can see what it does or not.
//!
//! A model has other shapes too, such as one that opens a skirt for a knee. They
//! are drawn as they are, for as long as the model is.

/// A face that takes this much of the picture's height shows every shape. That
/// is someone three metres away.
const CLOSE: f32 = 0.08;
/// How many shapes a face shows that is further away.
const STRONGEST: usize = 12;
/// A face smaller than this shows none. On a screen 1080 pixels high that is
/// eleven, and an eye is one of them.
const SEEN: f32 = 0.01;
/// How much stronger a shape has to be than one that shows, to take its place.
const HOLDS_ON: f32 = 1.25;
/// Seconds in which a shape that comes or goes gets most of the way.
const COMES_IN: f32 = 0.15;
/// Less of the way than this is no way at all.
const THERE: f32 = 1.0e-3;

/// How many shapes a face shows that takes `share` of the picture's height.
pub(super) fn most_shapes(share: f32) -> usize {
	if share >= CLOSE {
		usize::MAX
	} else if share >= SEEN {
		STRONGEST
	} else {
		0
	}
}

/// When a shape shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Shows {
	/// Always, for one that is not of the face.
	Always,
	/// Before all others of the face.
	First,
	/// While it is one of the strongest.
	Strongest,
}

/// The shapes of one face as they were last drawn.
#[derive(Clone, Debug)]
pub(super) struct DrawnFace {
	shapes: Vec<DrawnShape>,
	/// Those to show, while they are being chosen.
	chosen: Vec<usize>,
	/// Whether it was drawn at all.
	is_drawn: bool,
}

#[derive(Clone, Copy, Debug)]
struct DrawnShape {
	when: Shows,
	/// Whether it is one of those to show.
	shows: bool,
	/// The weight the character gives it.
	given: f32,
	/// How much of that is left out.
	left_out: f32,
	/// How far it still is from where it should be, because it came or went.
	behind: f32,
	/// The weight it was last drawn with.
	drawn: f32,
}

impl DrawnShape {
	/// What it is chosen by.
	fn strength(&self) -> f32 {
		self.given.abs() * if self.shows { HOLDS_ON } else { 1.0 }
	}
}

impl DrawnFace {
	/// A face as its model has it: the weight at rest of each of its `shapes`,
	/// and when that one shows.
	pub fn new(shapes: impl IntoIterator<Item = (f32, Shows)>) -> Self {
		let shape = |(rest, when)| DrawnShape {
			when,
			shows: false,
			given: rest,
			left_out: 0.0,
			behind: 0.0,
			drawn: rest,
		};

		Self {
			shapes: shapes.into_iter().map(shape).collect(),
			chosen: Vec::new(),
			is_drawn: false,
		}
	}

	/// Goes on as the same face on another model, on which each shape has the
	/// weight at rest that `rest` gives.
	pub fn go_on(&mut self, rest: impl Fn(usize) -> f32) {
		for (index, shape) in self.shapes.iter_mut().enumerate() {
			shape.drawn = rest(index);
		}
	}

	/// Goes on by `seconds` to a face with the weights that are `given`. It
	/// shows the `most` strongest of those that are no less than `least`, beside
	/// what always shows. One that comes or goes because of the others does it
	/// softly. Tells `draw` each shape that is now drawn with another weight.
	pub fn step(
		&mut self,
		given: impl Fn(usize) -> f32,
		(least, most): (f32, usize),
		seconds: f32,
		mut draw: impl FnMut(usize, f32),
	) {
		for (index, shape) in self.shapes.iter_mut().enumerate() {
			shape.given = given(index);
		}

		self.choose(least, most);
		let left = (-3.0 * seconds / COMES_IN).exp();
		let mut chosen = self.chosen.iter().peekable();

		for (index, shape) in self.shapes.iter_mut().enumerate() {
			let shows = shape.when == Shows::Always || chosen.next_if_eq(&&index).is_some();
			let left_out = if shows { 0.0 } else { shape.given };

			// It goes on from what was left out so far, and not from where it is.
			// So one that was too faint, or that the game changes at once, is on
			// time.
			if shows != shape.shows && self.is_drawn {
				shape.behind += left_out - shape.left_out;
			}

			shape.shows = shows;
			shape.left_out = left_out;
			shape.behind *= left;

			if shape.behind.abs() < least.max(THERE) {
				shape.behind = 0.0;
			}

			let weight = shape.given - left_out + shape.behind;

			if weight != shape.drawn {
				shape.drawn = weight;
				draw(index, weight);
			}
		}

		self.is_drawn = true;
	}

	/// Whether nothing of it shows any more, and nothing will before the face is
	/// closer.
	pub fn is_gone(&self) -> bool {
		let mut shapes = self.shapes.iter();
		shapes.all(|shape| shape.drawn == 0.0 && shape.when != Shows::Always)
	}

	/// The weight a shape was last drawn with.
	#[cfg(test)]
	pub fn drawn(&self, shape: usize) -> f32 {
		self.shapes[shape].drawn
	}

	/// Fills [`Self::chosen`] with the shapes to show, in their own order.
	fn choose(&mut self, least: f32, most: usize) {
		let shapes = &self.shapes;
		let may_show = |index: &usize| {
			let shape = &shapes[*index];
			shape.when != Shows::Always && shape.strength() >= least
		};
		self.chosen.clear();
		self.chosen.extend((0..shapes.len()).filter(may_show));

		if self.chosen.len() > most {
			self.chosen.select_nth_unstable_by(most, |one, other| {
				let (shape, than) = (&shapes[*one], &shapes[*other]);
				let first = shape.when.cmp(&than.when);

				first
					.then(than.strength().total_cmp(&shape.strength()))
					.then(one.cmp(other))
			});
			self.chosen.truncate(most);
			self.chosen.sort_unstable();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const FRAME: f32 = 1.0 / 60.0;
	const LEAST: f32 = 0.005;

	/// Draws the next frame and gives the weights it is drawn with.
	fn draw(face: &mut DrawnFace, given: &[f32], most: usize) -> Vec<f32> {
		face.step(|index| given[index], (LEAST, most), FRAME, |_, _| ());
		face.shapes.iter().map(|shape| shape.drawn).collect()
	}

	fn face(shapes: usize) -> DrawnFace {
		DrawnFace::new(vec![(0.0, Shows::Strongest); shapes])
	}

	/// How many of `weights` the GPU has to work out.
	fn active(weights: &[f32]) -> usize {
		weights.iter().filter(|weight| **weight != 0.0).count()
	}

	#[test]
	fn what_nobody_can_see_is_not_drawn() {
		let mut face = face(4);
		let drawn = draw(&mut face, &[0.0049, 0.0051, -0.3, -0.004], usize::MAX);
		assert_eq!(drawn, [0.0, 0.0051, -0.3, 0.0]);

		// One that shows stays a little longer, so it does not come and go.
		let drawn = draw(&mut face, &[0.0049, 0.0045, -0.3, -0.004], usize::MAX);
		assert_eq!(drawn, [0.0, 0.0045, -0.3, 0.0]);
		let drawn = draw(&mut face, &[0.0049, 0.0039, -0.3, -0.004], usize::MAX);
		assert_eq!(drawn, [0.0, 0.0, -0.3, 0.0]);
	}

	#[test]
	fn the_strongest_show_from_further_away() {
		let given = [0.1, -0.5, 0.2, 0.3, 0.2, 0.0];
		assert_eq!(draw(&mut face(6), &given, 0), [0.0; 6]);
		assert_eq!(
			draw(&mut face(6), &given, 3),
			[0.0, -0.5, 0.2, 0.3, 0.0, 0.0],
			"of two as strong, the first"
		);
		assert_eq!(draw(&mut face(6), &given, 5), given);
		assert_eq!(draw(&mut face(6), &given, usize::MAX), given);
	}

	#[test]
	fn a_shape_has_to_be_clearly_stronger_to_take_a_place() {
		let mut face = face(2);
		draw(&mut face, &[0.4, 0.3], 1);

		for _ in 0..60 {
			assert_eq!(draw(&mut face, &[0.4, 0.49], 1), [0.4, 0.0]);
		}

		let drawn = (0..60).map(|_| draw(&mut face, &[0.4, 0.51], 1)).last();
		assert_eq!(drawn.unwrap(), [0.0, 0.51]);
	}

	#[test]
	fn shapes_come_and_go_without_a_jump() {
		let given: Vec<f32> = (0..57).map(|index| 0.02 + 0.01 * index as f32).collect();
		let mut face = face(given.len());
		let mut before = draw(&mut face, &given, usize::MAX);
		assert_eq!(before, given, "one that comes into view is all there");

		for (most, expected) in [(12, 12), (0, 0), (12, 12), (usize::MAX, 57)] {
			for _ in 0..30 {
				let now = draw(&mut face, &given, most);
				let moved = before.iter().zip(&now).zip(&given);
				let jumps = moved
					.filter(|((before, now), given)| (*before - *now).abs() > 0.3 * *given + LEAST);
				assert_eq!(jumps.count(), 0);
				before = now;
			}

			assert_eq!(active(&before), expected);
			assert_eq!(face.is_gone(), expected == 0);
		}

		assert_eq!(before, given);
	}

	#[test]
	fn what_the_game_changes_is_on_time() {
		let mut face = face(1);
		draw(&mut face, &[0.0], usize::MAX);
		assert_eq!(draw(&mut face, &[0.8], usize::MAX), [0.8]);
		assert_eq!(draw(&mut face, &[0.0], usize::MAX), [0.0]);
	}

	#[test]
	fn eyes_shut_from_further_away_whatever_else_the_face_does() {
		let mut given = [0.9; 13];
		let when = [vec![Shows::Strongest; 12], vec![Shows::First]].concat();
		let mut face = DrawnFace::new(when.into_iter().map(|when| (0.0, when)));
		given[12] = 0.0;
		draw(&mut face, &given, 12);

		for lid in [0.3, 0.9, 1.0, 0.2, 0.0] {
			given[12] = lid;
			assert!((draw(&mut face, &given, 12)[12] - lid).abs() < LEAST);
		}
	}

	#[test]
	fn clothes_are_drawn_as_they_are_and_take_no_place_of_the_face() {
		let when = [vec![Shows::Always; 4], vec![Shows::Strongest; 13]].concat();
		let mut face = DrawnFace::new(when.into_iter().map(|when| (0.0, when)));
		let mut given = [0.5; 17];

		for (most, of_the_face) in [(usize::MAX, 13), (12, 12), (0, 0), (12, 12)] {
			// Fainter than what a face shows, and stronger than all of it.
			for opens in [0.0, 0.001, 1.0, 0.3] {
				given[..4].fill(opens);
				let drawn = (0..30).map(|_| draw(&mut face, &given, most));
				assert!(drawn.into_iter().all(|drawn| drawn[..4] == given[..4]));
				let weights: Vec<f32> = face.shapes.iter().map(|shape| shape.drawn).collect();
				assert_eq!(active(&weights[4..]), of_the_face);
				assert!(!face.is_gone(), "it will open again");
			}
		}
	}

	#[test]
	fn a_face_shows_less_the_smaller_it_is() {
		assert_eq!(most_shapes(0.5), usize::MAX);
		assert_eq!(most_shapes(CLOSE / 2.0), STRONGEST);
		assert_eq!(most_shapes(SEEN / 2.0), 0);
	}
}
