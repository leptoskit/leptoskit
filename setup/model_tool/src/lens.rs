//! A perspective camera as the fit moves it: seven numbers, and how a picture changes with
//! each. Places in a picture are measured from its middle in picture heights, right and up.
use glam::{DMat3, DVec2, DVec3};
use libm::{cos, exp, sin};
use serde::{Deserialize, Serialize};

/// Turn about three axes, move along three, and the logarithm of the focal length.
pub const FREEDOMS: usize = 7;
/// Nothing nearer than this many metres to the eye has a place in a picture.
const NEAR_M: f64 = 1e-3;

/// World to camera: the camera looks along its own -Z with +Y up.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(from = "Written", into = "Written")]
pub struct Lens {
	/// The right, up and back axes of the camera, in world space.
	pub axes: [DVec3; 3],
	pub move_m: DVec3,
	/// Distance from the eye to a picture one unit high.
	pub focal: f64,
}

/// A lens as a store keeps it.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Written {
	axes: [[f64; 3]; 3],
	move_m: [f64; 3],
	focal: f64,
}

impl From<Written> for Lens {
	fn from(written: Written) -> Self {
		Self {
			axes: written.axes.map(DVec3::from_array),
			move_m: DVec3::from_array(written.move_m),
			focal: written.focal,
		}
	}
}

impl From<Lens> for Written {
	fn from(lens: Lens) -> Self {
		Self {
			axes: lens.axes.map(|axis| axis.to_array()),
			move_m: lens.move_m.to_array(),
			focal: lens.focal,
		}
	}
}

/// Where a camera stands, as a trace declares it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Stand {
	/// Around the up axis: 0 looks from +Z, 90 from +X.
	pub yaw_deg: f64,
	/// Above the level of the target.
	#[serde(default)]
	pub pitch_deg: f64,
	/// The camera turned anticlockwise about its own view.
	#[serde(default)]
	pub roll_deg: f64,
	pub fov_y_deg: f64,
	/// What the camera looks at. Left out: the middle of the neutral shape.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub target_m: Option<[f64; 3]>,
}

/// A point as a camera sees it, with what moves it.
pub struct Seen {
	pub place: DVec2,
	/// The change of the place along x and along y with each freedom of the camera.
	pub by_lens: [[f64; FREEDOMS]; 2],
	/// The change of the place along x and along y as the point moves in the world.
	pub by_point: [DVec3; 2],
}

/// The turn about `way` by its length in radians, as columns.
fn turn(way: DVec3) -> DMat3 {
	let angle = way.length();

	if angle == 0. {
		return DMat3::IDENTITY;
	}

	let axis = way / angle;
	let (sine, cosine) = (sin(angle), cos(angle));
	let column = |unit: DVec3| {
		unit * cosine + axis.cross(unit) * sine + axis * (axis.dot(unit) * (1. - cosine))
	};
	DMat3::from_cols(column(DVec3::X), column(DVec3::Y), column(DVec3::Z))
}

impl Stand {
	/// The camera at `distance` from its target, or from `middle` when it names none.
	pub fn lens(&self, distance: f64, middle: DVec3) -> Lens {
		let [yaw, pitch, roll] = [self.yaw_deg, self.pitch_deg, self.roll_deg].map(f64::to_radians);
		let target = self.target_m.map_or(middle, DVec3::from_array);
		let back = DVec3::new(sin(yaw) * cos(pitch), sin(pitch), cos(yaw) * cos(pitch));
		let level = DVec3::new(cos(yaw), 0., -sin(yaw));
		let rise = back.cross(level);
		let right = level * cos(roll) + rise * sin(roll);
		let up = rise * cos(roll) - level * sin(roll);
		let mut lens = Lens {
			axes: [right, up, back],
			move_m: DVec3::ZERO,
			focal: 0.5 / libm::tan(self.fov_y_deg.to_radians() / 2.),
		};
		lens.move_m = DVec3::new(0., 0., -distance) - lens.rotate(target);
		lens
	}
}

impl Lens {
	fn rotate(&self, point: DVec3) -> DVec3 {
		DVec3::from_array(self.axes.map(|axis| axis.dot(point)))
	}

	/// The point in the camera's own axes.
	pub fn inside(&self, point: DVec3) -> DVec3 {
		self.rotate(point) + self.move_m
	}

	/// How far in front of the eye the point is.
	pub fn depth(&self, point: DVec3) -> f64 {
		-self.inside(point).z
	}

	pub fn eye(&self) -> DVec3 {
		let [right, up, back] = self.axes;
		-(right * self.move_m.x + up * self.move_m.y + back * self.move_m.z)
	}

	/// The world direction of a direction in the picture.
	pub fn across(&self, way: DVec2) -> DVec3 {
		self.axes[0] * way.x + self.axes[1] * way.y
	}

	/// Where the point lands in the picture. None behind the eye.
	pub fn place(&self, point: DVec3) -> Option<DVec2> {
		let inside = self.inside(point);
		let depth = -inside.z;
		(depth > NEAR_M).then(|| self.focal * inside.truncate() / depth)
	}

	/// The same, with its derivatives.
	pub fn see(&self, point: DVec3) -> Option<Seen> {
		let turned = self.rotate(point);
		let inside = turned + self.move_m;
		let depth = -inside.z;

		if depth <= NEAR_M {
			return None;
		}

		let place = self.focal * inside.truncate() / depth;
		let scale = self.focal / depth;
		let slopes = [
			DVec3::new(scale, 0., place.x / depth),
			DVec3::new(0., scale, place.y / depth),
		];
		let by_lens = [0, 1].map(|axis| {
			let slope: DVec3 = slopes[axis];
			let by_turn = turned.cross(slope);
			[
				by_turn.x,
				by_turn.y,
				by_turn.z,
				slope.x,
				slope.y,
				slope.z,
				place[axis],
			]
		});
		let [right, up, back] = self.axes;
		let by_point = slopes.map(|slope| right * slope.x + up * slope.y + back * slope.z);
		Some(Seen {
			place,
			by_lens,
			by_point,
		})
	}

	/// The camera after a small step of its seven freedoms.
	#[must_use]
	pub fn stepped(&self, step: &[f64]) -> Self {
		let turn = turn(DVec3::new(step[0], step[1], step[2]));
		let [x, y, z] = self.axes.map(|axis| axis.to_array());
		let rows = DMat3::from_cols_array_2d(&[
			[x[0], y[0], z[0]],
			[x[1], y[1], z[1]],
			[x[2], y[2], z[2]],
		]);
		let turned = (turn * rows).transpose();
		// Squared up again, so that many steps add up to no skew.
		let right = turned.x_axis.normalize();
		let back = right.cross(turned.y_axis).normalize();
		Self {
			axes: [right, back.cross(right), back],
			move_m: self.move_m + DVec3::new(step[3], step[4], step[5]),
			focal: self.focal * exp(step[6]),
		}
	}

	/// The angle between this camera and another, whatever way it turned, in degrees.
	pub fn turned_from(&self, other: &Self) -> f64 {
		let trace = (0..3).fold(0., |sum, axis| sum + self.axes[axis].dot(other.axes[axis]));
		libm::acos(((trace - 1.) / 2.).clamp(-1., 1.)).to_degrees()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn stand(yaw_deg: f64) -> Stand {
		Stand {
			yaw_deg,
			pitch_deg: 7.,
			roll_deg: -4.,
			fov_y_deg: 20.,
			target_m: None,
		}
	}

	#[test]
	fn a_camera_faces_its_target_from_its_side() {
		let middle = DVec3::new(0.1, 1.5, -0.2);
		let front = Stand {
			pitch_deg: 0.,
			roll_deg: 0.,
			..stand(0.)
		}
		.lens(2., middle);
		assert!((front.eye() - (middle + DVec3::Z * 2.)).length() < 1e-12);
		assert!(front.place(middle).expect("in front").length() < 1e-12);
		let right = front.place(middle + DVec3::X * 0.1).expect("in front");
		assert!(right.x > 0. && right.y.abs() < 1e-12);
		let side = stand(90.).lens(2., middle);
		assert!(side.eye().x > middle.x + 1.9);
		assert!((side.turned_from(&stand(50.).lens(1., middle)) - 40.).abs() < 1.);
		assert!(front.place(middle + DVec3::Z * 3.).is_none(), "behind it");
	}

	// Every derivative against the difference that it stands for.
	#[test]
	fn derivatives_are_those_of_the_picture() {
		let lens = stand(35.).lens(1.3, DVec3::ZERO);
		let point = DVec3::new(0.04, -0.06, 0.09);
		let seen = lens.see(point).expect("in front");
		let small = 1e-6;

		for freedom in 0..FREEDOMS {
			let mut step = [0.; FREEDOMS];
			step[freedom] = small;
			let after = lens.stepped(&step).place(point).expect("in front");
			step[freedom] = -small;
			let before = lens.stepped(&step).place(point).expect("in front");
			let slope = (after - before) / (2. * small);
			let told = DVec2::new(seen.by_lens[0][freedom], seen.by_lens[1][freedom]);
			assert!((slope - told).length() < 1e-7, "{freedom}: {slope} {told}");
		}

		for axis in 0..3 {
			let mut way = DVec3::ZERO;
			way[axis] = small;
			let after = lens.place(point + way).expect("in front");
			let before = lens.place(point - way).expect("in front");
			let slope = (after - before) / (2. * small);
			let told = DVec2::new(seen.by_point[0][axis], seen.by_point[1][axis]);
			assert!((slope - told).length() < 1e-7, "{axis}: {slope} {told}");
		}
	}
}
