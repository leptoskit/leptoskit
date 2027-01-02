//! Finds the shape of a basis, and the cameras, that explain what was traced in several
//! pictures. Each pass moves every camera to where it explains the shape best, and then the
//! shape and the cameras together, which are so few numbers that one small system holds
//! them. The first passes look at the marks alone. The later ones match the outlines too.
//!
//! Errors are shares of the span, the distance between two marks that the basis names.
use crate::{
	basis::Basis,
	dense::Symmetric,
	failure::{Code, Failure, Result},
	lens::{FREEDOMS, Lens},
	outline::{Flat, Match, nearest},
	recipe::Fit,
	spread,
	trace::{Drawn, Traces, View},
};
use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// How well a mark or an outline is taken to be placed, as a share of the span.
const PLACED: f64 = 0.003;
/// What one place on an outline counts beside one mark. There are more of them, and each
/// says something in one direction only.
const OUTLINE_WEIGHT: f64 = 0.5;
/// How well a trace is taken to know its focal length, as a part of it.
const FOCAL_KNOWN: f64 = 0.15;
/// Passes that look at the marks alone.
const OPENING: usize = 3;
/// How far a traced outline may be from the shape's to be matched, as a share of the span:
/// in the first pass that looks, and in any later one at least.
const REACH: [f64; 2] = [0.15, 0.03];
/// What the reach shrinks to with each pass.
const CLOSER: f64 = 0.6;
/// Steps of a camera in the first pass and in each later one.
const CAMERA_STEPS: [usize; 2] = [12, 2];

/// A trace that misses by less than this, from where its camera is said to stand, may be
/// another person's face. One that misses by more may be another camera's picture.
const SUSPECT: f64 = 0.05;
/// Another camera explains a trace when it misses by less than this part of its own.
const BETTER: f64 = 0.5;
/// No shape of a basis is this far from its neutral one in a picture of the right camera.
const FOREIGN: f64 = 0.16;
/// A camera that had to turn further than this is not the one that was declared.
pub const MAX_TURN_DEG: f64 = 20.;
/// Marks that miss by more than this on average after the fit are not of this shape.
pub const MAX_MISS: f64 = 0.05;

/// The freedoms of a camera that may move it along, and no more.
const SLIDE: [bool; FREEDOMS] = [false, false, false, true, true, true, false];
const ALL: [bool; FREEDOMS] = [true; FREEDOMS];

/// A fitted shape: everything that it takes to build it again.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Solved {
	/// Standard deviations of each mode.
	pub amounts: Vec<f64>,
	/// The camera of every fitted view.
	pub lenses: Vec<Lens>,
	pub report: Report,
}

/// How well a shape explains each view.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
	/// The length that every percentage is of.
	pub span_mm: f64,
	pub views: Vec<Seen>,
	/// Views that moved nothing but their own camera.
	pub held_out: Vec<Seen>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
	pub view: String,
	pub marks: usize,
	/// How far visible marks are from their traces, in percent of the span.
	pub mark_error_percent: Error,
	/// How far the traced outline is from that of the shape, in percent of the span.
	pub outline_error_percent: Error,
	/// What both outlines cover, as a part of what either covers.
	pub iou: f64,
	pub camera: Stood,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Error {
	pub mean: f64,
	pub rms: f64,
	pub max: f64,
}

/// Where a camera was found to stand.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stood {
	pub eye_m: [f64; 3],
	pub fov_y_deg: f64,
	pub turned_deg: f64,
}

/// A view while its camera moves.
pub struct Watch<'a> {
	pub view: &'a View,
	pub drawn: Drawn,
	pub declared: Lens,
	pub lens: Lens,
	pub weight: f64,
	pub matches: Vec<Match>,
}

/// One observation: two rows for a mark, one for a place on an outline.
struct Row {
	by_lens: [f64; FREEDOMS],
	by_point: DVec3,
	residual: f64,
	weight: f64,
}

/// The points of one mark or one match, with their shares.
type Held = [(u32, f64); 2];

impl Error {
	fn of(misses: &[f64]) -> Self {
		let count = misses.len().max(1) as f64;
		let sum = |value: fn(f64) -> f64| misses.iter().fold(0., |sum, &miss| sum + value(miss));
		Self {
			mean: 100. * sum(|miss| miss) / count,
			rms: 100. * (sum(|miss| miss * miss) / count).sqrt(),
			max: 100. * misses.iter().copied().fold(0., f64::max),
		}
	}
}

pub fn blend(points: &[DVec3], held: &Held) -> DVec3 {
	let [(first, near), (second, far)] = *held;
	points[first as usize] * near + points[second as usize] * far
}

impl Match {
	pub fn held(&self) -> Held {
		[(self.ends[0], 1. - self.share), (self.ends[1], self.share)]
	}
}

impl<'a> Watch<'a> {
	pub fn new(view: &'a View, distance: f64, middle: DVec3, weight: f64) -> Self {
		let declared = view.camera.lens(distance, middle);
		Self {
			drawn: view.drawn(),
			view,
			declared,
			lens: declared,
			weight,
			matches: Vec::new(),
		}
	}

	/// The span in this picture: what an error is a share of.
	pub fn unit(&self, basis: &Basis, points: &[DVec3]) -> f64 {
		let [first, last] = basis.span.map(|mark| points[basis.marks[mark] as usize]);
		self.lens.focal * (last - first).length() / self.lens.depth(first.midpoint(last)).max(1e-3)
	}

	// Every observation with the points that it is of. `unit` turns shares of the span into
	// the units of the picture.
	fn rows(&self, basis: &Basis, points: &[DVec3], unit: f64, mut each: impl FnMut(Row, &Held)) {
		let trust = self.weight / (PLACED * unit).powi(2);

		for &(mark, place) in &self.drawn.marks {
			let held = [(basis.marks[mark], 1.), (basis.marks[mark], 0.)];
			let Some(seen) = self.lens.see(points[held[0].0 as usize]) else {
				continue;
			};

			for axis in 0..2 {
				let row = Row {
					by_lens: seen.by_lens[axis],
					by_point: seen.by_point[axis],
					residual: place[axis] - seen.place[axis],
					weight: trust,
				};
				each(row, &held);
			}
		}

		for found in &self.matches {
			let held = found.held();
			let Some(seen) = self.lens.see(blend(points, &held)) else {
				continue;
			};
			let out = found.out;
			let [x, y] = seen.by_lens;
			let row = Row {
				by_lens: std::array::from_fn(|freedom| x[freedom] * out.x + y[freedom] * out.y),
				by_point: seen.by_point[0] * out.x + seen.by_point[1] * out.y,
				residual: (found.place - seen.place).dot(out),
				weight: trust * OUTLINE_WEIGHT,
			};
			each(row, &held);
		}
	}

	fn focal_row(&self) -> Row {
		let mut by_lens = [0.; FREEDOMS];
		by_lens[FREEDOMS - 1] = 1.;
		Row {
			by_lens,
			by_point: DVec3::ZERO,
			residual: libm::log(self.declared.focal / self.lens.focal),
			weight: 1. / (FOCAL_KNOWN * FOCAL_KNOWN),
		}
	}

	fn cost(&self, basis: &Basis, points: &[DVec3], unit: f64) -> f64 {
		let prior = self.focal_row();
		let mut cost = prior.weight * prior.residual * prior.residual;
		let mut rows = 0;
		self.rows(basis, points, unit, |row, _| {
			cost += row.weight * row.residual * row.residual;
			rows += 1;
		});

		// A mark behind the eye gives no row, and would otherwise cost nothing.
		if rows == 2 * self.drawn.marks.len() + self.matches.len() {
			cost
		} else {
			f64::INFINITY
		}
	}

	/// Moves the camera, and only its `free` freedoms, to where it explains the points best:
	/// steps of Gauss and Newton, held back when one does not help.
	pub fn refine(
		&mut self,
		basis: &Basis,
		points: &[DVec3],
		free: &[bool; FREEDOMS],
		steps: usize,
	) {
		let unit = self.unit(basis, points);
		let mut cost = self.cost(basis, points, unit);
		let mut damping = 1e-4;

		for _ in 0..steps {
			let mut matrix = Symmetric::zero(FREEDOMS);
			let mut right = [0.; FREEDOMS];
			let mut observe = |row: &Row| {
				let by_lens: [f64; FREEDOMS] =
					std::array::from_fn(|at| if free[at] { row.by_lens[at] } else { 0. });
				matrix.observe(&mut right, &by_lens, row.residual, row.weight);
			};
			self.rows(basis, points, unit, |row, _| observe(&row));
			observe(&self.focal_row());

			for (at, free) in free.iter().enumerate() {
				let diagonal = matrix.at(at, at);
				matrix.add(at, at, if *free { damping * diagonal } else { 1. });
			}

			let Some(factor) = matrix.factor() else {
				return;
			};
			let before = self.lens;
			self.lens = before.stepped(&factor.solve(&right));
			let after = self.cost(basis, points, unit);

			if after < cost {
				cost = after;
				damping *= 0.1;
			} else {
				self.lens = before;
				damping *= 10.;
			}
		}
	}

	fn misses(&self, basis: &Basis, points: &[DVec3]) -> Vec<f64> {
		let unit = self.unit(basis, points);
		let miss = |&(mark, place): &(usize, DVec2)| {
			let found = self.lens.place(points[basis.marks[mark] as usize]);
			found.map_or(f64::INFINITY, |found| (found - place).length() / unit)
		};
		self.drawn.marks.iter().map(miss).collect()
	}

	/// The root mean square of how far the marks are from their traces.
	pub fn miss(&self, basis: &Basis, points: &[DVec3]) -> f64 {
		Error::of(&self.misses(basis, points)).rms / 100.
	}

	/// Pairs each traced place on the outline with the surface.
	pub fn matched(&mut self, basis: &Basis, points: &[DVec3], reach: f64) {
		let reach = reach * self.unit(basis, points);
		let rims = Flat::of(points, &self.lens).map_or_else(Vec::new, |flat| flat.rims(basis));
		let samples = self.drawn.samples.iter();
		self.matches = samples
			.filter_map(|&sample| nearest(&rims, sample, reach))
			.collect();
	}

	/// What this view says of a shape.
	pub fn seen(&self, basis: &Basis, points: &[DVec3]) -> Seen {
		let unit = self.unit(basis, points);
		let (apart, iou) = Flat::of(points, &self.lens).map_or((Vec::new(), 0.), |flat| {
			let rims = flat.rims(basis);
			let samples = self.drawn.samples.iter();
			let apart = samples
				.filter_map(|&sample| nearest(&rims, sample, f64::INFINITY))
				.map(|found| {
					let [near, far] = found.ends.map(|end| flat.places[end as usize]);
					(near.lerp(far, found.share) - found.place).length() / unit
				})
				.collect();
			(apart, flat.overlap(basis, &self.drawn.outline))
		});
		Seen {
			view: self.view.name.clone(),
			marks: self.drawn.marks.len(),
			mark_error_percent: Error::of(&self.misses(basis, points)),
			outline_error_percent: Error::of(&apart),
			iou,
			camera: Stood {
				eye_m: self.lens.eye().to_array(),
				fov_y_deg: 2. * libm::atan(0.5 / self.lens.focal).to_degrees(),
				turned_deg: self.lens.turned_from(&self.declared),
			},
		}
	}
}

/// The fitted views of a trace, each with its weight.
pub fn watches<'a>(basis: &Basis, traces: &'a Traces, fit: &Fit) -> Vec<Watch<'a>> {
	let middle = basis.middle();
	let weight = |index: usize| fit.weights.as_ref().map_or(1., |weights| weights[index]);
	let views = traces.views.iter().enumerate();
	views
		.map(|(index, view)| Watch::new(view, fit.camera_distance_m, middle, weight(index)))
		.collect()
}

/// How a shape looks in the fitted views, whose cameras stand, and in those held out, whose
/// cameras are found from their marks with the shape as it is.
pub fn report(
	basis: &Basis,
	points: &[DVec3],
	watches: &[Watch],
	traces: &Traces,
	fit: &Fit,
) -> Report {
	let middle = basis.middle();
	Report {
		span_mm: basis.span_of(points) * 1000.,
		views: spread::each(watches, |watch| watch.seen(basis, points)),
		held_out: spread::each(&traces.held_out, |view| {
			let mut watch = Watch::new(view, fit.camera_distance_m, middle, 1.);
			watch.refine(basis, points, &ALL, CAMERA_STEPS[0]);
			watch.seen(basis, points)
		}),
	}
}

/// To the hundredth of a percent. What lies past ten spans is only far away.
fn percent(share: f64) -> f64 {
	(share.min(10.) * 10_000.).round() / 100.
}

fn swapped(
	fit: &Fit,
	pair: [usize; 2],
	names: [&str; 2],
	own: [f64; 2],
	other: [f64; 2],
) -> Failure {
	let [own, other] = [own, other].map(|misses| misses.map(percent));
	Failure::new(
		Code::SwappedCamera,
		format!(
			"the camera of view `{0}` explains the marks of view `{1}` better than its own: \
			 they miss by {2}% of the span from there, and by {3}% from where `{1}` is said to \
			 be seen",
			names[1], names[0], other[0], own[0]
		),
		format!(
			"give views `{}` and `{}` each other's `camera`, or each other's `marksPx` and \
			 `outlinePx`: one of the two was swapped",
			names[0], names[1]
		),
	)
	.field(format!("inputs.{}.views[{}].camera", fit.views, pair[0]))
	.measured(json!({
		"views": names, "ownCameraMissPercent": own, "otherCameraMissPercent": other
	}))
	.allowed(json!([0, percent(SUSPECT)]))
}

fn inconsistent(fit: &Fit, watches: &[Watch], worst: usize, misses: &[f64], why: &str) -> Failure {
	let name = |index: usize| watches[index].view.name.as_str();
	let others = (0..watches.len()).filter(|&index| index != worst);
	let best = others
		.min_by(|&a, &b| misses[a].total_cmp(&misses[b]))
		.unwrap_or(worst);
	Failure::new(
		Code::InconsistentViews,
		format!(
			"views `{}` and `{}` do not show one shape: {why}",
			name(worst),
			name(best)
		),
		format!(
			"check that `{}` is traced from the side its `yawDeg` says, is not mirrored, and \
			 lists its marks in the order of the basis",
			name(worst)
		),
	)
	.field(format!("inputs.{}.views[{worst}]", fit.views))
	.measured(json!({
		"views": [name(worst), name(best)],
		"missPercent": [percent(misses[worst]), percent(misses[best])],
		"turnedDeg": watches[worst].lens.turned_from(&watches[worst].declared),
	}))
}

fn worst(misses: &[f64]) -> usize {
	(0..misses.len())
		.max_by(|&a, &b| misses[a].total_cmp(&misses[b]))
		.unwrap_or(0)
}

// Holds every trace against every declared camera, with the neutral shape and the camera
// free to slide but not to turn. A fit would turn a swapped camera all the way to the other
// side and bend the shape to make up for the rest, and nothing afterwards would show it.
fn assigned(basis: &Basis, watches: &[Watch], fit: &Fit) -> Result<()> {
	let count = watches.len();
	let pairs: Vec<_> = (0..count * count)
		.map(|pair| [pair / count, pair % count])
		.collect();
	let misses = spread::each(&pairs, |&[trace, camera]| {
		let declared = watches[camera].declared;
		let mut watch = Watch {
			view: watches[trace].view,
			drawn: watches[trace].drawn.clone(),
			declared,
			lens: declared,
			weight: 1.,
			matches: Vec::new(),
		};
		watch.refine(basis, &basis.points, &SLIDE, CAMERA_STEPS[0]);
		watch.miss(basis, &basis.points)
	});
	let miss = |trace: usize, camera: usize| misses[trace * count + camera];
	let own: Vec<_> = (0..count).map(|view| miss(view, view)).collect();
	let first = worst(&own);

	if own[first] <= SUSPECT {
		return Ok(());
	}

	let elsewhere: Vec<_> = (0..count).map(|camera| miss(first, camera)).collect();
	let mut others = (0..count).filter(|&camera| camera != first);
	let better = others.find(|&camera| {
		elsewhere[camera] < BETTER * own[first]
			&& elsewhere.iter().all(|&other| other >= elsewhere[camera])
	});

	if let Some(second) = better {
		return Err(swapped(
			fit,
			[first, second],
			[first, second].map(|view| watches[view].view.name.as_str()),
			[own[first], own[second]],
			[miss(first, second), miss(second, first)],
		));
	}

	if own[first] <= FOREIGN {
		return Ok(());
	}

	let why = format!(
		"from where its camera is said to stand, the marks of the first miss the neutral shape by \
		 {}% of the span",
		percent(own[first])
	);
	Err(inconsistent(fit, watches, first, &own, &why))
}

// The system of one view: the modes, then the camera.
fn system(basis: &Basis, points: &[DVec3], watch: &Watch) -> (Symmetric, Vec<f64>) {
	let modes = basis.modes.len();
	let mut matrix = Symmetric::zero(modes + FREEDOMS);
	let mut right = vec![0.; modes + FREEDOMS];
	let mut line = vec![0.; modes + FREEDOMS];
	let unit = watch.unit(basis, points);
	let mut observe = |row: Row, held: &Held| {
		for (cell, mode) in line.iter_mut().zip(&basis.modes) {
			*cell = row.by_point.dot(blend(mode, held));
		}

		line[modes..].copy_from_slice(&row.by_lens);
		matrix.observe(&mut right, &line, row.residual, row.weight);
	};
	watch.rows(basis, points, unit, &mut observe);
	observe(watch.focal_row(), &[(0, 0.); 2]);
	(matrix, right)
}

// The steps that fit best while no mode leaves its limit. A mode that would is set on the
// limit, and the rest are solved again around it.
fn bounded(matrix: &Symmetric, right: &[f64], amounts: &[f64], limit: f64) -> Option<Vec<f64>> {
	let size = matrix.size();
	let mut fixed: Vec<Option<f64>> = vec![None; size];

	loop {
		let mut free = Symmetric::zero(size);
		let mut goal = vec![0.; size];

		for row in 0..size {
			if let Some(step) = fixed[row] {
				free.add(row, row, 1.);
				goal[row] = step;
				continue;
			}

			goal[row] = right[row];

			for (column, held) in fixed.iter().enumerate() {
				match *held {
					Some(step) => goal[row] -= matrix.at(row, column) * step,
					None if column >= row => free.add(row, column, matrix.at(row, column)),
					None => {}
				}
			}
		}

		let steps = free.factor()?.solve(&goal);
		let mut held = false;

		for (mode, &amount) in amounts.iter().enumerate() {
			if fixed[mode].is_none() && (amount + steps[mode]).abs() > limit {
				fixed[mode] = Some(limit.copysign(amount + steps[mode]) - amount);
				held = true;
			}
		}

		if !held {
			return Some(steps);
		}
	}
}

// One step of the shape and every camera together.
fn together(
	basis: &Basis,
	points: &[DVec3],
	watches: &mut [Watch],
	amounts: &mut [f64],
	limit: f64,
) -> Option<()> {
	let modes = amounts.len();
	let size = modes + FREEDOMS * watches.len();
	let mut matrix = Symmetric::zero(size);
	let mut right = vec![0.; size];
	let systems = spread::each(watches, |watch| system(basis, points, watch));

	// A shape is as likely as its modes are near the neutral one.
	for (mode, &amount) in amounts.iter().enumerate() {
		matrix.add(mode, mode, 1.);
		right[mode] -= amount;
	}

	for (view, (part, side)) in systems.iter().enumerate() {
		let at = |index: usize| {
			if index < modes {
				index
			} else {
				index + FREEDOMS * view
			}
		};

		for row in 0..part.size() {
			right[at(row)] += side[row];

			for column in row..part.size() {
				matrix.add(at(row), at(column), part.at(row, column));
			}
		}
	}

	let steps = bounded(&matrix, &right, amounts, limit)?;

	for (amount, step) in amounts.iter_mut().zip(&steps) {
		*amount = (*amount + step).clamp(-limit, limit);
	}

	for (watch, step) in watches
		.iter_mut()
		.zip(steps[modes..].as_chunks::<FREEDOMS>().0)
	{
		watch.lens = watch.lens.stepped(step);
	}

	Some(())
}

fn astray(fit: &Fit) -> Failure {
	Failure::new(
		Code::InconsistentViews,
		"the traces do not decide a shape and its cameras",
		"trace more marks that are spread over each view",
	)
	.field(format!("inputs.{}.views", fit.views))
}

/// Fits the basis to the traces. Refuses traces whose cameras were swapped, or that are of
/// something else, before and after.
pub fn solve(basis: &Basis, traces: &Traces, fit: &Fit) -> Result<Solved> {
	let mut watches = watches(basis, traces, fit);
	assigned(basis, &watches, fit)?;
	let mut amounts = vec![0.; basis.modes.len()];
	let opening = OPENING.min(fit.iterations / 2);
	let mut reach = REACH[0];

	for pass in 0..fit.iterations {
		let points = basis.shape(&amounts);
		let steps = CAMERA_STEPS[usize::from(pass > 0)];
		let look = pass >= opening;
		watches = spread::each(&watches, |watch| {
			let mut watch = Watch {
				view: watch.view,
				drawn: watch.drawn.clone(),
				matches: Vec::new(),
				..*watch
			};

			if look {
				watch.matched(basis, &points, reach);
			}

			watch.refine(basis, &points, &ALL, steps);
			watch
		});
		together(basis, &points, &mut watches, &mut amounts, fit.max_sigma)
			.ok_or_else(|| astray(fit))?;

		if look {
			reach = (reach * CLOSER).max(REACH[1]);
		}
	}

	let points = basis.shape(&amounts);
	let misses: Vec<_> = watches
		.iter()
		.map(|watch| watch.miss(basis, &points))
		.collect();
	let first = worst(&misses);
	let turned = watches
		.iter()
		.position(|watch| watch.lens.turned_from(&watch.declared) > MAX_TURN_DEG);

	if let Some(view) = turned {
		let why = format!("the camera of the first had to turn more than {MAX_TURN_DEG} degrees");
		return Err(inconsistent(fit, &watches, view, &misses, &why));
	}

	if misses[first] > MAX_MISS {
		let why = format!(
			"the marks of the first miss by {}% of the span after the fit",
			percent(misses[first])
		);
		return Err(inconsistent(fit, &watches, first, &misses, &why));
	}

	Ok(Solved {
		lenses: watches.iter().map(|watch| watch.lens).collect(),
		report: report(basis, &points, &watches, traces, fit),
		amounts,
	})
}

#[cfg(test)]
mod tests;
