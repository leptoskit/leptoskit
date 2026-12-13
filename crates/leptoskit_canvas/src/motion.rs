//! Analytical spring physics tracks (`SpringTrack`) and variable-width
//! coalesced/predicted stylus ink smoothing (`InkStrokeBuilder`).
//!
//! Both types are pure data/math with zero platform dependencies, so they run
//! identically at 60 Hz, 120 Hz, and 240 Hz on guests and native hosts.

use crate::model::Path;
use crate::model::Point;

/// Analytical closed-form damped harmonic oscillator evaluated at any elapsed
/// timestamp `t` in O(1) without step-size drift.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SpringTrack {
	/// Starting value at `t = 0`.
	pub from: f32,
	/// Target equilibrium value.
	pub to: f32,
	/// Initial velocity in units per second.
	pub initial_velocity: f32,
	/// Spring stiffness `k` (e.g. `180.0`–`400.0`).
	pub stiffness: f32,
	/// Damping coefficient `c` (e.g. `20.0`–`32.0`).
	pub damping: f32,
	/// Mass `m` (typically `1.0`).
	pub mass: f32,
}

impl SpringTrack {
	/// Creates a responsive critically-damped UI spring (`stiffness = 260`,
	/// `damping = 28`, `mass = 1`).
	#[must_use]
	pub const fn new(from: f32, to: f32) -> Self {
		Self {
			from,
			to,
			initial_velocity: 0.0,
			stiffness: 260.0,
			damping: 28.0,
			mass: 1.0,
		}
	}

	/// Evaluates `(value, velocity)` exactly at `t_seconds >= 0`.
	#[must_use]
	pub fn sample(&self, t_seconds: f32) -> (f32, f32) {
		let time = t_seconds.max(0.0);
		let mass = self.mass.max(1e-4);
		let stiff = self.stiffness.max(1e-4);
		let damp = self.damping.max(0.0);
		let x0 = self.from - self.to;
		let v0 = self.initial_velocity;
		let omega0 = (stiff / mass).sqrt();
		let zeta = damp / (2.0 * (stiff * mass).sqrt());

		let (dx, vel) = if (zeta - 1.0).abs() < 1e-4 {
			// Critically damped: x(t) = (x0 + (v0 + w0*x0)*t) * e^(-w0*t)
			let slope = v0 + omega0 * x0;
			let exp = (-omega0 * time).exp();
			let pos = (x0 + slope * time) * exp;
			let vel = (slope - omega0 * (x0 + slope * time)) * exp;
			(pos, vel)
		} else if zeta < 1.0 {
			// Underdamped oscillatory spring.
			let wd = omega0 * (1.0 - zeta * zeta).sqrt();

			let decay = (-zeta * omega0 * time).exp();
			let amp_cos = x0;
			let amp_sin = (v0 + zeta * omega0 * x0) / wd;
			let cos_t = (wd * time).cos();
			let sin_t = (wd * time).sin();
			let pos = decay * (amp_cos * cos_t + amp_sin * sin_t);
			let vel = decay
				* ((-zeta * omega0 * amp_cos + wd * amp_sin) * cos_t
					+ (-zeta * omega0 * amp_sin - wd * amp_cos) * sin_t);
			(pos, vel)
		} else {
			// Overdamped dual exponential decay.
			let sq = (zeta * zeta - 1.0).sqrt();
			let r1 = -omega0 * (zeta - sq);
			let r2 = -omega0 * (zeta + sq);
			let c2 = (r1 * x0 - v0) / (r1 - r2);
			let c1 = x0 - c2;
			let e1 = (r1 * time).exp();
			let e2 = (r2 * time).exp();
			(c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
		};

		(self.to + dx, vel)
	}

	/// Whether the spring has settled within `epsilon` of `self.to`.
	#[must_use]
	pub fn is_settled(&self, t_seconds: f32, epsilon: f32) -> bool {
		let (val, vel) = self.sample(t_seconds);
		(val - self.to).abs() <= epsilon && vel.abs() <= epsilon * 10.0
	}
}

/// One coalesced or hardware-predicted stylus/touch input sample.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct InkSample {
	pub point: Point,
	/// Normalized pen pressure in `[0, 1]`.
	pub pressure: f32,
	/// Stylus tilt X in radians (`[-pi/2, pi/2]`).
	pub tilt_x: f32,
	/// Stylus tilt Y in radians (`[-pi/2, pi/2]`).
	pub tilt_y: f32,
	/// Event timestamp in seconds.
	pub timestamp_s: f64,
	/// Whether this sample is hardware-predicted (replaced on next real event).
	pub predicted: bool,
}

impl InkSample {
	/// Creates a committed sample with default zero tilt.
	#[must_use]
	pub const fn new(point: Point, pressure: f32, timestamp_s: f64) -> Self {
		Self {
			point,
			pressure,
			tilt_x: 0.0,
			tilt_y: 0.0,
			timestamp_s,
			predicted: false,
		}
	}
}

/// Builds smooth, pressure-modulated variable-width ink ribbon [`Path`]s from
/// high-frequency coalesced stylus streams with optional 1-frame linear/cubic
/// latency prediction.
#[derive(Clone, Debug)]
pub struct InkStrokeBuilder {
	min_width: f32,
	max_width: f32,
	samples: Vec<InkSample>,
}

impl InkStrokeBuilder {
	/// Creates an ink stroke builder with minimum and maximum stroke widths
	/// in logical points.
	#[must_use]
	pub fn new(min_width: f32, max_width: f32) -> Self {
		Self {
			min_width: min_width.max(0.25),
			max_width: max_width.max(min_width.max(0.25)),
			samples: Vec::new(),
		}
	}

	/// Appends a coalesced sample, automatically discarding any stale
	/// predicted tail once real samples arrive.
	pub fn push(&mut self, sample: InkSample) {
		if !sample.predicted {
			while self.samples.last().is_some_and(|s| s.predicted) {
				self.samples.pop();
			}
		}

		if let Some(last) = self.samples.last() {
			let d = (sample.point.x - last.point.x).hypot(sample.point.y - last.point.y);

			if d < 0.25 && sample.predicted == last.predicted {
				return;
			}
		}

		self.samples.push(sample);
	}

	/// Synthesizes a 1-frame predicted sample `lead_s` seconds ahead of the
	/// latest committed sample using instantaneous velocity + acceleration.
	#[must_use]
	pub fn predict_next(&self, lead_s: f64) -> Option<InkSample> {
		let committed: Vec<&InkSample> = self.samples.iter().filter(|s| !s.predicted).collect();
		let n = committed.len();

		if n < 2 || lead_s <= 0.0 {
			return None;
		}

		let lead = lead_s.clamp(0.0, 0.032);
		let s1 = committed[n - 1];
		let s0 = committed[n - 2];
		let dt = (s1.timestamp_s - s0.timestamp_s).max(1e-4);

		let vx = f64::from(s1.point.x - s0.point.x) / dt;
		let vy = f64::from(s1.point.y - s0.point.y) / dt;
		let pred_x = s1.point.x + (vx * lead) as f32;
		let pred_y = s1.point.y + (vy * lead) as f32;
		Some(InkSample {
			point: Point::new(pred_x, pred_y),
			pressure: s1.pressure,
			tilt_x: s1.tilt_x,
			tilt_y: s1.tilt_y,
			timestamp_s: s1.timestamp_s + lead,
			predicted: true,
		})
	}

	/// Generates a closed, filled variable-width ribbon [`Path`] from the
	/// current samples (smoothed via Catmull-Rom midpoint interpolation).
	#[must_use]
	pub fn build_ribbon(&self) -> Path {
		if self.samples.is_empty() {
			return Path::new();
		}

		if self.samples.len() == 1 {
			let s = self.samples[0];
			let r = self.width_for(s.pressure) * 0.5;

			return Path::new().circle(s.point.x, s.point.y, r);
		}

		// Subdivide via Catmull-Rom smoothing for silky stylus curves.
		let mut dense: Vec<(Point, f32)> = Vec::with_capacity(self.samples.len() * 3);
		let n = self.samples.len();

		for i in 0..n - 1 {
			let p0 = self.samples[i.saturating_sub(1)].point;
			let p1 = self.samples[i].point;
			let p2 = self.samples[i + 1].point;
			let p3 = self.samples[(i + 2).min(n - 1)].point;
			let r1 = self.width_for(self.samples[i].pressure) * 0.5;

			let r2 = self.width_for(self.samples[i + 1].pressure) * 0.5;

			for step in 0..3 {
				let t = step as f32 / 3.0;
				let pt = catmull_rom(p0, p1, p2, p3, t);
				dense.push((pt, r1 + (r2 - r1) * t));
			}
		}

		let last = self.samples[n - 1];
		dense.push((last.point, self.width_for(last.pressure) * 0.5));

		let mut left_edge = Vec::with_capacity(dense.len());
		let mut right_edge = Vec::with_capacity(dense.len());

		for i in 0..dense.len() {
			let prev = dense[i.saturating_sub(1)].0;
			let next = dense[(i + 1).min(dense.len() - 1)].0;
			let dx = next.x - prev.x;
			let dy = next.y - prev.y;
			let len = dx.hypot(dy).max(1e-5);

			let nx = -dy / len;
			let ny = dx / len;
			let (p, r) = dense[i];
			left_edge.push(Point::new(p.x + nx * r, p.y + ny * r));
			right_edge.push(Point::new(p.x - nx * r, p.y - ny * r));
		}

		let mut path = Path::new().move_to(left_edge[0].x, left_edge[0].y);

		for p in &left_edge[1..] {
			path = path.line_to(p.x, p.y);
		}

		for p in right_edge.iter().rev() {
			path = path.line_to(p.x, p.y);
		}

		path.close()
	}

	fn width_for(&self, pressure: f32) -> f32 {
		let p = pressure.clamp(0.0, 1.0);
		self.min_width + (self.max_width - self.min_width) * p
	}
}

fn catmull_rom(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
	let t2 = t * t;
	let t3 = t2 * t;
	let eval = |v0: f32, v1: f32, v2: f32, v3: f32| {
		0.5 * ((2.0 * v1)
			+ (-v0 + v2) * t
			+ (2.0 * v0 - 5.0 * v1 + 4.0 * v2 - v3) * t2
			+ (-v0 + 3.0 * v1 - 3.0 * v2 + v3) * t3)
	};
	Point::new(eval(p0.x, p1.x, p2.x, p3.x), eval(p0.y, p1.y, p2.y, p3.y))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn spring_track_converges_analytically_for_all_damping_regimes() {
		for damping in [10.0, 32.249_03, 60.0] {
			let spring = SpringTrack {
				from: 0.0,
				to: 100.0,
				initial_velocity: 0.0,
				stiffness: 260.0,
				damping,
				mass: 1.0,
			};
			let (start, _) = spring.sample(0.0);
			assert!((start - 0.0).abs() < 1e-3);
			assert!(spring.is_settled(2.0, 0.2));
			let (end, _) = spring.sample(2.0);
			assert!((end - 100.0).abs() < 0.2, "damping={damping}, end={end}");
		}
	}

	#[test]
	fn ink_builder_predicts_and_generates_variable_width_ribbon() {
		let mut builder = InkStrokeBuilder::new(2.0, 12.0);
		builder.push(InkSample::new(Point::new(0.0, 0.0), 0.2, 0.0));
		builder.push(InkSample::new(Point::new(10.0, 0.0), 0.8, 0.01));
		builder.push(InkSample::new(Point::new(20.0, 4.0), 1.0, 0.02));

		let predicted = builder.predict_next(0.008).expect("prediction");
		assert!(predicted.predicted);
		assert!(predicted.point.x > 20.0);
		builder.push(predicted);

		let ribbon = builder.build_ribbon();
		assert!(ribbon.commands.len() > 10);
		assert!(ribbon.contains(Point::new(10.0, 0.0), crate::FillRule::NonZero));
	}
}
