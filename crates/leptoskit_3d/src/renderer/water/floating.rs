//! Instantaneous samples and visual buoyancy. No query maps or waits for a GPU buffer.
use super::*;
use glam::{Quat, Vec3Swizzles};

/// Long-wave surface. GPU ripples and spray never enter this result.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
	/// World Y in metres.
	pub height: f32,
	/// Unit upward normal.
	pub normal: Vec3,
	/// Horizontal current in m/s.
	pub flow: Vec2,
}

/// Damped heave, pitch, roll and drift for visual props.
#[derive(Clone, Copy, Debug)]
pub struct Floater {
	/// Centre of the prop at its waterline.
	pub position: Vec3,
	/// Velocity in world metres per second.
	pub velocity: Vec3,
	/// Filtered up direction.
	pub up: Vec3,
}

impl Floater {
	/// Starts at rest at the given waterline.
	pub fn new(position: Vec3) -> Self {
		Self {
			position,
			velocity: Vec3::ZERO,
			up: Vec3::Y,
		}
	}

	/// Follow the average of four probes over the waterplane. Drag pushes
	/// the prop toward the local flow. Call at a fixed visual tick.
	pub fn advance(&mut self, water: &Water, half_size: Vec2, yaw: f32, seconds: f32) -> Quat {
		let step = seconds.clamp(0., 1. / 30.);
		let x = Vec2::from_angle(-yaw);
		let z = x.perp();
		let half = half_size.max(Vec2::splat(0.01));
		let [right, left, front, back] = [x * half.x, -x * half.x, z * half.y, -z * half.y]
			.map(|q| water.sample(self.position.xz() + q));
		let h = (right.height + left.height + front.height + back.height) * 0.25;
		let gradient = x * ((right.height - left.height) / (2. * half.x))
			+ z * ((front.height - back.height) / (2. * half.y));
		let up = Vec3::new(-gradient.x, 1., -gradient.y).normalize();

		self.up = self.up.lerp(up, 1. - (-8. * step).exp()).normalize();
		let flow = (right.flow + left.flow + front.flow + back.flow) * 0.25;
		let mut force = (Vec3::new(flow.x, 0., flow.y) - self.velocity) * 1.8;
		force.y = (h - self.position.y) * 64. - self.velocity.y * 13.;
		self.velocity += force * step;
		self.position += self.velocity * step;
		Quat::from_rotation_arc(Vec3::Y, self.up) * Quat::from_rotation_y(yaw)
	}
}

impl Water {
	/// Sample the shared wave parameters on the CPU. This is presentation
	/// data. Use the game's fixed-point tide and authored current for rules.
	pub fn sample(&self, point: Vec2) -> Sample {
		let mut height = self.level;
		let mut gradient = Vec2::ZERO;

		for wave in self.waves() {
			let k = wave.truncate().truncate();
			let (sin, cos) = (k.dot(point) + wave.w).sin_cos();
			height += wave.z * sin;
			gradient += wave.z * cos * k;
		}

		let mut flow = self.current;

		for post in &self.obstacles[..self.obstacle_count] {
			let delta = point - post.truncate().truncate();
			let distance_squared = delta.length_squared().max(0.00001);
			flow += (post.z * post.z / distance_squared).min(1.)
				* (self.current - 2. * self.current.dot(delta) * delta / distance_squared);
		}

		for hull in &self.hulls[..self.hull_count] {
			flow = hull.bend(point, flow);
		}

		Sample {
			height,
			normal: Vec3::new(-gradient.x, 1., -gradient.y).normalize(),
			flow,
		}
	}
}
