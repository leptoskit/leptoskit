//! A mesh as bytes, to build ahead of time and only read in the game.

use glam::Vec3;
use leptoskit_3d::BoxTree;

use super::Triangle;
use super::TriangleMesh;
use super::TriangleMeshError;

/// What the bytes start with.
const MARK: [u8; 4] = *b"LKTM";
/// Changes whenever the bytes, or what the tree has to be like, do.
const VERSION: u32 = 1;

impl TriangleMesh {
	/// The mesh as bytes, for [`from_bytes`](Self::from_bytes).
	#[must_use]
	pub fn to_bytes(&self) -> Vec<u8> {
		let boxes = self.tree.words();
		let counts = [
			VERSION,
			self.materials.len() as u32,
			self.points.len() as u32,
			self.triangles.len() as u32,
			boxes.len() as u32,
		];
		let mut bytes = MARK.to_vec();
		let mut write = |words: &[u32]| {
			bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
		};
		write(&counts);

		for point in &self.points {
			write(&point.to_array().map(f32::to_bits));
		}

		for Triangle { points, material } in &self.triangles {
			write(points);
			write(&[*material]);
		}

		boxes.for_each(|words| write(&words));

		for name in &self.materials {
			bytes.extend((name.len() as u32).to_le_bytes());
			bytes.extend(name.as_bytes());
		}

		bytes
	}

	/// The mesh that [`to_bytes`](Self::to_bytes) wrote.
	///
	/// They are checked, so bytes that were cut short or come from someone else
	/// are an error and nothing worse.
	///
	/// # Errors
	///
	/// When these are not the bytes of a mesh, or those of another version.
	pub fn from_bytes(bytes: &[u8]) -> Result<Self, TriangleMeshError> {
		let bytes = bytes
			.strip_prefix(&MARK)
			.ok_or(TriangleMeshError::Malformed)?;
		let mut bytes = Reader(bytes);
		let [version] = bytes.words().ok_or(TriangleMeshError::Malformed)?;

		if version != VERSION {
			return Err(TriangleMeshError::Version(version));
		}

		bytes.mesh().ok_or(TriangleMeshError::Malformed)
	}
}

/// The bytes that are left to read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
	fn mesh(mut self) -> Option<TriangleMesh> {
		let counts: [u32; 4] = self.words()?;
		let [materials, points, triangles, boxes] = counts.map(|count| count as usize);
		let points: Vec<Vec3> = self
			.rows(points)?
			.map(|point: [u32; 3]| Vec3::from(point.map(f32::from_bits)))
			.collect();
		let triangles: Vec<Triangle> = self
			.rows(triangles)?
			.map(|[a, b, c, material]| Triangle {
				points: [a, b, c],
				material,
			})
			.collect();
		let tree = BoxTree::from_words(self.rows(boxes)?, triangles.len())?;
		let materials: Vec<String> = (0..materials).map(|_| self.name()).collect::<Option<_>>()?;
		let is_known = |triangle: &Triangle| {
			let furthest = triangle.points.iter().max();
			let is_known = furthest.is_some_and(|point| (*point as usize) < points.len());
			is_known && (triangle.material as usize) < materials.len()
		};

		let is_finite = points.iter().all(|point| point.is_finite());

		if tree.is_empty() || !self.0.is_empty() || !is_finite || !triangles.iter().all(is_known) {
			return None;
		}

		Some(TriangleMesh {
			points,
			triangles,
			materials,
			tree,
		})
	}

	fn take(&mut self, count: usize) -> Option<&'a [u8]> {
		let (taken, left) = self.0.split_at_checked(count)?;
		self.0 = left;
		Some(taken)
	}

	fn words<const N: usize>(&mut self) -> Option<[u32; N]> {
		self.rows(1)?.next()
	}

	/// The next `count` rows of `N` numbers.
	fn rows<const N: usize>(
		&mut self,
		count: usize,
	) -> Option<impl Iterator<Item = [u32; N]> + use<'a, N>> {
		let words = self.take(count.checked_mul(size_of::<[u32; N]>())?)?;
		let words = words.as_chunks::<{ size_of::<u32>() }>().0;
		let rows = words.as_chunks::<N>().0.iter();

		Some(rows.map(|row| row.map(u32::from_le_bytes)))
	}

	fn name(&mut self) -> Option<String> {
		let [length] = self.words()?;
		let name = str::from_utf8(self.take(length as usize)?).ok()?;
		Some(name.to_owned())
	}
}
