//! When the pipelines that draw a scene's meshes are compiled.
//!
//! The first of a class can take a computer a second, and the rest a few
//! milliseconds each. So a frame on screen must not wait for one. A scene's
//! first frame does, but only for those it draws with. Then a thread compiles
//! what may come in later.

use std::sync::Arc;

use super::Renderer;
use super::Still;
use crate::gpu::MeshClass;
use crate::gpu::Pipelines;
use crate::gpu::Variant;
use crate::protocol::Shading;
use crate::world::World;

/// Whether the scene has a style that only the full classes can draw.
pub(super) fn has_style(world: &World) -> bool {
	let style = &world.settings.style;
	let has_inner_lines = style.ink.is_some_and(|ink| ink.facing > 0.0);
	has_inner_lines || !matches!(style.shading, Shading::Pbr)
}

/// The classes that most scenes draw with sooner or later.
fn usual_classes(styled: bool) -> &'static [MeshClass] {
	if styled {
		&[MeshClass::Full]
	} else {
		&[MeshClass::Plain, MeshClass::Layered]
	}
}

impl Renderer {
	/// Sees to it that each mesh of this frame has a pipeline, or gets one. Returns
	/// whether one appears, or looks different, that was in the scene before.
	///
	/// After the first frame a thread compiles what is missing. Until it is there
	/// another class stands in, or if none can, the mesh is left out as if it were
	/// still loading. A `capture` is drawn once and kept, so it waits, as a still
	/// does.
	pub(super) fn compile_meshes(&mut self, pipelines: &Arc<Pipelines>, capture: bool) -> bool {
		let is_kept = capture || self.still != Still::No;
		let waits = is_kept || pipelines.is_new() || self.frames == 0;
		// The web has no threads.
		let goes_on = !waits && cfg!(not(target_arch = "wasm32"));
		let mut last = None;
		let mut waiting = 0;

		// These come into the picture now, or no longer have anything stand in.
		let appears = !capture && self.awaited.drain(..).any(|variant| pipelines.has(variant));

		for (draw_idx, draw) in self.scratch.draws.iter().enumerate() {
			let variant = self.effective_draw_variant(pipelines, draw_idx, draw);

			if pipelines.has(variant) {
				continue;
			}

			if goes_on && !pipelines.has_compact_sibling(variant) {
				waiting += draw.instances.len() as u32;
				start_pending_variant(
					&self.gpu,
					pipelines,
					variant,
					&mut last,
					&mut self.awaited,
					&mut self.world,
				);
				continue;
			}

			self.shared
				.compile_mesh(self.gpu.device(), pipelines, variant);
		}

		self.prewarm_mesh_pipelines(pipelines, capture);
		self.record_waiting(capture, pipelines.is_reflection(), waiting);
		appears
	}

	/// Tracks pending mesh instances for this frame, accumulating reflection
	/// companion waits on top of the main pass count.
	fn record_waiting(&mut self, capture: bool, is_reflection: bool, waiting: u32) {
		if capture {
			return;
		}

		if is_reflection {
			self.waiting += waiting;
		} else {
			self.waiting = waiting;
		}
	}

	/// Resolves the pipeline variant needed for `draw_idx`, switching compute-skinned
	/// draws onto their matching non-skinned static variant and promoting plain
	/// normal-mapped draws to `Compact` inside quarter-height planar water reflections.
	fn effective_draw_variant(
		&self,
		pipelines: &Pipelines,
		draw_idx: usize,
		draw: &super::Draw,
	) -> Variant {
		let deformed = self
			.frame_skinner
			.as_ref()
			.is_some_and(|skinner| skinner.is_draw_deformed(draw_idx));
		let mut variant = if deformed {
			Variant {
				skinned: false,
				..draw.variant
			}
		} else {
			draw.variant
		};

		if pipelines.is_reflection()
			&& variant.varyings == crate::gpu::Varyings::CompactNormal
			&& !self.scratch.assets[draw.asset].materials[draw.material].needs_aniso
		{
			variant.varyings = crate::gpu::Varyings::Compact;
		}

		variant
	}

	fn prewarm_mesh_pipelines(&self, pipelines: &Arc<Pipelines>, capture: bool) {
		let styled = has_style(&self.world);
		let usual = usual_classes(styled);
		let probes = self.probes.is_some();
		let is_new = pipelines.is_new();
		let is_kept = capture || self.still != Still::No;
		let waits = is_kept || is_new || self.frames == 0;

		if !waits {
			for class in usual {
				let first = Variant::simplest(*class).in_scene(styled, probes);
				pipelines.start(&self.gpu, first);
			}

			return;
		}

		if is_new && !is_kept && self.scratch.draws.is_empty() {
			// The models are still loading. The first to come in finds these.
			for variant in Variant::all(usual[0]) {
				let variant = variant.in_scene(styled, probes);
				self.shared
					.compile_mesh(self.gpu.device(), pipelines, variant);
			}
		}
	}

	/// The variants that the next frame is likely to draw.
	pub(super) fn expected_meshes(&self) -> Vec<Variant> {
		let styled = has_style(&self.world);
		let probes = self.probes.is_some();
		let mut expected: Vec<Variant> = Variant::all(usual_classes(styled)[0]).collect();
		// These are the last frame's, which may have had another style.
		expected.extend(self.scratch.draws.iter().map(|draw| draw.variant));

		for variant in &mut expected {
			*variant = variant.in_scene(styled, probes);
		}

		expected.sort_unstable();
		expected.dedup();
		expected
	}
}

fn start_pending_variant(
	gpu: &crate::gpu::Gpu,
	pipelines: &Arc<Pipelines>,
	variant: Variant,
	last: &mut Option<Variant>,
	awaited: &mut Vec<Variant>,
	world: &mut World,
) {
	if last.replace(variant) != Some(variant) {
		pipelines.start(gpu, variant);
		awaited.push(variant);
		world.ask_for_frame();
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
