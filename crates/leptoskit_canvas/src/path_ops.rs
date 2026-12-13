//! Path geometry operations: bounds, arc-length measurement, trimming,
//! dashing, Ramer-Douglas-Peucker simplification, affine transforms, exact
//! point-in-path hit testing, contour offsetting, boolean operations, and
//! Apple-style continuous-curvature squircles.

use std::f32::consts::TAU;

use crate::model::Affine;
use crate::model::FillRule;
use crate::model::Path;
use crate::model::PathCommand;
use crate::model::Point;
use crate::model::Rect;

/// Boolean combination of two closed paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum PathBooleanOp {
	/// Area covered by either path (`A ∪ B`).
	Union,
	/// Area covered by both paths (`A ∩ B`).
	Intersection,
	/// Area covered by `A` but not `B` (`A \ B`).
	Difference,
	/// Area covered by exactly one of `A` or `B` (`A ⊕ B`).
	Xor,
}

#[derive(Clone, Debug)]
struct Subpath {
	points: Vec<Point>,
	closed: bool,
}

fn dist(a: Point, b: Point) -> f32 {
	(b.x - a.x).hypot(b.y - a.y)
}

fn lerp_point(a: Point, b: Point, t: f32) -> Point {
	Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn flatten_quad(p0: Point, p1: Point, p2: Point, tol: f32, out: &mut Vec<Point>) {
	// Distance from control point to midpoint of chord bounds curve flatness.
	let mx = f32::midpoint(p0.x, p2.x);
	let my = f32::midpoint(p0.y, p2.y);
	let d = (p1.x - mx).hypot(p1.y - my);
	let steps = ((d / tol.max(1e-3)).sqrt().ceil() as usize).clamp(1, 64);

	for i in 1..=steps {
		let t = i as f32 / steps as f32;
		let u = 1.0 - t;
		out.push(Point::new(
			u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x,
			u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y,
		));
	}
}

fn flatten_cubic(p0: Point, p1: Point, p2: Point, p3: Point, tol: f32, out: &mut Vec<Point>) {
	let d1 = (p1.x - lerp_point(p0, p3, 1.0 / 3.0).x).hypot(p1.y - lerp_point(p0, p3, 1.0 / 3.0).y);
	let d2 = (p2.x - lerp_point(p0, p3, 2.0 / 3.0).x).hypot(p2.y - lerp_point(p0, p3, 2.0 / 3.0).y);
	let steps = (((d1.max(d2) * 1.5) / tol.max(1e-3)).sqrt().ceil() as usize).clamp(1, 96);

	for i in 1..=steps {
		let t = i as f32 / steps as f32;
		let u = 1.0 - t;
		let u2 = u * u;
		let t2 = t * t;

		out.push(Point::new(
			u2 * u * p0.x + 3.0 * u2 * t * p1.x + 3.0 * u * t2 * p2.x + t2 * t * p3.x,
			u2 * u * p0.y + 3.0 * u2 * t * p1.y + 3.0 * u * t2 * p2.y + t2 * t * p3.y,
		));
	}
}

fn flatten_subpaths(path: &Path, tol: f32) -> Vec<Subpath> {
	let mut subpaths = Vec::new();
	let mut current: Vec<Point> = Vec::new();
	let mut start = Point::new(0.0, 0.0);
	let mut cursor = start;

	for &cmd in &path.commands {
		match cmd {
			PathCommand::MoveTo(p) => {
				if current.len() >= 2 {
					subpaths.push(Subpath {
						points: std::mem::take(&mut current),
						closed: false,
					});
				} else {
					current.clear();
				}

				start = p;
				cursor = p;
				current.push(p);
			}
			PathCommand::LineTo(p) => {
				if current.is_empty() {
					current.push(start);
				}

				current.push(p);
				cursor = p;
			}
			PathCommand::QuadTo(c, p) => {
				if current.is_empty() {
					current.push(start);
					cursor = start;
				}

				flatten_quad(cursor, c, p, tol, &mut current);
				cursor = p;
			}
			PathCommand::CubicTo(c1, c2, p) => {
				if current.is_empty() {
					current.push(start);
					cursor = start;
				}

				flatten_cubic(cursor, c1, c2, p, tol, &mut current);
				cursor = p;
			}
			PathCommand::Close => {
				if !current.is_empty() {
					if dist(cursor, start) > 1e-5 {
						current.push(start);
					}

					if current.len() >= 2 {
						subpaths.push(Subpath {
							points: std::mem::take(&mut current),
							closed: true,
						});
					} else {
						current.clear();
					}

					cursor = start;
				}
			}
		}
	}

	if current.len() >= 2 {
		subpaths.push(Subpath {
			points: current,
			closed: false,
		});
	}

	subpaths
}

fn subpaths_to_path(subpaths: &[Subpath]) -> Path {
	let mut path = Path::new();

	for sub in subpaths {
		let Some(&first) = sub.points.first() else {
			continue;
		};
		path = path.move_to(first.x, first.y);
		let end_len = if sub.closed
			&& sub.points.len() >= 2
			&& dist(*sub.points.last().unwrap_or(&first), first) < 1e-4
		{
			sub.points.len() - 1
		} else {
			sub.points.len()
		};

		for &pt in &sub.points[1..end_len] {
			path = path.line_to(pt.x, pt.y);
		}

		if sub.closed {
			path = path.close();
		}
	}

	path
}

fn rdp(points: &[Point], tol: f32, out: &mut Vec<Point>) {
	if points.len() <= 2 {
		if let Some(&last) = points.last() {
			out.push(last);
		}

		return;
	}

	let a = points[0];
	let b = points[points.len() - 1];
	let dx = b.x - a.x;
	let dy = b.y - a.y;

	let len_sq = dx * dx + dy * dy;

	let mut max_dist = 0.0_f32;
	let mut split = 0;

	for (i, &p) in points.iter().enumerate().take(points.len() - 1).skip(1) {
		let d = if len_sq <= 1e-12 {
			dist(a, p)
		} else {
			((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / len_sq.sqrt()
		};

		if d > max_dist {
			max_dist = d;
			split = i;
		}
	}

	if max_dist > tol {
		rdp(&points[..=split], tol, out);
		rdp(&points[split..], tol, out);
	} else {
		out.push(b);
	}
}

fn point_in_subpaths(subpaths: &[Subpath], p: Point, rule: FillRule) -> bool {
	let mut winding = 0_i32;

	for sub in subpaths {
		if sub.points.len() < 2 {
			continue;
		}

		let count = sub.points.len();

		for i in 0..count {
			let a = sub.points[i];
			let b = if i + 1 < count {
				sub.points[i + 1]
			} else if sub.closed {
				sub.points[0]
			} else {
				continue;
			};

			if a.y <= p.y {
				if b.y > p.y && ((b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y)) > 0.0 {
					winding += 1;
				}
			} else if b.y <= p.y && ((b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y)) < 0.0 {
				winding -= 1;
			}
		}
	}

	match rule {
		FillRule::NonZero => winding != 0,
		FillRule::EvenOdd => winding.rem_euclid(2) != 0,
	}
}

/// Signed area (positive for clockwise in y-down screen coordinates).
fn signed_area(pts: &[Point]) -> f32 {
	let n = pts.len();

	if n < 3 {
		return 0.0;
	}

	let mut area = 0.0;

	for i in 0..n {
		let a = pts[i];
		let b = pts[(i + 1) % n];
		area += a.x * b.y - b.x * a.y;
	}

	area * 0.5
}

fn offset_ring(ring: &[Point], delta: f32) -> Vec<Point> {
	let mut pts: Vec<Point> = ring.to_vec();

	if pts.len() >= 2 && dist(pts[0], pts[pts.len() - 1]) < 1e-4 {
		pts.pop();
	}

	let n = pts.len();

	if n < 3 || delta.abs() < 1e-6 {
		return pts;
	}

	// Orient outward normal according to winding so positive delta always expands.
	let sign = if signed_area(&pts) >= 0.0 { 1.0 } else { -1.0 };
	let mut out = Vec::with_capacity(n);

	for i in 0..n {
		let prev = pts[(i + n - 1) % n];
		let curr = pts[i];
		let next = pts[(i + 1) % n];
		let e1 = Point::new(curr.x - prev.x, curr.y - prev.y);
		let e2 = Point::new(next.x - curr.x, next.y - curr.y);
		let l1 = e1.x.hypot(e1.y);
		let l2 = e2.x.hypot(e2.y);

		if l1 < 1e-6 || l2 < 1e-6 {
			out.push(curr);
			continue;
		}

		// Outward unit normals for y-down clockwise ring: (ey, -ex).
		let n1 = Point::new(sign * e1.y / l1, -sign * e1.x / l1);
		let n2 = Point::new(sign * e2.y / l2, -sign * e2.x / l2);
		let bx = n1.x + n2.x;
		let by = n1.y + n2.y;
		let b_len_sq = bx * bx + by * by;

		if b_len_sq < 1e-5 {
			out.push(Point::new(curr.x + n1.x * delta, curr.y + n1.y * delta));
		} else {
			let denom = (1.0 + n1.x * n2.x + n1.y * n2.y).max(0.25);
			let scale = (delta / denom).clamp(-delta.abs() * 4.0, delta.abs() * 4.0);
			out.push(Point::new(curr.x + bx * scale, curr.y + by * scale));
		}
	}

	out
}

/// Computes all intersection parameters `t ∈ (0, 1)` along segment `a0..a1`
/// against segment `b0..b1`.
fn segment_intersection_t(a0: Point, a1: Point, b0: Point, b1: Point) -> Option<f32> {
	let dax = a1.x - a0.x;
	let day = a1.y - a0.y;
	let dbx = b1.x - b0.x;
	let dby = b1.y - b0.y;
	let denom = dax * dby - day * dbx;

	if denom.abs() < 1e-7 {
		return None;
	}

	let dx = b0.x - a0.x;

	let dy = b0.y - a0.y;
	let t = (dx * dby - dy * dbx) / denom;
	let u = (dx * day - dy * dax) / denom;

	if t > 1e-5 && t < 1.0 - 1e-5 && (-1e-5..=1.0 + 1e-5).contains(&u) {
		Some(t)
	} else {
		None
	}
}

fn collect_edges(subpaths: &[Subpath]) -> Vec<(Point, Point)> {
	let mut edges = Vec::new();

	for sub in subpaths {
		if sub.points.len() < 2 {
			continue;
		}

		for i in 0..sub.points.len() - 1 {
			let a = sub.points[i];
			let b = sub.points[i + 1];

			if dist(a, b) > 1e-5 {
				edges.push((a, b));
			}
		}

		if sub.closed {
			let a = sub.points[sub.points.len() - 1];
			let b = sub.points[0];

			if dist(a, b) > 1e-5 {
				edges.push((a, b));
			}
		}
	}

	edges
}

fn split_and_classify(
	source_edges: &[(Point, Point)],
	other_edges: &[(Point, Point)],
	other_subpaths: &[Subpath],
	keep_inside: bool,
	reverse: bool,
	out: &mut Vec<(Point, Point)>,
) {
	let mut splits = Vec::new();

	for &(a, b) in source_edges {
		splits.clear();
		splits.push(0.0_f32);
		splits.push(1.0_f32);

		for &(c, d) in other_edges {
			if let Some(t) = segment_intersection_t(a, b, c, d) {
				splits.push(t);
			}
		}

		splits.sort_by(f32::total_cmp);

		for pair in splits.windows(2) {
			let t0 = pair[0];
			let t1 = pair[1];

			if t1 - t0 < 1e-5 {
				continue;
			}

			let p0 = lerp_point(a, b, t0);
			let p1 = lerp_point(a, b, t1);
			let mid = lerp_point(p0, p1, 0.5);
			let inside = point_in_subpaths(other_subpaths, mid, FillRule::NonZero);

			if inside == keep_inside {
				if reverse {
					out.push((p1, p0));
				} else {
					out.push((p0, p1));
				}
			}
		}
	}
}

fn chain_edges(mut edges: Vec<(Point, Point)>) -> Path {
	let mut path = Path::new();
	let mut used = vec![false; edges.len()];

	for start_idx in 0..edges.len() {
		if used[start_idx] {
			continue;
		}

		used[start_idx] = true;
		let (first, mut curr) = edges[start_idx];
		path = path.move_to(first.x, first.y).line_to(curr.x, curr.y);

		loop {
			if dist(curr, first) < 1e-2 {
				path = path.close();
				break;
			}

			let mut next_idx = None;
			let mut best_d = 1e-2_f32;

			for (j, &(s, _)) in edges.iter().enumerate() {
				if !used[j] {
					let d = dist(curr, s);

					if d < best_d {
						best_d = d;
						next_idx = Some(j);
					}
				}
			}

			let Some(j) = next_idx else {
				break;
			};
			used[j] = true;
			curr = edges[j].1;

			if dist(curr, first) < 1e-2 {
				path = path.close();
				break;
			}

			path = path.line_to(curr.x, curr.y);
		}
	}

	edges.clear();
	path
}

impl Path {
	/// A continuous-curvature squircle (Apple / Figma smooth rounded rectangle).
	/// `smoothing` runs from `0.0` (standard circular arc corners) to `1.0`
	/// (continuous G2 curvature transition like iOS icons).
	#[must_use]
	pub fn squircle(self, rect: Rect, radius: f32, smoothing: f32) -> Self {
		if rect.width <= 0.0 || rect.height <= 0.0 {
			return self;
		}

		let max_r = rect.width.min(rect.height) * 0.5;
		let r = radius.clamp(0.0, max_r);

		if r <= 1e-4 {
			return self.rect(rect);
		}

		let s = smoothing.clamp(0.0, 1.0);
		// Continuous-curvature corner reach `p` extends along the straight edge
		// up to `min(max_r, r * (1 + 0.52 * s))` while pulling cubic handles
		// tightly along the tangents for smooth curvature ramp-in.
		let p = (r * (1.0 + 0.52 * s)).min(max_r);

		let handle = p * (0.447_715_25 - 0.16 * s);

		let x0 = rect.x;
		let y0 = rect.y;
		let x1 = rect.x + rect.width;
		let y1 = rect.y + rect.height;

		self.move_to(x0 + p, y0)
			.line_to(x1 - p, y0)
			.cubic_to(
				Point::new(x1 - handle, y0),
				Point::new(x1, y0 + handle),
				Point::new(x1, y0 + p),
			)
			.line_to(x1, y1 - p)
			.cubic_to(
				Point::new(x1, y1 - handle),
				Point::new(x1 - handle, y1),
				Point::new(x1 - p, y1),
			)
			.line_to(x0 + p, y1)
			.cubic_to(
				Point::new(x0 + handle, y1),
				Point::new(x0, y1 - handle),
				Point::new(x0, y1 - p),
			)
			.line_to(x0, y0 + p)
			.cubic_to(
				Point::new(x0, y0 + handle),
				Point::new(x0 + handle, y0),
				Point::new(x0 + p, y0),
			)
			.close()
	}

	/// A closed superellipse `|x/rx|^n + |y/ry|^n = 1` (`n = 2` is an ellipse,
	/// `n = 4..5` is a classic Lamé squircle).
	#[must_use]
	pub fn superellipse(mut self, cx: f32, cy: f32, rx: f32, ry: f32, exponent: f32) -> Self {
		if rx <= 0.0 || ry <= 0.0 {
			return self;
		}

		let exp = 2.0 / exponent.clamp(0.5, 32.0);
		const SEGMENTS: usize = 64;

		for i in 0..SEGMENTS {
			let theta = (i as f32 / SEGMENTS as f32) * TAU;
			let (sin, cos) = theta.sin_cos();
			let x = cx + rx * cos.signum() * cos.abs().powf(exp);

			let y = cy + ry * sin.signum() * sin.abs().powf(exp);
			self = if i == 0 {
				self.move_to(x, y)
			} else {
				self.line_to(x, y)
			};
		}

		self.close()
	}

	/// Axis-aligned bounding box around all points of this path, or `None` if
	/// the path has no points.
	#[must_use]
	pub fn bounds(&self) -> Option<Rect> {
		let subpaths = flatten_subpaths(self, 0.5);
		let mut iter = subpaths.iter().flat_map(|s| s.points.iter().copied());
		let first = iter.next()?;
		let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);

		for p in iter {
			min_x = min_x.min(p.x);
			min_y = min_y.min(p.y);
			max_x = max_x.max(p.x);

			max_y = max_y.max(p.y);
		}

		Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
	}

	/// Approximate total arc length of all subpaths in logical points.
	#[must_use]
	pub fn length(&self) -> f32 {
		let subpaths = flatten_subpaths(self, 0.25);
		let mut total = 0.0_f32;

		for sub in &subpaths {
			for pair in sub.points.windows(2) {
				total += dist(pair[0], pair[1]);
			}
		}

		total
	}

	/// Returns the portion of this path between fractional distances `start`
	/// and `end` (in `0.0..=1.0`), useful for animated path reveals.
	#[must_use]
	pub fn trim(&self, start: f32, end: f32) -> Self {
		let s = start.clamp(0.0, 1.0);
		let e = end.clamp(0.0, 1.0);

		if e <= s {
			return Self::new();
		}

		let subpaths = flatten_subpaths(self, 0.25);
		let total: f32 = subpaths
			.iter()
			.flat_map(|sub| sub.points.windows(2))
			.map(|pair| dist(pair[0], pair[1]))
			.sum();

		if total <= 1e-6 {
			return Self::new();
		}

		let lo = s * total;
		let hi = e * total;
		let mut out = Self::new();
		let mut acc = 0.0_f32;

		for sub in &subpaths {
			let mut active = false;

			for pair in sub.points.windows(2) {
				let seg_len = dist(pair[0], pair[1]);

				if seg_len <= 1e-6 {
					continue;
				}

				let seg_start = acc;
				let seg_end = acc + seg_len;
				acc = seg_end;

				if seg_end <= lo || seg_start >= hi {
					active = false;
					continue;
				}

				let t0 = ((lo - seg_start) / seg_len).clamp(0.0, 1.0);
				let t1 = ((hi - seg_start) / seg_len).clamp(0.0, 1.0);
				let p0 = lerp_point(pair[0], pair[1], t0);
				let p1 = lerp_point(pair[0], pair[1], t1);

				if !active {
					out = out.move_to(p0.x, p0.y);
					active = true;
				}

				out = out.line_to(p1.x, p1.y);
			}
		}

		out
	}

	/// Splits this path into dashed segments following `intervals` (alternating
	/// dash / gap lengths) starting at phase `offset`.
	#[must_use]
	pub fn dash(&self, intervals: &[f32], offset: f32) -> Self {
		let clean: Vec<f32> = intervals
			.iter()
			.copied()
			.filter(|v| v.is_finite() && *v > 0.0)
			.collect();

		if clean.is_empty() {
			return self.clone();
		}

		// CSS / Canvas2D repeats odd-length dash arrays twice so dash/gap pairs balance.
		let pattern: Vec<f32> = if clean.len() % 2 == 1 {
			clean.iter().chain(clean.iter()).copied().collect()
		} else {
			clean
		};

		let period: f32 = pattern.iter().sum();

		if period <= 1e-6 {
			return self.clone();
		}

		let mut out = Self::new();

		for sub in flatten_subpaths(self, 0.25) {
			let mut phase = offset.rem_euclid(period);
			let mut pat_idx = 0;

			while phase >= pattern[pat_idx] {
				phase -= pattern[pat_idx];
				pat_idx = (pat_idx + 1) % pattern.len();
			}

			let mut remaining = pattern[pat_idx] - phase;
			let mut drawing = pat_idx % 2 == 0;
			let mut pen_down = false;

			for pair in sub.points.windows(2) {
				let mut a = pair[0];
				let b = pair[1];
				let mut seg_rem = dist(a, b);

				while seg_rem > 1e-5 {
					let step = seg_rem.min(remaining);
					let next = if step >= seg_rem - 1e-5 {
						b
					} else {
						lerp_point(a, b, step / seg_rem)
					};

					match (drawing, pen_down) {
						(true, false) => {
							out = out.move_to(a.x, a.y).line_to(next.x, next.y);
							pen_down = true;
						}
						(true, true) => {
							out = out.line_to(next.x, next.y);
						}
						(false, _) => {
							pen_down = false;
						}
					}

					a = next;
					seg_rem -= step;
					remaining -= step;

					if remaining <= 1e-5 {
						pat_idx = (pat_idx + 1) % pattern.len();
						remaining = pattern[pat_idx];
						drawing = pat_idx.is_multiple_of(2);
						pen_down = pen_down && drawing;
					}
				}
			}
		}

		out
	}

	/// Simplifies curves and polylines via Ramer-Douglas-Peucker within
	/// `tolerance` logical points.
	#[must_use]
	pub fn simplify(&self, tolerance: f32) -> Self {
		let tol = tolerance.max(1e-3);
		let mut out = Vec::new();

		for sub in flatten_subpaths(self, tol * 0.5) {
			if sub.points.len() <= 2 {
				out.push(sub);
				continue;
			}

			let mut simplified = vec![sub.points[0]];
			rdp(&sub.points, tol, &mut simplified);
			out.push(Subpath {
				points: simplified,
				closed: sub.closed,
			});
		}

		subpaths_to_path(&out)
	}

	/// Transforms every point and Bezier control point of this path by
	/// `affine`.
	#[must_use]
	pub fn transform(&self, affine: Affine) -> Self {
		Self {
			commands: self
				.commands
				.iter()
				.map(|&cmd| match cmd {
					PathCommand::MoveTo(p) => PathCommand::MoveTo(affine.apply(p)),
					PathCommand::LineTo(p) => PathCommand::LineTo(affine.apply(p)),
					PathCommand::QuadTo(c, p) => {
						PathCommand::QuadTo(affine.apply(c), affine.apply(p))
					}
					PathCommand::CubicTo(c1, c2, p) => {
						PathCommand::CubicTo(affine.apply(c1), affine.apply(c2), affine.apply(p))
					}
					PathCommand::Close => PathCommand::Close,
				})
				.collect(),
		}
	}

	/// Exact point-in-path test using `rule` (`NonZero` or `EvenOdd`).
	#[must_use]
	pub fn contains(&self, point: Point, rule: FillRule) -> bool {
		let subpaths = flatten_subpaths(self, 0.25);
		point_in_subpaths(&subpaths, point, rule)
	}

	/// Offsets closed contours outward (`delta > 0`) or inward (`delta < 0`)
	/// with miter clamping.
	#[must_use]
	pub fn offset(&self, delta: f32) -> Self {
		let mut out = Vec::new();

		for sub in flatten_subpaths(self, 0.5) {
			let shifted = offset_ring(&sub.points, delta);

			if shifted.len() >= 3 {
				out.push(Subpath {
					points: shifted,
					closed: true,
				});
			}
		}

		subpaths_to_path(&out)
	}

	/// Boolean combination (`Union`, `Intersection`, `Difference`, `Xor`) of
	/// two closed paths.
	#[must_use]
	pub fn boolean(&self, other: &Self, op: PathBooleanOp) -> Self {
		let subs_a = flatten_subpaths(self, 0.5);
		let subs_b = flatten_subpaths(other, 0.5);
		let edges_a = collect_edges(&subs_a);
		let edges_b = collect_edges(&subs_b);
		let mut kept = Vec::new();

		match op {
			PathBooleanOp::Union => {
				split_and_classify(&edges_a, &edges_b, &subs_b, false, false, &mut kept);
				split_and_classify(&edges_b, &edges_a, &subs_a, false, false, &mut kept);
			}
			PathBooleanOp::Intersection => {
				split_and_classify(&edges_a, &edges_b, &subs_b, true, false, &mut kept);
				split_and_classify(&edges_b, &edges_a, &subs_a, true, false, &mut kept);
			}
			PathBooleanOp::Difference => {
				split_and_classify(&edges_a, &edges_b, &subs_b, false, false, &mut kept);
				split_and_classify(&edges_b, &edges_a, &subs_a, true, true, &mut kept);
			}
			PathBooleanOp::Xor => {
				split_and_classify(&edges_a, &edges_b, &subs_b, false, false, &mut kept);
				split_and_classify(&edges_b, &edges_a, &subs_a, false, false, &mut kept);
				split_and_classify(&edges_a, &edges_b, &subs_b, true, true, &mut kept);
				split_and_classify(&edges_b, &edges_a, &subs_a, true, true, &mut kept);
			}
		}

		chain_edges(kept)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn length_trim_dash_and_simplify_work_accurately() {
		let line = Path::new().move_to(0.0, 0.0).line_to(100.0, 0.0);
		assert!((line.length() - 100.0).abs() < 1e-3);

		let half = line.trim(0.25, 0.75);
		assert!((half.length() - 50.0).abs() < 1e-3);
		let bounds = half.bounds().expect("bounds");
		assert!((bounds.x - 25.0).abs() < 1e-2 && (bounds.width - 50.0).abs() < 1e-2);

		let dashed = line.dash(&[10.0, 10.0], 0.0);
		// Five 10-point dashes across 100 points.
		assert!((dashed.length() - 50.0).abs() < 0.5, "{}", dashed.length());

		let circle = Path::new().circle(50.0, 50.0, 20.0);
		let simplified = circle.simplify(2.0);
		assert!(simplified.commands.len() < 40);
		assert!(simplified.contains(Point::new(50.0, 50.0), FillRule::NonZero));
		assert!(!simplified.contains(Point::new(10.0, 10.0), FillRule::NonZero));
	}

	#[test]
	fn squircle_offset_and_boolean_ops_preserve_geometry() {
		let sq = Path::new().squircle(Rect::new(0.0, 0.0, 40.0, 40.0), 10.0, 0.6);
		assert!(sq.contains(Point::new(20.0, 20.0), FillRule::NonZero));
		assert!(!sq.contains(Point::new(1.0, 1.0), FillRule::NonZero));

		let box_a = Path::new().rect(Rect::new(0.0, 0.0, 20.0, 20.0));
		let grown = box_a.offset(5.0);
		let b = grown.bounds().expect("offset bounds");
		assert!(
			(b.x - -5.0).abs() < 0.2 && (b.width - 30.0).abs() < 0.4,
			"{b:?}"
		);

		let box_b = Path::new().rect(Rect::new(10.0, 0.0, 20.0, 20.0));
		let inter = box_a.boolean(&box_b, PathBooleanOp::Intersection);
		assert!(inter.contains(Point::new(15.0, 10.0), FillRule::NonZero));
		assert!(!inter.contains(Point::new(5.0, 10.0), FillRule::NonZero));
		assert!(!inter.contains(Point::new(25.0, 10.0), FillRule::NonZero));

		let diff = box_a.boolean(&box_b, PathBooleanOp::Difference);
		assert!(diff.contains(Point::new(5.0, 10.0), FillRule::NonZero));
		assert!(!diff.contains(Point::new(15.0, 10.0), FillRule::NonZero));

		let uni = box_a.boolean(&box_b, PathBooleanOp::Union);
		assert!(uni.contains(Point::new(5.0, 10.0), FillRule::NonZero));
		assert!(uni.contains(Point::new(15.0, 10.0), FillRule::NonZero));
		assert!(uni.contains(Point::new(25.0, 10.0), FillRule::NonZero));
	}
}
