//! Deterministic CSR spatial-hash self-contact solver and exact self-crossing detector.
//!
//! Uses counting-sorted fixed-order hash buckets and Jacobi per-vertex displacements so
//! output is bit-for-bit identical across host thread counts and `wasm32-unknown-unknown`.
use super::{
	intersect::{ClosestTriPoint, closest_point_triangle, triangles_intersect},
	panel::ClothPanel,
};
use crate::kernel::Mesh;
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;

const VERT_HASH_BUCKETS: usize = 8192;
const TRI_HASH_BUCKETS: usize = 4096;
const TRI_CELL_MIN_M: f32 = 0.025;
const SELF_AUDIT_CELL_M: f32 = 0.032;

const HASH_P1: i32 = 73_856_093;
const HASH_P2: i32 = 19_349_663;
const HASH_P3: i32 = 83_492_791;

const MIN_LEN_EPS: f32 = 1e-7;
const MIN_DIST_SQ_EPS: f32 = 1e-12;
const MIN_CELL_M: f32 = 1e-4;
const TRI_CELL_GAP_MULT: f32 = 3.0;
const TRI_PUSH_GAIN: f32 = 0.55;
#[cfg(feature = "host")]
const PARALLEL_CHUNK: usize = 64;

/// Reusable deterministic CSR spatial hash buffers for zero-allocation substep self-contact.
pub struct SelfContactScratch {
	vert_counts: Vec<usize>,
	vert_offsets: Vec<usize>,
	vert_entries: Vec<u32>,
	tri_counts: Vec<usize>,
	tri_offsets: Vec<usize>,
	tri_entries: Vec<u32>,
	tri_cells: Vec<(usize, u32)>,
	pos_snap: Vec<Vec3>,
}

impl SelfContactScratch {
	/// Allocates scratch buffers sized for one cloth panel.
	pub fn new(vert_count: usize, face_count: usize) -> Self {
		Self {
			vert_counts: vec![0; VERT_HASH_BUCKETS],
			vert_offsets: vec![0; VERT_HASH_BUCKETS + 1],
			vert_entries: vec![0; vert_count],
			tri_counts: vec![0; TRI_HASH_BUCKETS],
			tri_offsets: vec![0; TRI_HASH_BUCKETS + 1],
			tri_entries: Vec::with_capacity(face_count * 4),
			tri_cells: Vec::with_capacity(face_count * 4),
			pos_snap: vec![Vec3::ZERO; vert_count],
		}
	}
}

/// Detected non-adjacent self-intersecting triangle pair with both face centroids.
pub(super) struct SelfCrossingHit {
	pub(super) first_face: usize,
	pub(super) second_face: usize,
	pub(super) first_center_m: [f32; 3],
	pub(super) second_center_m: [f32; 3],
}

fn cell_hash(cell_x: i32, cell_y: i32, cell_z: i32, mask: usize) -> usize {
	let hash = cell_x
		.wrapping_mul(HASH_P1)
		.wrapping_add(cell_y.wrapping_mul(HASH_P2))
		.wrapping_add(cell_z.wrapping_mul(HASH_P3));
	(hash as usize) & mask
}

fn quantize(val: f32, inv_cell: f32) -> i32 {
	libm::floorf(val * inv_cell) as i32
}

fn is_non_adjacent(idx_a: usize, idx_b: usize, cols: usize) -> bool {
	let (row_a, col_a) = (idx_a / cols, idx_a % cols);
	let (row_b, col_b) = (idx_b / cols, idx_b % cols);
	row_a.abs_diff(row_b) > 1 || col_a.abs_diff(col_b) > 1
}

fn prefix_sum_buckets(counts: &mut [usize], offsets: &mut [usize]) -> usize {
	let mut cursor = 0;

	for bucket in 0..counts.len() {
		offsets[bucket] = cursor;
		cursor += counts[bucket];
		counts[bucket] = offsets[bucket];
	}

	offsets[counts.len()] = cursor;
	cursor
}

fn build_vertex_hash(positions: &[Vec3], inv_vert: f32, scratch: &mut SelfContactScratch) {
	let mask = VERT_HASH_BUCKETS - 1;
	scratch.vert_counts.fill(0);

	for &point in positions {
		let bucket = cell_hash(
			quantize(point.x, inv_vert),
			quantize(point.y, inv_vert),
			quantize(point.z, inv_vert),
			mask,
		);
		scratch.vert_counts[bucket] += 1;
	}

	prefix_sum_buckets(&mut scratch.vert_counts, &mut scratch.vert_offsets);

	for (idx, &point) in positions.iter().enumerate() {
		let bucket = cell_hash(
			quantize(point.x, inv_vert),
			quantize(point.y, inv_vert),
			quantize(point.z, inv_vert),
			mask,
		);
		let slot = scratch.vert_counts[bucket];
		scratch.vert_entries[slot] = idx as u32;
		scratch.vert_counts[bucket] = slot + 1;
	}
}

fn insert_face_cells(
	face_idx: u32,
	bounds_lo: [i32; 3],
	bounds_hi: [i32; 3],
	counts: &mut [usize],
	tri_cells: &mut Vec<(usize, u32)>,
) {
	let mask = TRI_HASH_BUCKETS - 1;

	for cell_x in bounds_lo[0]..=bounds_hi[0] {
		for cell_y in bounds_lo[1]..=bounds_hi[1] {
			for cell_z in bounds_lo[2]..=bounds_hi[2] {
				let bucket = cell_hash(cell_x, cell_y, cell_z, mask);
				counts[bucket] += 1;
				tri_cells.push((bucket, face_idx));
			}
		}
	}
}

fn build_triangle_hash(
	positions: &[Vec3],
	faces: &[[usize; 3]],
	self_gap_m: f32,
	inv_tri: f32,
	scratch: &mut SelfContactScratch,
) {
	let pad = Vec3::splat(self_gap_m);
	scratch.tri_counts.fill(0);
	scratch.tri_cells.clear();

	for (face_idx, &[vert_a, vert_b, vert_c]) in faces.iter().enumerate() {
		let bmin = positions[vert_a]
			.min(positions[vert_b])
			.min(positions[vert_c])
			- pad;
		let bmax = positions[vert_a]
			.max(positions[vert_b])
			.max(positions[vert_c])
			+ pad;
		let lower = [
			quantize(bmin.x, inv_tri),
			quantize(bmin.y, inv_tri),
			quantize(bmin.z, inv_tri),
		];
		let upper = [
			quantize(bmax.x, inv_tri),
			quantize(bmax.y, inv_tri),
			quantize(bmax.z, inv_tri),
		];
		insert_face_cells(
			face_idx as u32,
			lower,
			upper,
			&mut scratch.tri_counts,
			&mut scratch.tri_cells,
		);
	}

	let total = prefix_sum_buckets(&mut scratch.tri_counts, &mut scratch.tri_offsets);
	scratch.tri_entries.resize(total, 0);

	for &(bucket, face_idx) in &scratch.tri_cells {
		let slot = scratch.tri_counts[bucket];
		scratch.tri_entries[slot] = face_idx;
		scratch.tri_counts[bucket] = slot + 1;
	}
}

struct QueryParams<'a> {
	cols: usize,
	self_gap_m: f32,
	gap_sq: f32,
	inv_vert: f32,
	inv_tri: f32,
	faces: &'a [[usize; 3]],
}

struct RepulsionAcc {
	idx: usize,
	point: Vec3,
	corr: Vec3,
	hits: usize,
}

fn tri_push_direction(point: Vec3, closest: ClosestTriPoint, tri: [Vec3; 3], dist: f32) -> Vec3 {
	if dist > MIN_LEN_EPS {
		(point - closest.point) / dist
	} else {
		(tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero()
	}
}

impl QueryParams<'_> {
	fn accumulate_vert_bucket(
		&self,
		bucket: usize,
		scratch: &SelfContactScratch,
		acc: &mut RepulsionAcc,
	) {
		let start = scratch.vert_offsets[bucket];
		let end = scratch.vert_offsets[bucket + 1];

		for &other_u32 in &scratch.vert_entries[start..end] {
			let other = other_u32 as usize;

			if other == acc.idx || !is_non_adjacent(acc.idx, other, self.cols) {
				continue;
			}

			let diff = acc.point - scratch.pos_snap[other];
			let dist_sq = diff.length_squared();

			if dist_sq < self.gap_sq && dist_sq > MIN_DIST_SQ_EPS {
				let dist = dist_sq.sqrt();
				acc.corr += diff * (0.5 * (self.self_gap_m - dist) / dist);
				acc.hits += 1;
			}
		}
	}

	/// Accumulates vertex-triangle repulsion from every non-adjacent cloth face hashed into
	/// `acc.point`'s triangle cell so thin cloth layers never cross through face interiors.
	fn accumulate_tri_contacts(&self, scratch: &SelfContactScratch, acc: &mut RepulsionAcc) {
		let bucket = cell_hash(
			quantize(acc.point.x, self.inv_tri),
			quantize(acc.point.y, self.inv_tri),
			quantize(acc.point.z, self.inv_tri),
			TRI_HASH_BUCKETS - 1,
		);
		let start = scratch.tri_offsets[bucket];
		let end = scratch.tri_offsets[bucket + 1];

		for &face_u32 in &scratch.tri_entries[start..end] {
			let [vert_a, vert_b, vert_c] = self.faces[face_u32 as usize];

			if !is_non_adjacent(acc.idx, vert_a, self.cols)
				|| !is_non_adjacent(acc.idx, vert_b, self.cols)
				|| !is_non_adjacent(acc.idx, vert_c, self.cols)
			{
				continue;
			}

			let tri = [
				scratch.pos_snap[vert_a],
				scratch.pos_snap[vert_b],
				scratch.pos_snap[vert_c],
			];
			let closest = closest_point_triangle(acc.point, tri);

			if closest.dist_sq >= self.gap_sq {
				continue;
			}

			let dist = closest.dist_sq.sqrt();
			let push_dir = tri_push_direction(acc.point, closest, tri, dist);
			acc.corr += push_dir * (TRI_PUSH_GAIN * (self.self_gap_m - dist));
			acc.hits += 1;
		}
	}
}

fn vertex_self_repulsion(
	idx: usize,
	params: &QueryParams<'_>,
	scratch: &SelfContactScratch,
) -> (Vec3, usize) {
	let point = scratch.pos_snap[idx];
	let mut acc = RepulsionAcc {
		idx,
		point,
		corr: Vec3::ZERO,
		hits: 0,
	};
	let base_x = quantize(point.x, params.inv_vert);
	let base_y = quantize(point.y, params.inv_vert);
	let base_z = quantize(point.z, params.inv_vert);
	let mask = VERT_HASH_BUCKETS - 1;

	for step_x in -1..=1 {
		for step_y in -1..=1 {
			for step_z in -1..=1 {
				let bucket = cell_hash(base_x + step_x, base_y + step_y, base_z + step_z, mask);
				params.accumulate_vert_bucket(bucket, scratch, &mut acc);
			}
		}
	}

	params.accumulate_tri_contacts(scratch, &mut acc);

	if acc.hits > 1 {
		acc.corr /= acc.hits as f32;
	}

	(acc.corr, acc.hits)
}

/// Resolves non-adjacent cloth vertex-vertex and vertex-triangle proximity violations
/// below `self_gap_m` via deterministic parallel Jacobi displacement.
pub fn resolve_self_contacts(
	pos: &mut [Vec3],
	inv_mass: &[f32],
	panel: &ClothPanel,
	self_gap_m: f32,
	scratch: &mut SelfContactScratch,
) -> usize {
	if self_gap_m <= 0. {
		return 0;
	}

	let inv_vert = 1. / self_gap_m.max(MIN_CELL_M);
	let tri_cell = TRI_CELL_MIN_M.max(self_gap_m * TRI_CELL_GAP_MULT);
	let inv_tri = 1. / tri_cell;

	scratch.pos_snap.copy_from_slice(pos);
	build_vertex_hash(pos, inv_vert, scratch);
	build_triangle_hash(pos, &panel.faces, self_gap_m, inv_tri, scratch);

	let params = QueryParams {
		cols: panel.cols,
		self_gap_m,
		gap_sq: self_gap_m * self_gap_m,
		inv_vert,
		inv_tri,
		faces: &panel.faces,
	};

	let evaluate = |idx: usize| {
		if inv_mass[idx] == 0. {
			(Vec3::ZERO, 0)
		} else {
			vertex_self_repulsion(idx, &params, scratch)
		}
	};

	#[cfg(feature = "host")]
	let results: Vec<(Vec3, usize)> = (0..pos.len())
		.into_par_iter()
		.with_min_len(PARALLEL_CHUNK)
		.map(evaluate)
		.collect();

	#[cfg(not(feature = "host"))]
	let results: Vec<(Vec3, usize)> = (0..pos.len()).map(evaluate).collect();

	let mut resolved = 0_usize;

	for (idx, (corr, hits)) in results.into_iter().enumerate() {
		if hits > 0 {
			pos[idx] += corr;
			resolved += hits;
		}
	}

	resolved
}

fn shares_vertex(first: [usize; 3], second: [usize; 3]) -> bool {
	first[0] == second[0]
		|| first[0] == second[1]
		|| first[0] == second[2]
		|| first[1] == second[0]
		|| first[1] == second[1]
		|| first[1] == second[2]
		|| first[2] == second[0]
		|| first[2] == second[1]
		|| first[2] == second[2]
}

fn tri_centroid(tri: [Vec3; 3]) -> [f32; 3] {
	((tri[0] + tri[1] + tri[2]) / 3.0).to_array()
}

fn tri_cell_bounds(tri: [Vec3; 3], inv_cell: f32) -> ([i32; 3], [i32; 3]) {
	let bmin = tri[0].min(tri[1]).min(tri[2]);
	let bmax = tri[0].max(tri[1]).max(tri[2]);
	let lower = [
		quantize(bmin.x, inv_cell),
		quantize(bmin.y, inv_cell),
		quantize(bmin.z, inv_cell),
	];
	let upper = [
		quantize(bmax.x, inv_cell),
		quantize(bmax.y, inv_cell),
		quantize(bmax.z, inv_cell),
	];
	(lower, upper)
}

struct AuditTriGrid {
	inv_cell: f32,
	offsets: Vec<usize>,
	entries: Vec<u32>,
}

struct CandidateQuery<'a> {
	tri_idx: usize,
	ids_first: [usize; 3],
	face_ids: &'a [[usize; 3]],
	out: Vec<usize>,
}

impl AuditTriGrid {
	fn build(tris: &[[Vec3; 3]]) -> Self {
		let inv_cell = 1. / SELF_AUDIT_CELL_M;
		let mut counts = vec![0_usize; TRI_HASH_BUCKETS];
		let mut tri_cells: Vec<(usize, u32)> = Vec::with_capacity(tris.len() * 4);

		for (idx, &tri) in tris.iter().enumerate() {
			let (lower, upper) = tri_cell_bounds(tri, inv_cell);
			insert_face_cells(idx as u32, lower, upper, &mut counts, &mut tri_cells);
		}

		let mut offsets = vec![0_usize; TRI_HASH_BUCKETS + 1];
		let total = prefix_sum_buckets(&mut counts, &mut offsets);
		let mut entries = vec![0_u32; total];

		for &(bucket, idx) in &tri_cells {
			entries[counts[bucket]] = idx;
			counts[bucket] += 1;
		}

		Self {
			inv_cell,
			offsets,
			entries,
		}
	}

	fn query_candidates(
		&self,
		tri_idx: usize,
		tri: [Vec3; 3],
		face_ids: &[[usize; 3]],
	) -> Vec<usize> {
		let (lower, upper) = tri_cell_bounds(tri, self.inv_cell);
		let mut query = CandidateQuery {
			tri_idx,
			ids_first: face_ids[tri_idx],
			face_ids,
			out: Vec::new(),
		};

		for cell_x in lower[0]..=upper[0] {
			for cell_y in lower[1]..=upper[1] {
				self.scan_z_column([cell_x, cell_y], [lower[2], upper[2]], &mut query);
			}
		}

		query.out.sort_unstable();
		query.out.dedup();
		query.out
	}

	fn scan_z_column(&self, xy: [i32; 2], z_span: [i32; 2], query: &mut CandidateQuery<'_>) {
		let mask = TRI_HASH_BUCKETS - 1;

		for cell_z in z_span[0]..=z_span[1] {
			let bucket = cell_hash(xy[0], xy[1], cell_z, mask);
			self.collect_bucket(bucket, query);
		}
	}

	fn collect_bucket(&self, bucket: usize, query: &mut CandidateQuery<'_>) {
		for &other_u32 in &self.entries[self.offsets[bucket]..self.offsets[bucket + 1]] {
			let other = other_u32 as usize;

			if other > query.tri_idx && !shares_vertex(query.ids_first, query.face_ids[other]) {
				query.out.push(other);
			}
		}
	}
}

/// Detects all non-adjacent self-intersecting triangle pairs in `mesh` via deterministic spatial hashing.
pub(super) fn detect_self_crossings(mesh: &Mesh) -> Vec<SelfCrossingHit> {
	let face_ids: Vec<[usize; 3]> = mesh
		.faces
		.iter()
		.map(|face| face.map(|corner| corner.point))
		.collect();
	let tris: Vec<[Vec3; 3]> = face_ids
		.iter()
		.map(|ids| ids.map(|id| mesh.points[id]))
		.collect();
	let grid = AuditTriGrid::build(&tris);

	let check_tri = |tri_idx: usize| -> Vec<usize> {
		grid.query_candidates(tri_idx, tris[tri_idx], &face_ids)
			.into_iter()
			.filter(|&other| triangles_intersect(tris[tri_idx], tris[other]))
			.collect()
	};

	#[cfg(feature = "host")]
	let per_tri: Vec<Vec<usize>> = (0..tris.len()).into_par_iter().map(check_tri).collect();
	#[cfg(not(feature = "host"))]
	let per_tri: Vec<Vec<usize>> = (0..tris.len()).map(check_tri).collect();

	let mut hits = Vec::new();

	for (first_face, others) in per_tri.into_iter().enumerate() {
		for second_face in others {
			hits.push(SelfCrossingHit {
				first_face,
				second_face,
				first_center_m: tri_centroid(tris[first_face]),
				second_center_m: tri_centroid(tris[second_face]),
			});
		}
	}

	hits
}
