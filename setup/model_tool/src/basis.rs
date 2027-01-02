//! A neutral surface with the ways it varies: what a fit chooses a shape from. One file
//! holds the welded points, the faces with their texture coordinates, the modes, the marks
//! that traces name, and the named regions that a warp can hold still.
//!
//! The file is `LKSB`, the version, the length of a JSON header, the header padded with
//! spaces to four bytes, and then little-endian arrays: points, face corners, texture
//! coordinates of every corner, and the points' moves of every mode.
use crate::{
	kernel::{self, Corner, Mesh},
	package::Buffers,
	spread,
	strict::{self, Fault},
	verify,
};
use glam::{DVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAGIC: &[u8; 4] = b"LKSB";
const FORMAT: u32 = 1;
const PREFIX_BYTES: usize = 12;
/// Half of what 16-bit indices reach, so that an export can split points at seams.
pub const MAX_POINTS: usize = 1 << 15;
pub const MAX_FACES: usize = 1 << 16;
pub const MAX_MODES: usize = 64;
/// A camera has seven freedoms, and a mark gives two numbers.
pub const MARKS: [usize; 2] = [6, 512];
pub const MAX_REGIONS: usize = 64;
/// Marks that no face joins, for an edge with one face.
pub const NOBODY: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Header {
	points: usize,
	faces: usize,
	/// One standard deviation of each mode, in the units of its moves.
	sigma: Vec<f64>,
	/// The points that the marks of a trace sit on, in the order that traces list them.
	marks: Vec<u32>,
	/// Two marks. The distance between them is what errors are measured against.
	span: [usize; 2],
	regions: BTreeMap<String, Vec<u32>>,
}

/// An edge of the surface with the faces on either side of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
	pub ends: [u32; 2],
	pub faces: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct Basis {
	pub points: Vec<DVec3>,
	pub faces: Vec<[Corner; 3]>,
	/// The move of every point for one standard deviation of each mode.
	pub modes: Vec<Vec<DVec3>>,
	pub marks: Vec<u32>,
	pub span: [usize; 2],
	pub regions: BTreeMap<String, Vec<u32>>,
	pub edges: Vec<Edge>,
	/// Whether the surface has no open edge.
	pub closed: bool,
}

/// What a basis is made of, before it is checked.
pub struct Parts {
	pub points: Vec<Vec3>,
	/// The point and the texture coordinate of every corner.
	pub faces: Vec<[Corner; 3]>,
	pub modes: Vec<Vec<Vec3>>,
	pub sigma: Vec<f64>,
	pub marks: Vec<u32>,
	pub span: [usize; 2],
	pub regions: BTreeMap<String, Vec<u32>>,
}

fn put(bytes: &mut Vec<u8>, values: impl IntoIterator<Item = f32>) {
	bytes.extend(
		values
			.into_iter()
			.flat_map(|value| (value + 0.).to_le_bytes()),
	);
}

impl Parts {
	/// The file that [`Basis::read`] reads.
	pub fn to_bytes(&self) -> Vec<u8> {
		let header = Header {
			points: self.points.len(),
			faces: self.faces.len(),
			sigma: self.sigma.clone(),
			marks: self.marks.clone(),
			span: self.span,
			regions: self.regions.clone(),
		};
		let mut text = serde_json::to_vec(&header).expect("a header serialises to JSON");
		text.resize(text.len().next_multiple_of(4), b' ');
		let mut bytes = MAGIC.to_vec();
		bytes.extend(FORMAT.to_le_bytes());
		bytes.extend((text.len() as u32).to_le_bytes());
		bytes.extend(text);
		put(&mut bytes, self.points.iter().flat_map(Vec3::to_array));
		let corners = self.faces.iter().flatten();
		bytes.extend(
			corners
				.clone()
				.flat_map(|corner| (corner.point as u32).to_le_bytes()),
		);
		put(&mut bytes, corners.flat_map(|corner| corner.uv));

		for mode in &self.modes {
			put(&mut bytes, mode.iter().flat_map(Vec3::to_array));
		}

		bytes
	}
}

/// Takes arrays off the front of a file.
struct Arrays<'a>(&'a [u8]);

impl Arrays<'_> {
	fn words<const N: usize>(&mut self, count: usize) -> Vec<[[u8; 4]; N]> {
		let (taken, rest) = self.0.split_at(count * N * 4);
		self.0 = rest;
		let words = taken.as_chunks::<4>().0;
		words.as_chunks().0.to_vec()
	}

	fn floats<const N: usize>(&mut self, count: usize) -> Vec<[f32; N]> {
		self.words(count)
			.into_iter()
			.map(|words| words.map(f32::from_le_bytes))
			.collect()
	}
}

fn within(path: &str, count: usize, [low, high]: [usize; 2]) -> Result<(), Fault> {
	if (low..=high).contains(&count) {
		return Ok(());
	}

	Err(Fault::at(
		path,
		format!("`{path}` counts {count}, and must be {low} to {high}"),
	))
}

impl Header {
	fn check(&self) -> Result<(), Fault> {
		within("points", self.points, [4, MAX_POINTS])?;
		within("faces", self.faces, [4, MAX_FACES])?;
		within("sigma", self.sigma.len(), [1, MAX_MODES])?;
		within("marks", self.marks.len(), MARKS)?;
		within("regions", self.regions.len(), [0, MAX_REGIONS])?;

		if let Some(mode) = self.sigma.iter().position(|&s| !(s > 0. && s.is_finite())) {
			return Err(Fault::at(
				format!("sigma[{mode}]"),
				"a standard deviation must be above 0",
			));
		}

		let outside = |list: &[u32]| list.iter().position(|&at| at as usize >= self.points);

		if let Some(mark) = outside(&self.marks) {
			return Err(Fault::at(
				format!("marks[{mark}]"),
				"the mark names a point that is not there",
			));
		}

		for (name, members) in &self.regions {
			if members.is_empty() || outside(members).is_some() {
				return Err(Fault::at(
					format!("regions.{name}"),
					"a region must name points, and only points that are there",
				));
			}
		}

		let [first, last] = self.span;

		if first == last || first.max(last) >= self.marks.len() {
			return Err(Fault::at("span", "must name two different marks"));
		}

		Ok(())
	}

	fn payload(&self) -> usize {
		let points = self.points * 3;
		let corners = self.faces * 3;
		(points + corners + corners * 2 + points * self.sigma.len()) * 4
	}
}

// Every edge once, in the order that the faces first meet it.
fn edges(faces: &[[Corner; 3]]) -> Vec<Edge> {
	let mut ids = rustc_hash::FxHashMap::default();
	ids.reserve(faces.len() * 3 / 2);
	let mut edges: Vec<Edge> = Vec::with_capacity(faces.len() * 3 / 2);

	for (face, corners) in faces.iter().enumerate() {
		for side in 0..3 {
			let ends = [corners[side], corners[(side + 1) % 3]].map(|corner| corner.point as u32);
			let key = [ends[0].min(ends[1]), ends[0].max(ends[1])];
			let id = *ids.entry(key).or_insert_with(|| {
				edges.push(Edge {
					ends,
					faces: [NOBODY; 2],
				});
				edges.len() - 1
			});
			let sides = &mut edges[id].faces;
			sides[usize::from(sides[0] != NOBODY)] = face as u32;
		}
	}

	edges
}

impl Basis {
	/// Reads a file and proves that a fit can rest on it: a welded surface without tangles,
	/// every number finite, and every name inside it.
	pub fn read(bytes: &[u8]) -> Result<Self, Fault> {
		let whole = |message: &str| Fault::at("", message);
		let (prefix, rest) = bytes
			.split_first_chunk::<PREFIX_BYTES>()
			.ok_or_else(|| whole("the file ends before its header"))?;
		let words = prefix.as_chunks::<4>().0;

		if &words[0] != MAGIC || u32::from_le_bytes(words[1]) != FORMAT {
			return Err(whole("the file is not a shape basis of version 1"));
		}

		let (text, rest) = rest
			.split_at_checked(u32::from_le_bytes(words[2]) as usize)
			.ok_or_else(|| whole("the file ends inside its header"))?;
		let text = std::str::from_utf8(text).map_err(|_| whole("the header is not UTF-8"))?;
		let header: Header = strict::parse(text).and_then(strict::read)?;
		header.check()?;

		if rest.len() != header.payload() {
			return Err(whole(&format!(
				"{} bytes follow the header, which declares {}",
				rest.len(),
				header.payload()
			)));
		}

		Self::of(header.parts(Arrays(rest))?)
	}

	fn of(parts: Parts) -> Result<Self, Fault> {
		let scaled = |(mode, &sigma): (&Vec<Vec3>, &f64)| -> Vec<DVec3> {
			mode.iter().map(|way| way.as_dvec3() * sigma).collect()
		};
		let edges = edges(&parts.faces);
		let closed = edges.iter().all(|edge| edge.faces[1] != NOBODY);
		let mesh = Mesh {
			points: parts.points,
			normals: Vec::new(),
			faces: parts.faces,
		};
		verify::check_mesh_seams(&mesh, closed)
			.map_err(|broken| Fault::at("faces", broken.to_string()))?;
		let mut used = vec![false; mesh.points.len()];

		for corner in mesh.faces.iter().flatten() {
			used[corner.point] = true;
		}

		if let Some(loose) = used.iter().position(|used| !used) {
			return Err(Fault::at("points", format!("no face uses point {loose}")));
		}

		Ok(Self {
			points: mesh.points.iter().map(|point| point.as_dvec3()).collect(),
			faces: mesh.faces,
			modes: parts.modes.iter().zip(&parts.sigma).map(scaled).collect(),
			marks: parts.marks,
			span: parts.span,
			regions: parts.regions,
			edges,
			closed,
		})
	}

	/// The middle of the neutral shape.
	pub fn middle(&self) -> DVec3 {
		let (low, high) = self.points.iter().fold(
			(DVec3::INFINITY, DVec3::NEG_INFINITY),
			|(low, high), &point| (low.min(point), high.max(point)),
		);
		(low + high) / 2.
	}

	/// The distance that errors are measured against, on a shape of this basis.
	pub fn span_of(&self, points: &[DVec3]) -> f64 {
		let [first, last] = self.span.map(|mark| points[self.marks[mark] as usize]);
		(last - first).length()
	}

	/// A shape of this basis as an export holds it: rounded, shaded, and proved to fold
	/// nowhere that the neutral shape does not.
	pub fn mesh(&self, points: &[DVec3]) -> Result<Mesh, String> {
		let points: Vec<Vec3> = points.iter().map(|point| point.as_vec3() + 0.).collect();

		for (at, face) in self.faces.iter().enumerate() {
			let [a, b, c] = face.map(|corner| points[corner.point].as_dvec3());
			let front = (b - a).cross(c - a);
			let [a, b, c] = face.map(|corner| self.points[corner.point]);

			let agreement = front.dot((b - a).cross(c - a));

			// What is no number agrees with nothing.
			if agreement.is_nan() || agreement <= 0. {
				return Err(format!("face {at} is turned over or has no area"));
			}
		}

		let mesh =
			kernel::shade(points, self.faces.clone()).map_err(|error| format!("{error:#}"))?;
		verify::check_mesh_seams(&mesh, self.closed).map_err(|broken| broken.to_string())?;
		Ok(mesh)
	}

	/// That shape packed for export, with what every point sees of the sky.
	pub fn pack(&self, points: &[DVec3]) -> Result<Buffers, String> {
		let mesh = self.mesh(points)?;
		Buffers::within(&mesh, &kernel::visibility(&mesh))
			.ok_or_else(|| "its seams split it into more than 65,536 vertices".into())
	}

	/// The neutral shape moved by so many standard deviations of each mode.
	pub fn shape(&self, amounts: &[f64]) -> Vec<DVec3> {
		spread::count(self.points.len(), |point| {
			self.modes
				.iter()
				.zip(amounts)
				.fold(self.points[point], |sum, (mode, &amount)| {
					sum + mode[point] * amount
				})
		})
	}
}

impl Header {
	fn parts(self, mut arrays: Arrays) -> Result<Parts, Fault> {
		let points = arrays.floats::<3>(self.points);
		let corners = arrays.words::<1>(self.faces * 3);
		let uvs = arrays.floats::<2>(self.faces * 3);
		let modes: Vec<Vec<[f32; 3]>> = self
			.sigma
			.iter()
			.map(|_| arrays.floats(self.points))
			.collect();
		let finite = |values: &[f32]| values.iter().all(|value| value.is_finite());

		if !finite(points.as_flattened())
			|| !finite(uvs.as_flattened())
			|| !modes.iter().all(|mode| finite(mode.as_flattened()))
		{
			return Err(Fault::at("", "an array holds a number that is not finite"));
		}

		let corners: Vec<_> = corners
			.into_iter()
			.zip(uvs)
			.map(|([point], uv)| Corner {
				point: u32::from_le_bytes(point) as usize,
				uv,
				tangent: [0.; 4],
			})
			.collect();
		let vectors = |values: Vec<[f32; 3]>| values.into_iter().map(Vec3::from_array).collect();
		Ok(Parts {
			points: vectors(points),
			faces: corners.as_chunks().0.to_vec(),
			modes: modes.into_iter().map(vectors).collect(),
			sigma: self.sigma,
			marks: self.marks,
			span: self.span,
			regions: self.regions,
		})
	}
}
