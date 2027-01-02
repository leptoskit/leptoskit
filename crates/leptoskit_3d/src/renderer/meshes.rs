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
		let styled = has_style(&self.world);
		let usual = usual_classes(styled);
		let probes = self.probes.is_some();
		let is_new = pipelines.is_new();
		let is_kept = capture || self.still != Still::No;
		let waits = is_kept || is_new || self.frames == 0;
		// The web has no threads.
		let goes_on = !waits && cfg!(not(target_arch = "wasm32"));
		let mut last = None;
		let mut waiting = 0;

		// These come into the picture now, or no longer have anything stand in.
		let appears = !capture && self.awaited.drain(..).any(|variant| pipelines.has(variant));

		for draw in &self.scratch.draws {
			let variant = draw.variant;

			if pipelines.has(variant) {
				continue;
			}

			if goes_on {
				waiting += draw.instances.len() as u32;

				if last.replace(variant) != Some(variant) {
					pipelines.start(&self.gpu, variant);
					self.awaited.push(variant);
					self.world.ask_for_frame();
				}

				continue;
			}

			self.shared
				.compile_mesh(self.gpu.device(), pipelines, variant);
		}

		if !waits {
			for class in usual {
				let first = Variant::simplest(*class).in_scene(styled, probes);
				pipelines.start(&self.gpu, first);
			}
		} else if is_new && !is_kept && self.scratch.draws.is_empty() {
			// The models are still loading. The first to come in finds these.
			for variant in Variant::all(usual[0]) {
				let variant = variant.in_scene(styled, probes);
				self.shared
					.compile_mesh(self.gpu.device(), pipelines, variant);
			}
		}

		if !capture {
			self.waiting = waiting;
		}

		appears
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
