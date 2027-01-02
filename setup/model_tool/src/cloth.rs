//! Deterministic cloth panel generation, XPBD settling with body/chair/self contact,
//! 4-level fold-arc-length LOD resampling with clearance projection, and contact auditing.
//!
//! All core modules compile cleanly under `--lib --no-default-features` on
//! `wasm32-unknown-unknown` and produce bit-for-bit identical digests across host thread
//! counts and Wasm32.
pub mod collider;
pub mod constraints;
pub mod contact;
pub mod fixtures;
pub mod intersect;
pub mod panel;
pub mod resample;
pub mod self_contact;
pub mod silhouette;
pub mod solver;

#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
pub mod task_j;

#[cfg(test)]
mod tests;

use crate::{digest, kernel::Mesh};
use anyhow::Result;
use collider::ColliderScene;
use contact::{ContactReport, build_contact_report};
use panel::{ClothPanel, PanelConfig, generate_panel};
use resample::{ResampleConfig, ResampledLod, resample_lods};
use serde::{Deserialize, Serialize};
use solver::{SettleConfig, SettledState, settle};

/// Full configuration for the Worked Recipe 2 cloth pipeline (`panel` -> `settle` -> `resample`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClothPipelineConfig {
	pub panel: PanelConfig,
	pub settle: SettleConfig,
	pub resample: ResampleConfig,
}

/// Complete output of one cloth simulation, 4-level resample, and contact verification pass.
pub struct ClothPipelineOutput {
	pub panel: ClothPanel,
	pub settled_state: SettledState,
	pub settled_mesh: Mesh,
	pub lods: Vec<ResampledLod>,
	pub report: ContactReport,
	pub pipeline_sha256: String,
}

/// Compact deterministic digest summary verified bit-for-bit across host threads and `wasm32`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClothReproDigest {
	pub settled_sha256: String,
	pub lod_sha256s: Vec<String>,
	pub pipeline_sha256: String,
	pub collider_triangles: usize,
	pub body_penetrations: usize,
	pub chair_penetrations: usize,
	pub self_crossings: usize,
	pub passed: bool,
}

/// Computes a combined canonical SHA-256 digest over the settled cloth and all resampled LODs.
pub fn combine_pipeline_digest(report: &ContactReport) -> String {
	let mut parts: Vec<&[u8]> = Vec::with_capacity(1 + report.lods.len());
	parts.push(report.settled.buffers_sha256.as_bytes());

	for lod in &report.lods {
		parts.push(lod.contact.buffers_sha256.as_bytes());
	}

	digest::text(&digest::joined(&parts))
}

/// Runs `panel` -> `settle` -> `resample` -> `contactReport` against a prepared [`ColliderScene`].
pub fn run_pipeline_with_scene(
	scene: &ColliderScene,
	config: &ClothPipelineConfig,
) -> Result<ClothPipelineOutput> {
	let panel = generate_panel(config.panel, scene)?;
	let settled_state = settle(&panel, scene, &config.settle);
	let settled_mesh = panel.to_shaded_mesh(&settled_state.positions)?;
	let lods = resample_lods(&panel, &settled_state.positions, scene, &config.resample)?;
	let report = build_contact_report(&panel, &settled_mesh, &lods, scene, config.settle.frames);
	let pipeline_sha256 = combine_pipeline_digest(&report);

	Ok(ClothPipelineOutput {
		panel,
		settled_state,
		settled_mesh,
		lods,
		report,
		pipeline_sha256,
	})
}

/// Builds the `20,000`-triangle seated body + chair collider fixture and runs the full cloth pipeline.
pub fn run_seated_sash(config: &ClothPipelineConfig) -> Result<ClothPipelineOutput> {
	let (body, chair) = fixtures::seated_colliders()?;
	let scene = ColliderScene::new(&body, &chair);
	run_pipeline_with_scene(&scene, config)
}

/// Evaluates the portable Worked Recipe 2 cloth pipeline on CPU for native vs `wasm32` parity.
pub fn evaluate_portable_repro() -> Result<ClothReproDigest> {
	let config = ClothPipelineConfig::default();
	let output = run_seated_sash(&config)?;

	Ok(ClothReproDigest {
		settled_sha256: output.report.settled.buffers_sha256.clone(),
		lod_sha256s: output
			.report
			.lods
			.iter()
			.map(|lod| lod.contact.buffers_sha256.clone())
			.collect(),
		pipeline_sha256: output.pipeline_sha256,
		collider_triangles: output.report.collider_triangles,
		body_penetrations: output.report.total_body_penetrations,
		chair_penetrations: output.report.total_chair_penetrations,
		self_crossings: output.report.total_self_crossings,
		passed: output.report.passed,
	})
}
