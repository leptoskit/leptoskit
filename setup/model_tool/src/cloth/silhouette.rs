//! Portable CPU orthographic silhouette rasterizer and multi-view `IoU` scorer comparing
//! resampled cloth LOD meshes (`L0..L3`) against the settled high-resolution cloth.
use crate::kernel::{self, Mesh};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

const SILHOUETTE_SIDE: usize = 256;
const SILHOUETTE_PAD_FRAC: f32 = 0.08;
const WORD_BITS: usize = 64;
const WORD_SHIFT: usize = 6;
const WORD_MASK: usize = 63;

const UP_POLE_COS: f32 = 0.95;
const MIN_SPAN_M: f32 = 1e-4;
const MIN_TRI_AREA: f32 = 1e-6;
const EDGE_COVER_EPS: f32 = -1e-4;
const BOX_CORNERS: usize = 8;

/// Canonical orthographic camera directions (`(name, forward_dir)`) for multi-view LOD `IoU`.
const IOU_VIEWS: [(&str, [f32; 3]); 4] = [
	("front", [0.0, 0.0, -1.0]),
	("rear", [0.0, 0.0, 1.0]),
	("rightShoulder", [-1.0, 0.0, 0.0]),
	("threeQuarter", [-0.66, -0.32, -0.68]),
];

/// Per-view silhouette mask overlap score for one LOD mesh against the settled cloth.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewIou {
	pub view: String,
	pub iou: f64,
	pub settled_pixels: usize,
	pub lod_pixels: usize,
}

struct OrthoCamera {
	name: &'static str,
	right: Vec3,
	up: Vec3,
	min_xy: Vec2,
	inv_span: f32,
}

impl OrthoCamera {
	fn build(name: &'static str, forward_raw: [f32; 3], bounds: [Vec3; 2]) -> Self {
		let forward = Vec3::from_array(forward_raw).normalize();
		let world_up = if forward.y.abs() > UP_POLE_COS {
			Vec3::Z
		} else {
			Vec3::Y
		};

		let right = forward.cross(world_up).normalize();
		let up = right.cross(forward).normalize();
		let mut min_proj = Vec2::splat(f32::INFINITY);
		let mut max_proj = Vec2::splat(f32::NEG_INFINITY);

		for corner_mask in 0..BOX_CORNERS {
			let corner = Vec3::new(
				bounds[corner_mask & 1].x,
				bounds[(corner_mask >> 1) & 1].y,
				bounds[(corner_mask >> 2) & 1].z,
			);
			let proj = Vec2::new(corner.dot(right), corner.dot(up));
			min_proj = min_proj.min(proj);
			max_proj = max_proj.max(proj);
		}

		let span = (max_proj - min_proj).max_element().max(MIN_SPAN_M);
		let total_span = span * (1.0 + 2.0 * SILHOUETTE_PAD_FRAC);
		let center = (min_proj + max_proj) * 0.5;
		let origin = center - Vec2::splat(0.5 * total_span);

		Self {
			name,
			right,
			up,
			min_xy: origin,
			inv_span: SILHOUETTE_SIDE as f32 / total_span,
		}
	}

	fn project(&self, point: Vec3) -> Vec2 {
		let proj = Vec2::new(point.dot(self.right), point.dot(self.up));
		(proj - self.min_xy) * self.inv_span
	}
}

fn edge_fn(first: Vec2, second: Vec2, point: Vec2) -> f32 {
	(second.x - first.x) * (point.y - first.y) - (second.y - first.y) * (point.x - first.x)
}

fn triangle_pixel_bounds(projected: [Vec2; 3], last_pixel: isize) -> [isize; 4] {
	let left = (libm::floorf(projected[0].x.min(projected[1].x).min(projected[2].x)) as isize)
		.clamp(0, last_pixel);
	let right = (libm::ceilf(projected[0].x.max(projected[1].x).max(projected[2].x)) as isize)
		.clamp(0, last_pixel);
	let top = (libm::floorf(projected[0].y.min(projected[1].y).min(projected[2].y)) as isize)
		.clamp(0, last_pixel);
	let bottom = (libm::ceilf(projected[0].y.max(projected[1].y).max(projected[2].y)) as isize)
		.clamp(0, last_pixel);
	[left, right, top, bottom]
}

/// Scans one projected triangle's pixel bounding box and sets covered bits in the packed
/// `256 × 256` silhouette mask using double-sided signed edge functions.
fn rasterize_triangle(projected: [Vec2; 3], last_pixel: isize, bits: &mut [u64]) {
	let area = edge_fn(projected[0], projected[1], projected[2]);

	if area.abs() <= MIN_TRI_AREA {
		return;
	}

	let sign = if area > 0. { 1.0 } else { -1.0 };
	let [left, right, top, bottom] = triangle_pixel_bounds(projected, last_pixel);

	for row_px in top..=bottom {
		let center_y = row_px as f32 + 0.5;

		for col_px in left..=right {
			let sample = Vec2::new(col_px as f32 + 0.5, center_y);
			let edge0 = edge_fn(projected[0], projected[1], sample) * sign;
			let edge1 = edge_fn(projected[1], projected[2], sample) * sign;
			let edge2 = edge_fn(projected[2], projected[0], sample) * sign;

			if edge0 >= EDGE_COVER_EPS && edge1 >= EDGE_COVER_EPS && edge2 >= EDGE_COVER_EPS {
				let idx = (row_px as usize) * SILHOUETTE_SIDE + col_px as usize;
				bits[idx >> WORD_SHIFT] |= 1_u64 << (idx & WORD_MASK);
			}
		}
	}
}

fn rasterize_silhouette(mesh: &Mesh, cam: &OrthoCamera) -> Vec<u64> {
	let words = (SILHOUETTE_SIDE * SILHOUETTE_SIDE).div_ceil(WORD_BITS);
	let mut bits = vec![0_u64; words];
	let last_pixel = (SILHOUETTE_SIDE - 1) as isize;

	for face in &mesh.faces {
		let projected = face.map(|corner| cam.project(mesh.points[corner.point]));
		rasterize_triangle(projected, last_pixel, &mut bits);
	}

	bits
}

fn mask_iou(first: &[u64], second: &[u64]) -> (f64, usize, usize) {
	let mut inter = 0_usize;
	let mut union = 0_usize;
	let mut count_a = 0_usize;
	let mut count_b = 0_usize;

	for (&word_a, &word_b) in first.iter().zip(second) {
		inter += (word_a & word_b).count_ones() as usize;
		union += (word_a | word_b).count_ones() as usize;
		count_a += word_a.count_ones() as usize;
		count_b += word_b.count_ones() as usize;
	}

	let iou = if union > 0 {
		inter as f64 / union as f64
	} else {
		1.0
	};

	(iou, count_a, count_b)
}

/// Precomputed reference silhouette masks of the settled cloth across all canonical views.
pub struct SilhouetteSuite {
	cameras: Vec<OrthoCamera>,
	reference_masks: Vec<Vec<u64>>,
}

impl SilhouetteSuite {
	/// Rasterizes the settled cloth once across all canonical views with a shared crop.
	pub fn from_settled(settled: &Mesh) -> Self {
		let bounds = kernel::bounds(settled.points.iter().copied());
		let cameras: Vec<OrthoCamera> = IOU_VIEWS
			.iter()
			.map(|&(name, dir)| OrthoCamera::build(name, dir, bounds))
			.collect();
		let reference_masks = cameras
			.iter()
			.map(|cam| rasterize_silhouette(settled, cam))
			.collect();

		Self {
			cameras,
			reference_masks,
		}
	}

	/// Scores one LOD mesh against the reference masks, returning `(min_iou, mean_iou, views)`.
	pub fn score_lod(&self, lod: &Mesh) -> (f64, f64, Vec<ViewIou>) {
		let mut views = Vec::with_capacity(self.cameras.len());
		let mut min_iou = 1.0_f64;
		let mut sum_iou = 0.0_f64;

		for (cam, ref_mask) in self.cameras.iter().zip(&self.reference_masks) {
			let lod_mask = rasterize_silhouette(lod, cam);
			let (iou, settled_pixels, lod_pixels) = mask_iou(ref_mask, &lod_mask);
			min_iou = min_iou.min(iou);
			sum_iou += iou;
			views.push(ViewIou {
				view: cam.name.to_owned(),
				iou,
				settled_pixels,
				lod_pixels,
			});
		}

		let mean_iou = sum_iou / self.cameras.len() as f64;
		(min_iou, mean_iou, views)
	}
}
