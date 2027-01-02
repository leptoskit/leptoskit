//! Small dense systems of linear equations with a symmetric positive matrix, solved by a
//! Cholesky factor in plain double precision. The order of every operation is fixed.

/// A symmetric matrix. Only the upper triangle is read.
#[derive(Clone)]
pub struct Symmetric {
	size: usize,
	cells: Vec<f64>,
}

impl Symmetric {
	pub fn zero(size: usize) -> Self {
		Self {
			size,
			cells: vec![0.; size * size],
		}
	}

	pub fn size(&self) -> usize {
		self.size
	}

	pub fn at(&self, row: usize, column: usize) -> f64 {
		self.cells[row.min(column) * self.size + row.max(column)]
	}

	pub fn add(&mut self, row: usize, column: usize, value: f64) {
		self.cells[row.min(column) * self.size + row.max(column)] += value;
	}

	/// Adds `weight` times the square of one row of a design matrix, and its share of the
	/// right-hand side.
	pub fn observe(&mut self, right: &mut [f64], row: &[f64], residual: f64, weight: f64) {
		for (i, &left) in row.iter().enumerate() {
			if left == 0. {
				continue;
			}

			let scaled = weight * left;
			right[i] += scaled * residual;
			let cells = &mut self.cells[i * self.size + i..(i + 1) * self.size];

			for (cell, &other) in cells.iter_mut().zip(&row[i..]) {
				*cell += scaled * other;
			}
		}
	}

	/// The upper factor `U` with `Uᵀ U` equal to this matrix, or None when it is not
	/// positive.
	pub fn factor(mut self) -> Option<Factor> {
		let size = self.size;

		for pivot in 0..size {
			let (done, below) = self.cells.split_at_mut((pivot + 1) * size);
			let row = &mut done[pivot * size + pivot..];
			let root = row[0].sqrt();

			if !(root > 0. && root.is_finite()) {
				return None;
			}

			for cell in row.iter_mut() {
				*cell /= root;
			}

			for (offset, lower) in below.chunks_exact_mut(size).enumerate() {
				let share = row[offset + 1];

				if share == 0. {
					continue;
				}

				let first = pivot + 1 + offset;

				for (cell, &above) in lower[first..].iter_mut().zip(&row[offset + 1..]) {
					*cell -= share * above;
				}
			}
		}

		Some(Factor(self))
	}
}

pub struct Factor(Symmetric);

impl Factor {
	/// The `x` for which the matrix times `x` is `right`.
	pub fn solve(&self, right: &[f64]) -> Vec<f64> {
		let Symmetric { size, cells } = &self.0;
		let size = *size;
		let mut x = right.to_vec();

		for row in 0..size {
			x[row] /= cells[row * size + row];
			let known = x[row];

			for (later, &cell) in x[row + 1..]
				.iter_mut()
				.zip(&cells[row * size + row + 1..(row + 1) * size])
			{
				*later -= known * cell;
			}
		}

		for row in (0..size).rev() {
			let rest = cells[row * size + row + 1..(row + 1) * size]
				.iter()
				.zip(&x[row + 1..])
				.fold(0., |sum, (cell, known)| sum + cell * known);
			x[row] = (x[row] - rest) / cells[row * size + row];
		}

		x
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_factor_solves_what_it_factored() {
		let mut matrix = Symmetric::zero(3);
		let mut right = vec![0.; 3];
		let truth = [2., -3., 0.5];

		for row in [[1., 2., 0.], [0., 1., 4.], [3., 0., 1.], [1., 1., 1.]] {
			let value = (0..3).map(|i| row[i] * truth[i]).sum();
			matrix.observe(&mut right, &row, value, 2.);
		}

		assert_eq!(matrix.at(2, 0), matrix.at(0, 2));
		let found = matrix.factor().expect("a positive matrix").solve(&right);

		for (found, truth) in found.iter().zip(truth) {
			assert!((found - truth).abs() < 1e-12, "{found} is not {truth}");
		}
	}

	#[test]
	fn a_matrix_that_is_not_positive_has_no_factor() {
		let mut matrix = Symmetric::zero(2);
		matrix.add(0, 0, 1.);
		assert!(matrix.factor().is_none());
	}
}
