//! Takes up what a fit leaves over: where a mark or an outline is still beside its trace,
//! the surface moves there, smoothly, by no more than it may, and not at all where it is
//! pinned.
//!
//! The move is the smoothest one that explains what is left over, in the sense of the
//! biharmonic operator with a length after which a pull has died away, `(1 - l² Δ)²`. Its
//! answer to a single pull on a surface is `s K₁(s)` at `s = r / l`, so the whole move is a
//! sum of those about the anchors, with weights from one small dense system. Each pull is
//! multiplied at both its ends by how far the surface is from a pin. That is zero on a pin
//! itself, so a pinned point does not move by a rounding either.
use crate::{
	basis::Basis,
	dense::Symmetric,
	failure::{Code, Failure, Result},
	fit::{self, Report, Solved, Watch, blend},
	recipe::{Field, Fit, Warp},
	spread,
	trace::Traces,
};
use glam::DVec3;
use libm::{exp, log};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
	cmp::Reverse,
	collections::{BTreeMap, BinaryHeap},
};

const MM: f64 = 1000.;
/// How far a mark's pull is trusted beside the smoothness of the move: the variance of its
/// error as a part of that of the move.
const MARK_DOUBT: f64 = 0.004;
/// The same for a place on an outline, which says nothing of a slide along it.
const RIM_DOUBT: f64 = 0.03;
/// What keeps a mark that one view sees from moving towards that view or away from it.
const DEPTH_DOUBT: f64 = 0.05;
/// An outline farther than this from its trace is matched to the wrong place.
const REACH: f64 = 0.03;
/// How fast a limit may change along the surface, in millimetres for each millimetre.
const EASE: f64 = 0.5;

/// What a warp did, beside how well the result explains each view.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warped {
	pub anchors: usize,
	pub pinned_points: usize,
	/// The farthest that a pinned point moved, as the file holds it.
	pub pin_drift_m: f64,
	pub max_move_mm: f64,
	pub regions: BTreeMap<String, Moved>,
	pub report: Report,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
	pub max_move_mm: f64,
	pub allowed_mm: f64,
}

/// A pull on one point of the surface.
struct Anchor {
	point: usize,
	way: DVec3,
	doubt: f64,
}

/// Every point with the points it shares an edge with.
struct Roads {
	starts: Vec<usize>,
	ends: Vec<(u32, f64)>,
}

impl Roads {
	fn of(basis: &Basis, points: &[DVec3]) -> Self {
		let mut starts = vec![0; points.len() + 1];

		for end in basis.edges.iter().flat_map(|edge| edge.ends) {
			starts[end as usize + 1] += 1;
		}

		for point in 0..points.len() {
			starts[point + 1] += starts[point];
		}

		let mut next = starts.clone();
		let mut ends = vec![(0, 0.); 2 * basis.edges.len()];

		for edge in &basis.edges {
			let [a, b] = edge.ends;
			let length = (points[a as usize] - points[b as usize]).length();

			for (from, to) in [(a, b), (b, a)] {
				ends[next[from as usize]] = (to, length);
				next[from as usize] += 1;
			}
		}

		Self { starts, ends }
	}

	/// The least that each point can be when it is at most its own value, and at most that of
	/// any other point and `slope` times the way there along the edges.
	fn eased(&self, mut values: Vec<f64>, slope: f64) -> Vec<f64> {
		// A distance is never negative, and such numbers compare as their bits do.
		let mut waiting: BinaryHeap<_> = values
			.iter()
			.enumerate()
			.filter(|(_, value)| value.is_finite())
			.map(|(point, value)| Reverse((value.to_bits(), point as u32)))
			.collect();

		while let Some(Reverse((bits, point))) = waiting.pop() {
			let value = f64::from_bits(bits);
			let point = point as usize;

			if value > values[point] {
				continue;
			}

			for &(to, length) in &self.ends[self.starts[point]..self.starts[point + 1]] {
				let over = value + slope * length;

				if over < values[to as usize] {
					values[to as usize] = over;
					waiting.push(Reverse((over.to_bits(), to)));
				}
			}
		}

		values
	}
}

// Abramowitz and Stegun 9.8.3, 9.8.7 and 9.8.8, each to about one part in ten million.
// What is multiplied is small where the series change over, so the move has no step there.
/// `s K₁(s)`: one at zero, smooth, and dying away like `exp(-s)`.
fn pull(s: f64) -> f64 {
	let series = |x: f64, terms: &[f64]| terms.iter().rev().fold(0., |sum, term| sum * x + term);

	if s <= 0. {
		return 1.;
	}

	if s <= 2. {
		let t = (s / 3.75) * (s / 3.75);
		let first = s * series(
			t,
			&[
				0.5,
				0.878_905_94,
				0.514_988_69,
				0.150_849_34,
				0.026_587_33,
				0.003_015_32,
				0.000_324_11,
			],
		);
		let y = s * s / 4.;
		return s * log(s / 2.) * first
			+ series(
				y,
				&[
					1.,
					0.154_431_44,
					-0.672_785_79,
					-0.181_568_97,
					-0.019_194_02,
					-0.001_104_04,
					-0.000_046_86,
				],
			);
	}

	exp(-s)
		* s.sqrt()
		* series(
			2. / s,
			&[
				1.253_314_14,
				0.234_986_19,
				-0.036_556_2,
				0.015_042_68,
				-0.007_803_53,
				0.003_256_14,
				-0.000_682_45,
			],
		)
}

/// Zero at a pin, one from `ease` on, and level at both ends.
fn freedom(distance: f64, ease: f64) -> f64 {
	let share = (distance / ease).min(1.);
	share * share * (3. - 2. * share)
}

/// A length that stays under `limit`, and is itself while it is well under. The thousandth
/// that it stays away is for the rounding of the points.
fn softened(length: f64, limit: f64) -> f64 {
	let limit = 0.999 * limit;
	let share = (length / limit) * (length / limit);
	length / (1. + share * share).sqrt().sqrt()
}

fn members<'a>(basis: &'a Basis, name: &str) -> impl Iterator<Item = usize> + use<'a> {
	let members = basis.regions.get(name).into_iter().flatten();
	members.map(|&point| point as usize)
}

// The move of a mark that brings it under its trace in every view that sees it.
fn mark_pull(basis: &Basis, points: &[DVec3], watches: &[Watch], mark: usize) -> Option<DVec3> {
	let point = points[basis.marks[mark] as usize];
	let mut matrix = Symmetric::zero(3);
	let mut right = [0.; 3];
	let mut views = 0;

	for watch in watches {
		let found = watch.drawn.marks.iter().find(|(seen, _)| *seen == mark);
		let (Some((_, place)), Some(seen)) = (found, watch.lens.see(point)) else {
			continue;
		};
		// Metres at the mark for a step in the picture.
		let metres = watch.lens.depth(point) / watch.lens.focal;
		views += 1;

		for axis in 0..2 {
			let row = seen.by_point[axis] * metres;
			let apart = (place[axis] - seen.place[axis]) * metres;
			matrix.observe(&mut right, &row.to_array(), apart, watch.weight);
		}
	}

	for axis in 0..3 {
		matrix.add(axis, axis, DEPTH_DOUBT);
	}

	let way = matrix.factor()?.solve(&right);
	(views > 0).then(|| DVec3::from_slice(&way))
}

fn pulls(basis: &Basis, points: &[DVec3], watches: &mut [Watch]) -> Vec<Anchor> {
	let mut anchors = Vec::new();

	for mark in 0..basis.marks.len() {
		if let Some(way) = mark_pull(basis, points, watches, mark) {
			anchors.push(Anchor {
				point: basis.marks[mark] as usize,
				way,
				doubt: MARK_DOUBT,
			});
		}
	}

	for watch in watches {
		watch.matched(basis, points, REACH);

		for found in &watch.matches {
			let on = blend(points, &found.held());
			let Some(place) = watch.lens.place(on) else {
				continue;
			};
			let apart = (found.place - place).dot(found.out);
			let metres = watch.lens.depth(on) / watch.lens.focal;
			let near = found.ends[usize::from(found.share > 0.5)];
			anchors.push(Anchor {
				point: near as usize,
				way: watch.lens.across(found.out) * (apart * metres),
				doubt: RIM_DOUBT / watch.weight.max(1e-3),
			});
		}
	}

	anchors
}

// One anchor for each point, in the order of the points: what its pulls say together.
fn merged(anchors: Vec<Anchor>, freedoms: &[f64]) -> Vec<Anchor> {
	let mut found: BTreeMap<usize, (DVec3, f64)> = BTreeMap::new();

	for Anchor { point, way, doubt } in anchors {
		if freedoms[point] > 0. {
			let (sum, trust) = found.entry(point).or_default();
			*sum += way / doubt;
			*trust += 1. / doubt;
		}
	}

	found
		.into_iter()
		.map(|(point, (sum, trust))| Anchor {
			point,
			way: sum / trust,
			doubt: 1. / trust,
		})
		.collect()
}

// The move of every point, before any limit.
fn field(
	points: &[DVec3],
	anchors: &[Anchor],
	freedoms: &[f64],
	length: f64,
) -> Option<Vec<DVec3>> {
	let between = |a: DVec3, b: DVec3| pull((a - b).length() / length);
	let rows = spread::each(anchors, |one| {
		let scale = freedoms[one.point];
		let other = |other: &Anchor| {
			scale * freedoms[other.point] * between(points[one.point], points[other.point])
		};
		anchors.iter().map(other).collect::<Vec<_>>()
	});
	let mut matrix = Symmetric::zero(anchors.len());

	for (row, (values, anchor)) in rows.iter().zip(anchors).enumerate() {
		matrix.add(row, row, anchor.doubt);

		for (column, &value) in values.iter().enumerate().skip(row) {
			matrix.add(row, column, value);
		}
	}

	let factor = matrix.factor()?;
	let weights = [0, 1, 2].map(|axis| {
		let right: Vec<_> = anchors.iter().map(|anchor| anchor.way[axis]).collect();
		factor.solve(&right)
	});
	let sources: Vec<_> = anchors
		.iter()
		.enumerate()
		.map(|(at, anchor)| {
			let way = DVec3::from_array([0, 1, 2].map(|axis| weights[axis][at]));
			(points[anchor.point], way * freedoms[anchor.point])
		})
		.collect();
	Some(spread::count(points.len(), |point| {
		if freedoms[point] == 0. {
			return DVec3::ZERO;
		}

		let sum = sources.iter().fold(DVec3::ZERO, |sum, &(from, way)| {
			sum + way * between(points[point], from)
		});
		sum * freedoms[point]
	}))
}

fn unknown(basis: &Basis, field: &str, name: &str) -> Failure {
	Failure::new(
		Code::UnknownReference,
		format!("`{field}` names `{name}`, which is not a region of the basis"),
		"name a region that the basis holds",
	)
	.field(field)
	.allowed(json!(basis.regions.keys().collect::<Vec<_>>()))
}

/// Refuses a warp that names a region which the basis does not have.
pub fn check(basis: &Basis, warp: &Warp) -> Result<()> {
	let pins = warp.pins.iter().enumerate();
	let pins = pins.map(|(index, name)| (format!("pins[{index}]"), name));
	let limits = warp.region_max_mm.keys();
	let mut named = pins.chain(limits.map(|name| (format!("regionMaxMm.{name}"), name)));

	match named.find(|(_, name)| !basis.regions.contains_key(*name)) {
		Some((field, name)) => Err(unknown(basis, &field, name)),
		None => Ok(()),
	}
}

// How far each point may move, in metres. A region's own limit stands inside it, and no
// limit changes faster along the surface than `EASE`, so that none leaves a crease.
fn limits(basis: &Basis, warp: &Warp, roads: &Roads) -> Vec<f64> {
	let mut own = vec![f64::INFINITY; basis.points.len()];

	for (name, &limit) in &warp.region_max_mm {
		for point in members(basis, name) {
			own[point] = own[point].min(limit / MM);
		}
	}

	for limit in &mut own {
		if limit.is_infinite() {
			*limit = warp.max_mm / MM;
		}
	}

	roads.eased(own, EASE)
}

/// The fitted shape with what was left over taken up, and what that took.
pub fn apply(
	basis: &Basis,
	traces: &Traces,
	fit: &Fit,
	warp: &Warp,
	solved: &Solved,
) -> Result<(Vec<DVec3>, Warped)> {
	check(basis, warp)?;
	let Field::Biharmonic = warp.field;
	let fitted = basis.shape(&solved.amounts);
	let mut watches = fit::watches(basis, traces, fit);

	for (watch, lens) in watches.iter_mut().zip(&solved.lenses) {
		watch.lens = *lens;
	}

	let roads = Roads::of(basis, &fitted);
	let length = warp.spread_mm / MM;
	let mut from_pins = vec![f64::INFINITY; fitted.len()];

	for point in warp.pins.iter().flat_map(|name| members(basis, name)) {
		from_pins[point] = 0.;
	}

	let pinned_points = from_pins.iter().filter(|&&distance| distance == 0.).count();
	let freedoms: Vec<_> = roads
		.eased(from_pins, 1.)
		.into_iter()
		.map(|distance| freedom(distance, length))
		.collect();
	let anchors = merged(pulls(basis, &fitted, &mut watches), &freedoms);
	let moves = field(&fitted, &anchors, &freedoms, length).ok_or_else(|| {
		Failure::new(
			Code::InvalidGeometry,
			"the pulls of the warp do not decide a move",
			"set a larger `spreadMm`",
		)
	})?;
	let limits = limits(basis, warp, &roads);
	let warped: Vec<_> = spread::count(fitted.len(), |point| {
		let way = moves[point];
		let length = way.length();

		if length == 0. {
			return fitted[point];
		}

		fitted[point] + way * (softened(length, limits[point]) / length)
	});
	let report = measure(
		basis,
		warp,
		&fitted,
		&warped,
		fit::report(basis, &warped, &watches, traces, fit),
	);
	Ok((
		warped,
		Warped {
			anchors: anchors.len(),
			pinned_points,
			..report
		},
	))
}

// Measured on the numbers that the file will hold, and not on what the warp meant to do.
fn measure(
	basis: &Basis,
	warp: &Warp,
	fitted: &[DVec3],
	warped: &[DVec3],
	report: Report,
) -> Warped {
	let moved = |point: usize| {
		let [before, after] = [fitted, warped].map(|points| points[point].as_vec3().as_dvec3());
		(after - before).length()
	};
	let farthest = |points: &mut dyn Iterator<Item = usize>| points.map(moved).fold(0., f64::max);
	let named = warp.pins.iter().chain(warp.region_max_mm.keys());
	Warped {
		anchors: 0,
		pinned_points: 0,
		pin_drift_m: farthest(&mut warp.pins.iter().flat_map(|name| members(basis, name))),
		max_move_mm: MM * farthest(&mut (0..fitted.len())),
		regions: named
			.map(|name| {
				let allowed_mm = if warp.pins.contains(name) {
					0.
				} else {
					warp.region_max_mm[name]
				};
				let moved = Moved {
					max_move_mm: MM * farthest(&mut members(basis, name)),
					allowed_mm,
				};
				(name.clone(), moved)
			})
			.collect(),
		report,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	// K₁ from tables: 9.853844 at 0.1, 0.6019072 at 1, 0.1398659 at 2, 0.0040446 at 5.
	#[test]
	fn a_pull_is_the_bessel_function_it_says() {
		for (s, bessel) in [
			(0.1, 9.853_844_8),
			(1., 0.601_907_23),
			(2., 0.139_865_88),
			(5., 0.004_044_613),
		] {
			assert!((pull(s) - s * bessel).abs() < 1e-6, "{s}: {}", pull(s));
		}

		assert_eq!(pull(0.), 1.);
		assert!((pull(1e-6) - 1.).abs() < 1e-6);
		assert!((pull(2.) - pull(2. + 1e-12)).abs() < 1e-6);
	}

	#[test]
	fn a_length_stays_under_its_limit() {
		assert!((softened(0.001, 0.006) - 0.001).abs() < 1e-6);

		for length in [0.006, 0.1, 1e6] {
			assert!(softened(length, 0.006) < 0.006);
		}

		assert_eq!(
			[freedom(0., 1.), freedom(1., 1.), freedom(9., 1.)],
			[0., 1., 1.]
		);
	}
}
