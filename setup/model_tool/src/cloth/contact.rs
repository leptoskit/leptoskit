//! Deterministic collision, penetration, self-crossing, pin-drift, warp-stretch, and
//! multi-view silhouette `IoU` verification for settled cloth and all resampled LOD levels.
//!
//! Any body penetration, chair penetration, cloth self-crossing, hard-pin drift `> 2 mm`,
//! p95 warp stretch `> 5%`, or LOD silhouette `IoU` `< 0.95` explicitly fails auditing with
//! status `contact-failure` and full diagnostic coordinates.
pub use super::silhouette::ViewIou;

use super::{
	collider::{ColliderScene, ColliderTree, closest_point_triangle, triangles_intersect},
	panel::{ClothPanel, pin_and_motion_stats, warp_stretch_stats},
	resample::ResampledLod,
	self_contact::detect_self_crossings,
	silhouette::SilhouetteSuite,
};
use crate::{
	digest,
	failure::{Code, Failure},
	kernel::Mesh,
	package::Buffers,
	verify,
};
use glam::Vec3;
#[cfg(feature = "host")]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fmt;

/// Maximum allowed hard-pin drift in millimetres (`<= 2.0 mm`).
pub const MAX_HARD_PIN_DRIFT_MM: f64 = 2.0;
/// Maximum allowed 95th-percentile warp stretch in percent (`<= 5.0%`).
pub const MAX_P95_WARP_STRETCH_PCT: f64 = 5.0;
/// Minimum allowed silhouette `IoU` for each LOD level (`>= 0.95`).
pub const MIN_LOD_IOU: f64 = 0.95;

const MAX_REPORTED_ISSUES: usize = 32;
const MIN_TANGENT_ALIGNMENT: f32 = 0.25;
const PERCENTILE_P95: usize = 95;
const MM_PER_M: f64 = 1000.0;
const PCT_SCALE: f64 = 100.0;

type FaceHit = (usize, [f32; 3], [f32; 3]);

/// Overall status of the cloth contact & quality audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContactStatus {
	Pass,
	ContactFailure,
}

/// Specific defect flagged inside a [`ContactIssue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContactDefect {
	BodyPenetration,
	ChairPenetration,
	SelfCrossing,
	PinDriftExceeded,
	WarpStretchExceeded,
	LodIouBelowGate,
	InvalidMesh,
}

/// Concrete contact or gate violation with both surface coordinates and frame index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactIssue {
	pub defect: ContactDefect,
	pub mesh_name: String,
	pub frame: usize,
	pub cloth_index: usize,
	pub other_index: usize,
	pub cloth_coord_m: [f32; 3],
	pub other_coord_m: [f32; 3],
	pub magnitude_mm: f64,
}

/// Contact, clearance, manifoldness, and digest summary for one cloth mesh (`settled` or `L0..L3`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshContactSummary {
	pub name: String,
	pub vertices: usize,
	pub triangles: usize,
	pub body_vert_penetrations: usize,
	pub body_tri_intersections: usize,
	pub body_penetrations: usize,
	pub chair_vert_penetrations: usize,
	pub chair_tri_intersections: usize,
	pub chair_penetrations: usize,
	pub self_crossings: usize,
	pub min_body_clearance_mm: f64,
	pub min_chair_clearance_mm: f64,
	pub verify_clean: bool,
	pub buffers_sha256: String,
}

/// Per-LOD contact + fidelity metrics (`L0..L3`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LodContactSummary {
	pub level: usize,
	pub cells: [usize; 2],
	pub clearance_lifts: usize,
	pub contact: MeshContactSummary,
	pub min_iou: f64,
	pub mean_iou: f64,
	pub views: Vec<ViewIou>,
	pub surface_rms_mm: f64,
	pub surface_p95_mm: f64,
}

/// Complete collision, stretch, pin-drift, and 4-LOD fidelity report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactReport {
	pub status: ContactStatus,
	pub passed: bool,
	pub frame: usize,
	pub collider_triangles: usize,
	pub hard_pin_count: usize,
	pub max_hard_pin_drift_mm: f64,
	pub mean_free_displacement_mm: f64,
	pub max_free_displacement_mm: f64,
	pub median_warp_stretch_pct: f64,
	pub p95_warp_stretch_pct: f64,
	pub max_warp_stretch_pct: f64,
	pub settled: MeshContactSummary,
	pub lods: Vec<LodContactSummary>,
	pub total_body_penetrations: usize,
	pub total_chair_penetrations: usize,
	pub total_self_crossings: usize,
	pub issues: Vec<ContactIssue>,
}

/// Structured contact-failure error returned by [`require_clean_contact`].
#[derive(Clone, Debug)]
pub struct ContactFailureError {
	pub code: &'static str,
	pub message: String,
	pub report: Box<ContactReport>,
}

impl fmt::Display for ContactFailureError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}: {}", self.code, self.message)
	}
}

impl std::error::Error for ContactFailureError {}

impl ContactFailureError {
	/// Converts this contact audit failure into a CLI [`Failure`].
	pub fn into_cli_failure(self) -> Failure {
		Failure::new(
			Code::CheckFailed,
			format!("{}: {}", self.code, self.message),
			"fix initial cloth placement, pin weights, or LOD clearance projection and re-run settle",
		)
		.measured(json!(self.report))
	}
}

fn tri_centroid(tri: [Vec3; 3]) -> [f32; 3] {
	((tri[0] + tri[1] + tri[2]) / 3.0).to_array()
}

struct ColliderAudit {
	vert_penetrations: usize,
	tri_intersections: usize,
	min_clearance_mm: f64,
	issues: Vec<ContactIssue>,
}

fn audit_vertex_penetrations(
	mesh: &Mesh,
	mesh_name: &str,
	frame: usize,
	collider: &ColliderTree,
	defect: ContactDefect,
) -> (usize, f64, Vec<ContactIssue>) {
	let query = |idx: usize| {
		(
			idx,
			mesh.points[idx],
			collider.signed_distance(mesh.points[idx]),
		)
	};

	#[cfg(feature = "host")]
	let vert_hits: Vec<_> = (0..mesh.points.len()).into_par_iter().map(query).collect();
	#[cfg(not(feature = "host"))]
	let vert_hits: Vec<_> = (0..mesh.points.len()).map(query).collect();

	let mut penetrations = 0_usize;
	let mut min_clearance_mm = f64::INFINITY;
	let mut issues = Vec::new();

	for (idx, point, hit) in vert_hits {
		let clear_mm = f64::from(hit.signed_dist) * MM_PER_M;
		min_clearance_mm = min_clearance_mm.min(clear_mm);

		if hit.signed_dist < 0.0 {
			penetrations += 1;

			if issues.len() < MAX_REPORTED_ISSUES {
				issues.push(ContactIssue {
					defect,
					mesh_name: mesh_name.to_owned(),
					frame,
					cloth_index: idx,
					other_index: hit.tri_index as usize,
					cloth_coord_m: point.to_array(),
					other_coord_m: hit.closest_point.to_array(),
					magnitude_mm: -clear_mm,
				});
			}
		}
	}

	if !min_clearance_mm.is_finite() {
		min_clearance_mm = 0.0;
	}

	(penetrations, min_clearance_mm, issues)
}

fn audit_triangle_intersections(
	mesh: &Mesh,
	mesh_name: &str,
	frame: usize,
	collider: &ColliderTree,
	defect: ContactDefect,
	issues: &mut Vec<ContactIssue>,
) -> usize {
	let check_face = |face_idx: usize| -> Vec<FaceHit> {
		let tri = mesh.faces[face_idx].map(|corner| mesh.points[corner.point]);
		let bmin = tri[0].min(tri[1]).min(tri[2]);
		let bmax = tri[0].max(tri[1]).max(tri[2]);
		let mut found = Vec::new();

		collider.aabb_query(bmin, bmax, |other_idx, other_tri| {
			if triangles_intersect(tri, other_tri) {
				found.push((
					other_idx as usize,
					tri_centroid(tri),
					tri_centroid(other_tri),
				));
			}
		});

		found.sort_by_key(|entry| entry.0);
		found
	};

	#[cfg(feature = "host")]
	let tri_hits: Vec<Vec<FaceHit>> = (0..mesh.faces.len())
		.into_par_iter()
		.map(check_face)
		.collect();
	#[cfg(not(feature = "host"))]
	let tri_hits: Vec<Vec<FaceHit>> = (0..mesh.faces.len()).map(check_face).collect();

	let mut intersections = 0_usize;

	for (face_idx, hits) in tri_hits.into_iter().enumerate() {
		for (other_idx, cloth_center, other_center) in hits {
			intersections += 1;

			if issues.len() < MAX_REPORTED_ISSUES {
				issues.push(ContactIssue {
					defect,
					mesh_name: mesh_name.to_owned(),
					frame,
					cloth_index: face_idx,
					other_index: other_idx,
					cloth_coord_m: cloth_center,
					other_coord_m: other_center,
					magnitude_mm: 0.0,
				});
			}
		}
	}

	intersections
}

/// Checks every cloth vertex's signed distance and every cloth triangle's exact intersection
/// against one closed oriented collider tree.
fn audit_against_collider(
	mesh: &Mesh,
	mesh_name: &str,
	frame: usize,
	collider: &ColliderTree,
	defect: ContactDefect,
) -> ColliderAudit {
	let (vert_penetrations, min_clearance_mm, mut issues) =
		audit_vertex_penetrations(mesh, mesh_name, frame, collider, defect);
	let tri_intersections =
		audit_triangle_intersections(mesh, mesh_name, frame, collider, defect, &mut issues);

	ColliderAudit {
		vert_penetrations,
		tri_intersections,
		min_clearance_mm,
		issues,
	}
}

/// Detects all non-adjacent self-intersecting triangle pairs in `mesh` via deterministic spatial hashing.
pub fn audit_self_crossings(
	mesh: &Mesh,
	mesh_name: &str,
	frame: usize,
) -> (usize, Vec<ContactIssue>) {
	let hits = detect_self_crossings(mesh);
	let total = hits.len();
	let issues = hits
		.into_iter()
		.take(MAX_REPORTED_ISSUES)
		.map(|hit| ContactIssue {
			defect: ContactDefect::SelfCrossing,
			mesh_name: mesh_name.to_owned(),
			frame,
			cloth_index: hit.first_face,
			other_index: hit.second_face,
			cloth_coord_m: hit.first_center_m,
			other_coord_m: hit.second_center_m,
			magnitude_mm: 0.0,
		})
		.collect();

	(total, issues)
}

/// Checks one cloth mesh for body penetrations, chair penetrations, self-crossings, and
/// `verify.rs` open-manifold + tangent + canonical-float validity.
pub fn audit_single_mesh(
	mesh: &Mesh,
	name: &str,
	frame: usize,
	scene: &ColliderScene,
) -> (MeshContactSummary, Vec<ContactIssue>) {
	let body = audit_against_collider(
		mesh,
		name,
		frame,
		&scene.body,
		ContactDefect::BodyPenetration,
	);
	let chair = audit_against_collider(
		mesh,
		name,
		frame,
		&scene.chair,
		ContactDefect::ChairPenetration,
	);
	let (self_crossings, self_issues) = audit_self_crossings(mesh, name, frame);

	let buffers = Buffers::of(mesh);
	let seam_ok = verify::check_mesh_seams(mesh, false).is_ok();
	let tangent_ok = verify::check_tangent_frames(mesh, MIN_TANGENT_ALIGNMENT).is_ok();
	let floats_ok = verify::check_canonical_floats(buffers.vertices()).is_ok();
	let verify_clean = seam_ok && tangent_ok && floats_ok;

	let mut issues = Vec::new();
	issues.extend(body.issues);
	issues.extend(chair.issues);
	issues.extend(self_issues);

	if !verify_clean {
		issues.push(ContactIssue {
			defect: ContactDefect::InvalidMesh,
			mesh_name: name.to_owned(),
			frame,
			cloth_index: 0,
			other_index: 0,
			cloth_coord_m: [0.; 3],
			other_coord_m: [0.; 3],
			magnitude_mm: 0.0,
		});
	}

	let summary = MeshContactSummary {
		name: name.to_owned(),
		vertices: mesh.points.len(),
		triangles: mesh.faces.len(),
		body_vert_penetrations: body.vert_penetrations,
		body_tri_intersections: body.tri_intersections,
		body_penetrations: body.vert_penetrations + body.tri_intersections,
		chair_vert_penetrations: chair.vert_penetrations,
		chair_tri_intersections: chair.tri_intersections,
		chair_penetrations: chair.vert_penetrations + chair.tri_intersections,
		self_crossings,
		min_body_clearance_mm: body.min_clearance_mm,
		min_chair_clearance_mm: chair.min_clearance_mm,
		verify_clean,
		buffers_sha256: digest::sha256(&buffers.to_bytes()),
	};

	(summary, issues)
}

fn lod_surface_distance_mm(settled_tree: &ColliderTree, lod: &Mesh) -> (f64, f64) {
	let mut samples_mm = Vec::with_capacity(lod.points.len());
	let mut sum_sq = 0.0_f64;

	for &point in &lod.points {
		let hit = settled_tree.signed_distance(point);
		let dist = if hit.tri_index != u32::MAX {
			(point - hit.closest_point).length()
		} else if settled_tree.triangle_count() > 0 {
			closest_point_triangle(point, settled_tree.triangle(0))
				.dist_sq
				.sqrt()
		} else {
			0.0
		};

		let dist_mm = f64::from(dist) * MM_PER_M;
		sum_sq += dist_mm * dist_mm;
		samples_mm.push(dist_mm);
	}

	samples_mm.sort_by(f64::total_cmp);

	let rms = if samples_mm.is_empty() {
		0.0
	} else {
		libm::sqrt(sum_sq / samples_mm.len() as f64)
	};

	let p95_idx = (samples_mm.len() * PERCENTILE_P95).div_ceil(100).max(1) - 1;
	let p95 = samples_mm.get(p95_idx).copied().unwrap_or(0.0);
	(rms, p95)
}

fn check_settled_thresholds(
	frame: usize,
	max_hard_pin_drift_mm: f64,
	p95_warp_stretch_pct: f64,
	issues: &mut Vec<ContactIssue>,
) {
	if max_hard_pin_drift_mm > MAX_HARD_PIN_DRIFT_MM {
		issues.push(ContactIssue {
			defect: ContactDefect::PinDriftExceeded,
			mesh_name: "settled".to_owned(),
			frame,
			cloth_index: 0,
			other_index: 0,
			cloth_coord_m: [0.; 3],
			other_coord_m: [0.; 3],
			magnitude_mm: max_hard_pin_drift_mm,
		});
	}

	if p95_warp_stretch_pct > MAX_P95_WARP_STRETCH_PCT {
		issues.push(ContactIssue {
			defect: ContactDefect::WarpStretchExceeded,
			mesh_name: "settled".to_owned(),
			frame,
			cloth_index: 0,
			other_index: 0,
			cloth_coord_m: [0.; 3],
			other_coord_m: [0.; 3],
			magnitude_mm: p95_warp_stretch_pct,
		});
	}
}

fn audit_lod_level(
	lod: &ResampledLod,
	frame: usize,
	scene: &ColliderScene,
	silhouettes: &SilhouetteSuite,
	settled_tree: &ColliderTree,
	issues: &mut Vec<ContactIssue>,
) -> LodContactSummary {
	let label = format!("L{}", lod.level);
	let (contact, lod_issues) = audit_single_mesh(&lod.mesh, &label, frame, scene);
	issues.extend(lod_issues);

	let (min_iou, mean_iou, views) = silhouettes.score_lod(&lod.mesh);
	let (surface_rms_mm, surface_p95_mm) = lod_surface_distance_mm(settled_tree, &lod.mesh);

	if min_iou < MIN_LOD_IOU {
		issues.push(ContactIssue {
			defect: ContactDefect::LodIouBelowGate,
			mesh_name: label,
			frame,
			cloth_index: lod.level,
			other_index: 0,
			cloth_coord_m: [0.; 3],
			other_coord_m: [0.; 3],
			magnitude_mm: (MIN_LOD_IOU - min_iou) * PCT_SCALE,
		});
	}

	LodContactSummary {
		level: lod.level,
		cells: lod.cells,
		clearance_lifts: lod.clearance_lifts,
		contact,
		min_iou,
		mean_iou,
		views,
		surface_rms_mm,
		surface_p95_mm,
	}
}

struct ReportTotals {
	body: usize,
	chair: usize,
	self_crossings: usize,
	passed: bool,
}

fn summarize_report_totals(
	settled: &MeshContactSummary,
	lods: &[LodContactSummary],
	max_pin_drift_mm: f64,
	p95_warp_pct: f64,
	has_issues: bool,
) -> ReportTotals {
	let body = settled.body_penetrations
		+ lods
			.iter()
			.map(|lod| lod.contact.body_penetrations)
			.sum::<usize>();
	let chair = settled.chair_penetrations
		+ lods
			.iter()
			.map(|lod| lod.contact.chair_penetrations)
			.sum::<usize>();
	let self_crossings = settled.self_crossings
		+ lods
			.iter()
			.map(|lod| lod.contact.self_crossings)
			.sum::<usize>();
	let lods_clean = lods
		.iter()
		.all(|lod| lod.contact.verify_clean && lod.min_iou >= MIN_LOD_IOU);

	let passed = !has_issues
		&& body == 0
		&& chair == 0
		&& self_crossings == 0
		&& max_pin_drift_mm <= MAX_HARD_PIN_DRIFT_MM
		&& p95_warp_pct <= MAX_P95_WARP_STRETCH_PCT
		&& settled.verify_clean
		&& lods_clean;

	ReportTotals {
		body,
		chair,
		self_crossings,
		passed,
	}
}

/// Evaluates the full contact, pin-drift, warp-stretch, and 4-LOD fidelity report.
pub fn build_contact_report(
	panel: &ClothPanel,
	settled_mesh: &Mesh,
	lods: &[ResampledLod],
	scene: &ColliderScene,
	frame: usize,
) -> ContactReport {
	let (max_hard_pin_drift_mm, mean_free_displacement_mm, max_free_displacement_mm) =
		pin_and_motion_stats(panel, &settled_mesh.points);
	let (median_warp_stretch_pct, p95_warp_stretch_pct, max_warp_stretch_pct) =
		warp_stretch_stats(panel, &settled_mesh.points);
	let (settled_summary, mut issues) = audit_single_mesh(settled_mesh, "settled", frame, scene);
	check_settled_thresholds(
		frame,
		max_hard_pin_drift_mm,
		p95_warp_stretch_pct,
		&mut issues,
	);

	let silhouettes = SilhouetteSuite::from_settled(settled_mesh);
	let settled_tree = ColliderTree::from_mesh("settled", settled_mesh);
	let lod_summaries: Vec<LodContactSummary> = lods
		.iter()
		.map(|lod| audit_lod_level(lod, frame, scene, &silhouettes, &settled_tree, &mut issues))
		.collect();

	let totals = summarize_report_totals(
		&settled_summary,
		&lod_summaries,
		max_hard_pin_drift_mm,
		p95_warp_stretch_pct,
		!issues.is_empty(),
	);

	ContactReport {
		status: if totals.passed {
			ContactStatus::Pass
		} else {
			ContactStatus::ContactFailure
		},
		passed: totals.passed,
		frame,
		collider_triangles: scene.total_triangles(),
		hard_pin_count: panel.hard_pin_count(),
		max_hard_pin_drift_mm,
		mean_free_displacement_mm,
		max_free_displacement_mm,
		median_warp_stretch_pct,
		p95_warp_stretch_pct,
		max_warp_stretch_pct,
		settled: settled_summary,
		lods: lod_summaries,
		total_body_penetrations: totals.body,
		total_chair_penetrations: totals.chair,
		total_self_crossings: totals.self_crossings,
		issues,
	}
}

/// Enforces all cloth contact and quality gates, failing with `contact-failure` on any breach.
pub fn require_clean_contact(report: &ContactReport) -> Result<(), ContactFailureError> {
	if report.passed && report.status == ContactStatus::Pass {
		return Ok(());
	}

	let message = format!(
		"cloth contact/quality audit failed (bodyPenetrations={}, chairPenetrations={}, \
		 selfCrossings={}, hardPinDriftMm={:.3}, p95WarpStretchPct={:.3}, issues={})",
		report.total_body_penetrations,
		report.total_chair_penetrations,
		report.total_self_crossings,
		report.max_hard_pin_drift_mm,
		report.p95_warp_stretch_pct,
		report.issues.len()
	);

	Err(ContactFailureError {
		code: "contact-failure",
		message,
		report: Box::new(report.clone()),
	})
}
