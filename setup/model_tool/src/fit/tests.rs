//! A fit held to a sitter whose numbers are known, and traces that must be refused.
use super::*;
use crate::{
	recipe::{Op, Recipe, Warp},
	sitter::{AMOUNTS, FULL, SMALL, Sitter},
	warp::{self, Warped},
};

const RECIPE: &str = include_str!("../../recipes/clay_portrait/recipe.json");
/// What no fit may miss: the gates of the design, in percent of hairline to chin.
const DESIGN_MARKS: f64 = 2.;
const DESIGN_IOU: f64 = 0.96;
/// What this sitter, whose traces are a quarter of a pixel off, leaves room for.
const MARKS: f64 = 0.5;
const IOU: f64 = 0.985;

struct Session {
	sitter: Sitter,
	basis: Basis,
	fit: Fit,
	warp: Warp,
}

impl Session {
	fn of(size: [usize; 2]) -> Self {
		let sitter = Sitter::of(size).expect("a sitter");
		let recipe = Recipe::parse(RECIPE).expect("a valid recipe");
		let [Op::Fit(fit), Op::Warp(warp)] = [0, 1].map(|step| recipe.steps[step].op.clone())
		else {
			panic!("a fit and then a warp");
		};
		Self {
			basis: Basis::read(&sitter.parts.to_bytes()).expect("a basis"),
			sitter,
			fit,
			warp,
		}
	}

	fn solve(&self) -> Solved {
		solve(&self.basis, &self.sitter.traces, &self.fit).expect("a fit")
	}

	fn warp(&self, warp: &Warp, solved: &Solved) -> (Vec<DVec3>, Warped) {
		warp::apply(&self.basis, &self.sitter.traces, &self.fit, warp, solved).expect("a warp")
	}

	fn refused(&self) -> Failure {
		let failure =
			solve(&self.basis, &self.sitter.traces, &self.fit).expect_err("must be refused");
		println!("{}", serde_json::to_string_pretty(&failure).expect("JSON"));
		failure
	}

	/// How far the distances between marks are from the true ones, as a share of the span.
	/// They do not depend on where a fit puts the head or which way it faces.
	fn distance_error(&self, points: &[DVec3]) -> f64 {
		let between =
			|points: &[DVec3], a: u32, b: u32| (points[a as usize] - points[b as usize]).length();
		let marks = &self.basis.marks;
		let (mut sum, mut count) = (0., 0.);

		for (index, &a) in marks.iter().enumerate() {
			for &b in &marks[index + 1..] {
				sum += (between(points, a, b) - between(&self.sitter.truth, a, b)).abs();
				count += 1.;
			}
		}

		sum / count / self.basis.span_of(&self.sitter.truth)
	}
}

fn held_to(stage: &str, report: &Report) {
	for (kind, seen) in report
		.views
		.iter()
		.map(|seen| ("fitted", seen))
		.chain(report.held_out.iter().map(|seen| ("held out", seen)))
	{
		let (marks, outline) = (seen.mark_error_percent, seen.outline_error_percent);
		println!(
			"{stage}, {kind} {}: {} marks, mean {:.4}% rms {:.4}% max {:.4}%; outline mean \
			 {:.4}% max {:.4}%; IoU {:.5}; turned {:.2} degrees",
			seen.view,
			seen.marks,
			marks.mean,
			marks.rms,
			marks.max,
			outline.mean,
			outline.max,
			seen.iou,
			seen.camera.turned_deg
		);
		const { assert!(MARKS < DESIGN_MARKS && IOU > DESIGN_IOU) };
		assert!(marks.mean < MARKS, "{stage} {}: {marks:?}", seen.view);
		assert!(seen.iou >= IOU, "{stage} {}: {}", seen.view, seen.iou);
	}
}

// The held-out view sees the other cheek, which no fitted view shows from there.
#[test]
fn a_known_sitter_is_found_and_a_fourth_view_agrees() {
	for size in [SMALL, FULL] {
		let session = Session::of(size);
		let Session { basis, warp, .. } = &session;
		println!("{} points", basis.points.len());
		let neutral = Solved {
			amounts: vec![0.; AMOUNTS.len()],
			..session.solve()
		};
		let solved = session.solve();
		assert_eq!(
			[solved.report.views.len(), solved.report.held_out.len()],
			[3, 1]
		);
		held_to("fit", &solved.report);
		let fitted = basis.shape(&solved.amounts);
		let (points, warped) = session.warp(warp, &solved);
		held_to("warp", &warped.report);
		let [before, after, last] = [&basis.shape(&neutral.amounts), &fitted, &points]
			.map(|points| 100. * session.distance_error(points));
		println!("distances between marks: neutral {before:.3}%, fit {after:.3}%, warp {last:.3}%");
		assert!(
			before > 1.,
			"the neutral head must not be the answer already"
		);
		assert!(after < 0.3 && last < 0.15 && last < after);

		for (found, truth) in [(&solved.report, &warped.report)]
			.into_iter()
			.flat_map(|(fit, warp)| fit.views.iter().zip(&warp.views))
		{
			assert!(
				truth.mark_error_percent.rms < found.mark_error_percent.rms,
				"the warp takes up what the fit leaves in `{}`",
				found.view
			);
		}

		assert_eq!(warped.pin_drift_m, 0.);
		assert!(warped.pinned_points > basis.points.len() / 5);
		assert!(warped.max_move_mm > 1. && warped.max_move_mm <= warp.max_mm);
		let mesh = basis.mesh(&points).expect("a sound surface");
		crate::verify::check_tangent_frames(&mesh, 0.).expect("sound tangents");
	}
}

// A view that is held out is measured and never listened to.
#[test]
fn a_held_out_view_moves_nothing() {
	let mut session = Session::of(SMALL);
	let before = session.solve();

	for outline in &mut session.sitter.traces.held_out[0].outline_px {
		outline[0] = 800. + (outline[0] - 800.) * 1.3;
	}

	let after = session.solve();
	assert_eq!(before.amounts, after.amounts);
	assert_eq!(before.lenses, after.lenses);
	assert!(after.report.held_out[0].iou < before.report.held_out[0].iou - 0.1);
}

#[test]
fn swapped_cameras_are_refused_and_named() {
	type Swap = fn(&mut [View]);
	let cameras: Swap = |views| {
		let camera = views[0].camera;
		views[0].camera = views[2].camera;
		views[2].camera = camera;
	};
	let marks: Swap = |views| {
		let (front, rest) = views.split_at_mut(1);
		std::mem::swap(&mut front[0].marks_px, &mut rest[0].marks_px);
		std::mem::swap(&mut front[0].outline_px, &mut rest[0].outline_px);
	};

	for (swap, pair) in [
		(cameras, ["front", "profile"]),
		(marks, ["front", "threeQuarter"]),
	] {
		let mut session = Session::of(SMALL);
		swap(&mut session.sitter.traces.views);
		let failure = session.refused();
		let detail = failure.detail();
		assert_eq!(detail.code, Code::SwappedCamera, "{failure}");
		let measured = detail.measured.as_ref().expect("numbers");
		let mut named: Vec<_> = (0..2)
			.map(|view| measured["views"][view].as_str().expect("a name"))
			.collect();
		named.sort_unstable();
		assert_eq!(named, pair);

		for view in 0..2 {
			let miss = |camera: &str| measured[camera][view].as_f64().expect("a number");
			assert!(miss("otherCameraMissPercent") < 0.5 * miss("ownCameraMissPercent"));
		}

		// Two swaps are none.
		swap(&mut session.sitter.traces.views);
		session.solve();
	}
}

#[test]
fn a_view_of_something_else_is_refused() {
	let mirrored = |view: &mut View| {
		for mark in view.marks_px.iter_mut().flatten() {
			mark[0] = 1600. - mark[0];
		}

		for place in &mut view.outline_px {
			place[0] = 1600. - place[0];
		}
	};

	for (index, name) in [(1, "threeQuarter"), (2, "profile")] {
		let mut session = Session::of(SMALL);
		mirrored(&mut session.sitter.traces.views[index]);
		let failure = session.refused();
		let detail = failure.detail();
		assert_eq!(detail.code, Code::InconsistentViews, "{failure}");
		let measured = detail.measured.as_ref().expect("numbers");
		assert_eq!(measured["views"][0], name);
	}

	// Marks in another order than the basis lists them.
	let mut session = Session::of(SMALL);
	session.sitter.traces.views[0].marks_px.reverse();
	assert_eq!(session.refused().detail().code, Code::InconsistentViews);
}

#[test]
fn no_mode_leaves_its_limit() {
	let mut session = Session::of(SMALL);
	session.fit.max_sigma = 1.;
	let solved = session.solve();
	assert!(solved.amounts.iter().all(|amount| amount.abs() <= 1.));
	assert!(
		solved
			.amounts
			.iter()
			.filter(|amount| amount.abs() == 1.)
			.count() >= 3
	);
}

#[test]
fn a_warp_keeps_to_its_limits_and_its_pins() {
	let session = Session::of(SMALL);
	let solved = session.solve();
	let fitted = session.basis.shape(&solved.amounts);

	for (max_mm, nose_mm) in [(0.5, 0.1), (0.3, 0.9)] {
		let warp = Warp {
			max_mm,
			region_max_mm: [("nose".to_owned(), nose_mm)].into(),
			..session.warp.clone()
		};
		let (points, warped) = session.warp(&warp, &solved);
		let nose = &session.basis.regions["nose"];
		assert!(warped.regions["nose"].max_move_mm <= nose_mm);
		assert_eq!(warped.pin_drift_m, 0.);

		for (point, (before, after)) in fitted.iter().zip(&points).enumerate() {
			let limit = if nose.contains(&(point as u32)) {
				nose_mm
			} else {
				max_mm
			};
			assert!(
				(*after - *before).length() * 1000. <= limit,
				"point {point}"
			);
		}

		for name in &warp.pins {
			for &point in &session.basis.regions[name] {
				assert_eq!(fitted[point as usize], points[point as usize], "{name}");
			}
		}
	}

	let warp = Warp {
		pins: vec!["elbow".to_owned()],
		..session.warp.clone()
	};
	let Session {
		basis, sitter, fit, ..
	} = &session;
	let failure = warp::apply(basis, &sitter.traces, fit, &warp, &solved).expect_err("no such pin");
	assert_eq!(failure.detail().code, Code::UnknownReference);
	assert_eq!(failure.detail().field.as_deref(), Some("pins[0]"));
}

// Without pins the very edge of a pull is where a surface would fold first.
#[test]
fn a_warp_dies_away_from_its_anchors() {
	let session = Session::of(SMALL);
	let solved = session.solve();
	let (points, _) = session.warp(&session.warp, &solved);
	let fitted = session.basis.shape(&solved.amounts);
	let moved = |point: usize| (points[point] - fitted[point]).length();
	let middle = session.basis.middle();
	// Above the ears and behind them nothing is traced but the outline.
	let back = (0..points.len())
		.filter(|&point| (fitted[point] - middle).z < -0.05)
		.map(moved)
		.fold(0., f64::max);
	let front = (0..points.len()).map(moved).fold(0., f64::max);
	assert!(back < 0.25 * front, "{back} behind and {front} in front");
}
