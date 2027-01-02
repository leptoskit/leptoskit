use super::*;

/// A closed waterline polygon in world XZ. Give points in perimeter order
/// with either winding, omitting the repeated closing vertex.
#[derive(Clone, Copy, PartialEq, bytemuck::Zeroable, bytemuck::Pod)]
#[repr(C)]
pub struct Hull {
	bounds: Vec4,
	data: Vec4,
	edges: [Vec4; 16],
}

impl Hull {
	/// Three to sixteen vertices, in metres. Concave outlines are supported.
	pub fn new(points: &[Vec2]) -> Result<Self, Error> {
		if !(3..=16).contains(&points.len()) || points.iter().any(|p| !p.is_finite()) {
			return Err(Error::Target("invalid hull outline"));
		}

		let mut hull = Self::zeroed();
		let mut minimum = points[0];
		let mut maximum = points[0];
		let mut area = 0.;

		for (i, &a) in points.iter().enumerate() {
			let b = points[(i + 1) % points.len()];

			if a == b {
				return Err(Error::Target("zero-length hull edge"));
			}

			area += a.perp_dot(b);
			minimum = minimum.min(a);
			maximum = maximum.max(a);
			hull.edges[i] = Vec4::new(a.x, a.y, b.x, b.y);
		}

		if !area.is_finite() || area.abs() < 1e-6 {
			return Err(Error::Target("degenerate hull"));
		}

		hull.bounds = Vec4::new(minimum.x, minimum.y, maximum.x, maximum.y);
		hull.data.x = points.len() as f32;
		Ok(hull)
	}

	fn edges(&self) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
		self.edges[..self.data.x as usize]
			.iter()
			.map(|e| (Vec2::new(e.x, e.y), Vec2::new(e.z, e.w)))
	}

	/// Whether the free surface is masked at this point.
	pub fn contains(&self, q: Vec2) -> bool {
		let mut odd = false;

		for (a, b) in self.edges() {
			if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) * (b.x - a.x) / (b.y - a.y) {
				odd = !odd;
			}
		}

		odd
	}

	pub(super) fn bend(&self, q: Vec2, flow: Vec2) -> Vec2 {
		let mut nearest = 0.36;
		let mut normal = Vec2::ZERO;

		for (a, b) in self.edges() {
			let edge = b - a;
			let delta = q - a - edge * ((q - a).dot(edge) / edge.length_squared()).clamp(0., 1.);

			if delta.length_squared() < nearest {
				nearest = delta.length_squared();
				normal = edge.perp().normalize();
			}
		}

		flow - normal * flow.dot(normal) * (1. - nearest.sqrt() / 0.6).powi(2)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn masks_the_outline_not_the_bounding_box() {
		let points = [
			Vec2::new(-2., 0.),
			Vec2::new(0., 0.43),
			Vec2::new(2., 0.),
			Vec2::new(0., -0.43),
		];
		let h = Hull::new(&points).unwrap();
		assert!(h.contains(Vec2::ZERO));
		assert!(h.contains(Vec2::new(-1.8, 0.02)));
		assert!(!h.contains(Vec2::new(-1.8, 0.19)));
		assert!(!h.contains(Vec2::new(2.1, 0.)));

		assert!(Hull::new(&points[..2]).is_err());
		assert!(Hull::new(&[Vec2::ZERO; 3]).is_err());
	}
}
