//! The settings for local exposure: how much shade is lifted and bright parts are
//! held back, by how bright what is around them is.

/// The most points that a [`LiftCurve`] has.
pub const MAX_LIFT_POINTS: usize = 8;

/// How much things are lifted, by how bright their surroundings are. It runs in
/// straight lines from point to point, and level before the first one and after
/// the last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiftCurve {
	points: [[f32; 2]; MAX_LIFT_POINTS],
	count: u8,
}

impl LiftCurve {
	/// A curve through `points`, from the darkest to the brightest. Each is how many
	/// stops the surroundings are above middle grey, and how many stops to lift by
	/// there. What goes beyond [`MAX_LIFT_POINTS`] is left out.
	#[must_use]
	pub const fn new(points: &[[f32; 2]]) -> Self {
		let mut curve = Self {
			points: [[0.0; 2]; MAX_LIFT_POINTS],
			count: 0,
		};

		while (curve.count as usize) < points.len() && (curve.count as usize) < MAX_LIFT_POINTS {
			curve.points[curve.count as usize] = points[curve.count as usize];
			curve.count += 1;
		}

		curve
	}

	/// The points it runs through.
	#[must_use]
	pub fn points(&self) -> &[[f32; 2]] {
		&self.points[..usize::from(self.count)]
	}

	/// The same curve through `change`d points.
	pub(crate) fn map(self, change: impl FnMut([f32; 2]) -> [f32; 2]) -> Self {
		let mut points = self.points.map(change);
		let used = &mut points[..usize::from(self.count)];
		used.sort_by(|a, b| a[0].total_cmp(&b[0]));
		Self::new(used)
	}
}

/// Local exposure: shade is lifted and bright parts are held back, as a
/// photographer does with a print, so that both can be seen in one picture. A
/// camera's own exposure moves all of it at once.
///
/// It goes by how bright the surroundings of a pixel are, not the pixel itself,
/// so that small contrasts stay. Surroundings end where the brightness jumps, so
/// there is no halo where a dark roof meets the sky. The tone curve comes after it,
/// and bloom is added as it is.
///
/// Brightness is counted in stops from middle grey, which is 0.18 after
/// [`Op::SetExposure`](crate::Op::SetExposure). Every stop doubles it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalExposure {
	/// How much things are lifted, by how bright their surroundings are.
	pub lift: LiftCurve,
	/// The most stops by which anything is changed: how far down, and how far up.
	pub limits: [f32; 2],
	/// How much stronger small contrasts get: 0.125 is an eighth. It fades out
	/// between the last two points of [`lift`](Self::lift), so that what is near
	/// white stays smooth.
	pub detail: f32,
	/// How far a pixel's surroundings reach, as a share of the picture's width.
	pub radius: f32,
	/// How many stops apart two parts are for one not to belong to the other's
	/// surroundings.
	pub edge: f32,
}

impl LocalExposure {
	/// Shade that can be read, and a sky and a sun as they were. Fitted to pictures of
	/// a creek at dawn and of a square at noon.
	#[must_use]
	pub const fn natural() -> Self {
		Self {
			lift: LiftCurve::new(&[
				[-2.75, 1.5],
				[-1.0, 0.45],
				[-0.6, 0.0],
				[1.5, -0.125],
				[3.0, 0.0],
			]),
			limits: [-0.375, 1.5],
			detail: 0.125,
			radius: 0.05,
			edge: 1.5,
		}
	}
}

impl Default for LocalExposure {
	/// [`LocalExposure::natural`].
	fn default() -> Self {
		Self::natural()
	}
}
