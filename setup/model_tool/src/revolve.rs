//! Rings of points around the up axis. Columns run with the angle and rows along the
//! profile. A row of zero radius is one shared pole, and a closed ring shares its seam.
use crate::{
	kernel::{self, Corner, Mesh},
	recipe::{Lobe, Profile, Revolve, Superellipse, Wave},
};
use anyhow::Result;
use glam::{DVec3, Vec3};
use libm::{cos, pow, sin};
use std::f64::consts::{PI, TAU};

/// The lattice of one level: enough to count its points and triangles before building.
pub struct Grid {
	pub segments: usize,
	rows: usize,
	closed: bool,
	poles: [bool; 2],
}

impl Grid {
	pub fn of(shape: &Revolve, level: usize) -> Self {
		let (segments, rows, poles) = match &shape.profile {
			Profile::Superellipse(solid) => {
				let level = solid.levels[level];
				(level.segments, level.sections + 1, [true; 2])
			}
			Profile::Rows(rings) => {
				let level = &rings.levels[level];
				let pole = |row: Option<&crate::recipe::Row>| row.is_some_and(|r| r.radius_m == 0.);
				let poles = [pole(level.rows.first()), pole(level.rows.last())];
				(level.segments, level.rows.len(), poles)
			}
		};

		Self {
			segments,
			rows,
			closed: shape.arc_deg.is_none(),
			poles,
		}
	}

	fn pole(&self, row: usize) -> bool {
		(row == 0 && self.poles[0]) || (row + 1 == self.rows && self.poles[1])
	}

	fn width(&self, row: usize) -> usize {
		match (self.pole(row), self.closed) {
			(true, _) => 1,
			(false, true) => self.segments,
			(false, false) => self.segments + 1,
		}
	}

	fn start(&self, row: usize) -> usize {
		(0..row).map(|earlier| self.width(earlier)).sum()
	}

	pub fn triangles(&self) -> usize {
		let spans = self.rows.saturating_sub(1);
		let fans = self.poles.into_iter().filter(|&pole| pole).count();
		self.segments * (2 * spans).saturating_sub(fans)
	}

	// A pole is one position with a separate longitude for each wedge, because
	// interpolating across the wrap would smear whatever is painted there.
	fn faces(&self, uv: impl Fn(f64, usize) -> [f32; 2]) -> Vec<[Corner; 3]> {
		let starts: Vec<_> = (0..self.rows).map(|row| self.start(row)).collect();
		let mut faces = Vec::with_capacity(self.triangles());

		let corner = |wedge: usize, column: usize, row: usize| {
			let (point, u) = if self.pole(row) {
				(starts[row], wedge as f64 + 0.5)
			} else if self.closed {
				(starts[row] + column % self.segments, column as f64)
			} else {
				(starts[row] + column, column as f64)
			};

			Corner {
				point,
				uv: uv(u / self.segments as f64, row),
				tangent: [0.; 4],
			}
		};

		for row in 0..self.rows - 1 {
			for column in 0..self.segments {
				let first = corner(column, column, row);
				let opposite = corner(column, column + 1, row + 1);

				if !self.pole(row) {
					faces.push([first, corner(column, column + 1, row), opposite]);
				}

				if !self.pole(row + 1) {
					faces.push([first, opposite, corner(column, column, row + 1)]);
				}
			}
		}

		faces
	}
}

fn worn(x: f64, power: f64) -> f64 {
	pow(x.abs(), power).copysign(x)
}

impl Lobe {
	fn at(&self, angle: f64, height: f64) -> f64 {
		let phase = f64::from(self.waves) * angle + self.height_phase * height;
		self.amplitude
			* match self.wave {
				Wave::Cos => cos(phase),
				Wave::Sin => sin(phase),
			}
	}
}

impl Superellipse {
	// Every operation is spelled out in double precision and rounded once, so one
	// recipe gives the same positions whichever level or machine evaluates it.
	fn point(&self, angle: f64, latitude: f64) -> DVec3 {
		let z = -cos(PI * latitude);
		let radius = worn(sin(PI * latitude), self.wear);
		let lobes = self
			.lobes
			.iter()
			.fold(0., |sum, lobe| sum + lobe.at(angle, z));
		let radius = radius * (1. + radius * lobes);
		let x = radius * worn(cos(angle), self.shoulder);
		let y = radius * worn(sin(angle), self.shoulder) * (1. + self.taper * x);
		let [half_width, half_height, half_depth] = self.half_size_m;
		let height =
			half_height * worn(z, self.flattening) * (1. + self.tilt * y) + self.twist_m * x * y;
		DVec3::new(half_width * x, height, -half_depth * y)
	}
}

impl Revolve {
	fn angle(&self, column: usize, segments: usize) -> f64 {
		match self.arc_deg {
			None => TAU * column as f64 / segments as f64,
			Some(arc) => {
				arc.start.to_radians() + arc.sweep.to_radians() * column as f64 / segments as f64
			}
		}
	}

	fn point(&self, level: usize, angle: f64, row: usize) -> Vec3 {
		match &self.profile {
			Profile::Superellipse(solid) => {
				solid.point(angle, row as f64 / solid.levels[level].sections as f64)
			}
			Profile::Rows(rings) => {
				let ring = rings.levels[level].rows[row];
				DVec3::new(
					ring.radius_m * cos(angle),
					ring.height_m,
					-ring.radius_m * sin(angle),
				)
			}
		}
		.as_vec3()
	}

	// The recipe measures v upwards. glTF images start at the top left.
	fn uv(&self, level: usize, u: f64, row: usize) -> [f32; 2] {
		let [left, bottom] = self.uv.origin;
		let [width, height] = self.uv.size;
		let rise = match &self.profile {
			Profile::Superellipse(solid) => {
				height * row as f64 / solid.levels[level].sections as f64
			}
			Profile::Rows(rings) => height * rings.levels[level].rows[row].v,
		};
		[(left + width * u) as f32, (1. - (bottom + rise)) as f32]
	}

	/// One level as a welded mesh with smooth normals and corner tangents.
	pub fn build(&self, level: usize) -> Result<Mesh> {
		let grid = Grid::of(self, level);
		let mut points = Vec::new();

		for row in 0..grid.rows {
			for column in 0..grid.width(row) {
				points.push(self.point(level, self.angle(column, grid.segments), row));
			}
		}

		kernel::shade(points, grid.faces(|u, row| self.uv(level, u, row)))
	}
}
