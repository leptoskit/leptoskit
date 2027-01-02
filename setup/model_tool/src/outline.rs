//! The outline of a surface in a camera's picture, and how much two outlines agree. Both
//! rest on a mask: the cells of a grid whose middle a shape covers.
use crate::{
	basis::{Basis, NOBODY},
	lens::Lens,
};
use glam::{DVec2, DVec3};

/// Cells along the longer side of the grid that tells an outer edge from one inside.
const COARSE: usize = 512;
/// Cells along the longer side of the grid that two outlines are compared on.
pub const FINE: usize = 1024;
/// How far outside an edge the background must begin, in cells.
const BESIDE: f64 = 1.5;
/// How well the ways out of a traced place and of an edge must agree: within 60 degrees.
const AGREE: f64 = 0.5;

/// A surface as one camera sees it.
pub struct Flat {
	pub places: Vec<DVec2>,
}

/// An edge of the surface that is part of its outline.
#[derive(Clone, Copy, Debug)]
pub struct Rim {
	pub ends: [u32; 2],
	places: [DVec2; 2],
	out: DVec2,
}

/// A traced place on the outline with the place on the surface that it shows.
#[derive(Clone, Copy, Debug)]
pub struct Match {
	pub ends: [u32; 2],
	/// How far from the first end to the second.
	pub share: f64,
	pub place: DVec2,
	pub out: DVec2,
}

struct Mask {
	low: DVec2,
	cell: f64,
	size: [usize; 2],
	covered: Vec<bool>,
}

// Where the line from `a` to `b` meets a height, the same whichever end comes first, so
// that two triangles leave no gap along the edge they share.
fn crossing(a: DVec2, b: DVec2, height: f64) -> Option<f64> {
	let (a, b) = if (a.y, a.x) <= (b.y, b.x) {
		(a, b)
	} else {
		(b, a)
	};
	(a.y <= height && height < b.y).then(|| a.x + (height - a.y) * (b.x - a.x) / (b.y - a.y))
}

impl Mask {
	/// An empty mask over everything in `places`, `count` cells along its longer side.
	fn over(places: &[&[DVec2]], count: usize) -> Self {
		let (low, high) = places.iter().copied().flatten().fold(
			(DVec2::INFINITY, DVec2::NEG_INFINITY),
			|(low, high), &place| (low.min(place), high.max(place)),
		);
		let cell = (high - low).max_element() / count as f64;
		let extent = ((high - low) / cell).ceil().to_array();
		let size = extent.map(|cells| (cells as usize).clamp(1, count + 1));
		Self {
			low,
			cell,
			size,
			covered: vec![false; size[0] * size[1]],
		}
	}

	fn inside(&self, place: DVec2) -> DVec2 {
		(place - self.low) / self.cell
	}

	// The cells whose middle lies between two places along one axis.
	fn between(&self, axis: usize, from: f64, to: f64) -> std::ops::Range<usize> {
		let first = (from - 0.5).ceil().max(0.) as usize;
		let end = (to - 0.5).ceil().max(0.) as usize;
		first..end.min(self.size[axis])
	}

	fn paint(&mut self, row: usize, from: f64, to: f64) {
		let cells = self.between(0, from, to);

		if !cells.is_empty() {
			let start = row * self.size[0];
			self.covered[start + cells.start..start + cells.end].fill(true);
		}
	}

	fn triangle(&mut self, corners: [DVec2; 3]) {
		let [a, b, c] = corners.map(|corner| self.inside(corner));
		let low = a.y.min(b.y).min(c.y);
		let high = a.y.max(b.y).max(c.y);

		for row in self.between(1, low, high) {
			let height = row as f64 + 0.5;
			let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);

			for at in [(a, b), (b, c), (c, a)]
				.into_iter()
				.filter_map(|(a, b)| crossing(a, b, height))
			{
				from = from.min(at);
				to = to.max(at);
			}

			self.paint(row, from, to);
		}
	}

	fn polygon(&mut self, line: &[DVec2]) {
		let line: Vec<_> = line.iter().map(|&place| self.inside(place)).collect();

		for row in 0..self.size[1] {
			let height = row as f64 + 0.5;
			let next = line.iter().cycle().skip(1);
			let mut crossings: Vec<_> = line
				.iter()
				.zip(next)
				.filter_map(|(&a, &b)| crossing(a, b, height))
				.collect();
			crossings.sort_by(f64::total_cmp);

			for span in crossings.as_chunks::<2>().0 {
				self.paint(row, span[0], span[1]);
			}
		}
	}

	fn covers(&self, place: DVec2) -> bool {
		let [x, y] = self.inside(place).to_array();
		let [width, rows] = self.size;
		x >= 0.
			&& y >= 0.
			&& (x as usize) < width
			&& (y as usize) < rows
			&& self.covered[y as usize * width + x as usize]
	}
}

fn corners(basis: &Basis, face: usize, places: &[DVec2]) -> [DVec2; 3] {
	basis.faces[face].map(|corner| places[corner.point])
}

impl Flat {
	/// None when a part of the surface is beside or behind the eye.
	pub fn of(points: &[DVec3], lens: &Lens) -> Option<Self> {
		let places: Option<_> = points.iter().map(|&point| lens.place(point)).collect();
		places.map(|places| Self { places })
	}

	fn mask(&self, basis: &Basis, over: &[&[DVec2]], side: usize) -> Mask {
		let mut mask = Mask::over(over, side);

		for face in 0..basis.faces.len() {
			mask.triangle(corners(basis, face, &self.places));
		}

		mask
	}

	/// The edges between what faces the camera and what does not, and with nothing but
	/// background on their far side.
	pub fn rims(&self, basis: &Basis) -> Vec<Rim> {
		let mask = self.mask(basis, &[&self.places], COARSE);
		let front = |face: u32| {
			let [a, b, c] = corners(basis, face as usize, &self.places);
			(b - a).perp_dot(c - a) > 0.
		};
		let fronts: Vec<_> = (0..basis.faces.len() as u32).map(front).collect();
		let mut rims = Vec::new();

		for edge in &basis.edges {
			let [one, other] = edge.faces;
			let turned = other == NOBODY || fronts[one as usize] != fronts[other as usize];

			if !turned {
				continue;
			}

			let places = edge.ends.map(|end| self.places[end as usize]);
			let way = (places[1] - places[0]).normalize_or_zero();
			let middle = places[0].midpoint(places[1]);
			let third = corners(basis, one as usize, &self.places);
			let inner = (third[0] + third[1] + third[2]) / 3. - middle;
			let out = DVec2::new(way.y, -way.x);
			let out = if out.dot(inner) > 0. { -out } else { out };

			if way != DVec2::ZERO && !mask.covers(middle + out * (BESIDE * mask.cell)) {
				rims.push(Rim {
					ends: edge.ends,
					places,
					out,
				});
			}
		}

		rims
	}

	/// How much of what either outline covers both cover, from 0 to 1.
	pub fn overlap(&self, basis: &Basis, outline: &[DVec2]) -> f64 {
		let over = [self.places.as_slice(), outline];
		let ours = self.mask(basis, &over, FINE);
		let mut theirs = Mask::over(&over, FINE);
		theirs.polygon(outline);
		let pairs = || ours.covered.iter().zip(&theirs.covered);
		let both = pairs().filter(|(a, b)| **a && **b).count();
		let either = pairs().filter(|(a, b)| **a || **b).count();
		both as f64 / either.max(1) as f64
	}
}

/// The nearest place on the rims that faces the same way, no farther than `reach`. Of two
/// that are as near, the first.
pub fn nearest(rims: &[Rim], (place, out): (DVec2, DVec2), reach: f64) -> Option<Match> {
	let mut best = reach * reach;
	let mut found = None;

	for rim in rims.iter().filter(|rim| rim.out.dot(out) > AGREE) {
		let [from, to] = rim.places;
		let way = to - from;
		let share = ((place - from).dot(way) / way.length_squared()).clamp(0., 1.);
		let apart = (from + way * share - place).length_squared();

		if apart < best {
			best = apart;
			found = Some(Match {
				ends: rim.ends,
				share,
				place,
				out,
			});
		}
	}

	found
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_polygon_and_its_triangles_cover_the_same_cells() {
		let line = [
			DVec2::new(0., 0.1),
			DVec2::new(1., 0.),
			DVec2::new(0.9, 0.7),
			DVec2::new(0.2, 0.9),
		];
		let mut whole = Mask::over(&[&line], 200);
		whole.polygon(&line);
		let mut halves = Mask::over(&[&line], 200);
		halves.triangle([line[0], line[1], line[2]]);
		halves.triangle([line[0], line[3], line[2]]);
		assert_eq!(whole.covered, halves.covered);
		let share = whole.covered.iter().filter(|covered| **covered).count() as f64 / 40_000.;
		let area = f64::midpoint(
			(line[2] - line[0]).perp_dot(line[3] - line[0]),
			(line[1] - line[0]).perp_dot(line[2] - line[0]),
		);
		assert!((share - area).abs() < 0.005, "{share} is not {area}");
		assert!(whole.covers(DVec2::new(0.5, 0.5)) && !whole.covers(DVec2::new(0.02, 0.02)));
	}
}
