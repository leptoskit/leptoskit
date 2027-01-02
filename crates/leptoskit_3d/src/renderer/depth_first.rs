//! Draws the scene's depth before the scene.
//!
//! What has to know how far away everything is can then run before anything is
//! lit. The meshes are drawn over the same depth and keep only what is exactly as near,
//! so neither what others hide nor the holes in a leaf are lit.

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

use super::FAR_DEPTH;
use super::FramePass;
use super::GLOBALS_STRIDE;
use super::over_time::HIDDEN;
use super::over_time::hidden_side;
use crate::gpu::Gpu;
use crate::upload::DEPTH_FORMAT;
use crate::upload::Growable;

/// For one kind of vertex, the pipelines for each of [`HIDDEN`].
type Sides = [wgpu::RenderPipeline; HIDDEN.len()];

/// Its pipelines: first of whole parts, then of those that their material cuts
/// parts out of. Of each, static ones come first, then skinned ones.
pub(super) struct DepthFirst([[Sides; 2]; 2]);

impl DepthFirst {
	pub fn new(gpu: &Gpu) -> Self {
		let device = gpu.device();
		let shared = gpu.shared();
		let label = Some("leptoskit_3d depth first");
		let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label,
			source: wgpu::ShaderSource::Wgsl(crate::shader::depth_first_source().into()),
		});
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label,
			bind_group_layouts: &[
				Some(&shared.globals_layout),
				Some(&shared.material_layout),
				Some(&shared.morph_layout),
			],
			immediate_size: 0,
		});
		let pipeline = |vertex, fragment: Option<&str>, buffers: &[_], cull_mode| {
			device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
				label,
				layout: Some(&layout),
				vertex: wgpu::VertexState {
					module: &module,
					entry_point: Some(vertex),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					buffers,
				},
				primitive: wgpu::PrimitiveState {
					cull_mode,
					..wgpu::PrimitiveState::default()
				},
				depth_stencil: Some(wgpu::DepthStencilState {
					format: DEPTH_FORMAT,
					depth_write_enabled: Some(true),
					depth_compare: Some(wgpu::CompareFunction::LessEqual),
					stencil: wgpu::StencilState::default(),
					bias: wgpu::DepthBiasState::default(),
				}),
				multisample: wgpu::MultisampleState::default(),
				fragment: fragment.map(|entry| wgpu::FragmentState {
					module: &module,
					entry_point: Some(entry),
					compilation_options: wgpu::PipelineCompilationOptions::default(),
					targets: &[],
				}),
				multiview_mask: None,
				cache: None,
			})
		};

		let kinds = [
			(false, ["vs_whole", "vs_whole_skinned"], None),
			(true, ["vs_cut", "vs_cut_skinned"], Some("fs_cut")),
		];

		Self(kinds.map(|(is_cut, [plain, skinned], fragment)| {
			let buffers = crate::gpu::depth_vertex_layouts(is_cut).map(Some);
			[
				HIDDEN.map(|hidden| pipeline(plain, fragment, &buffers[..2], hidden)),
				HIDDEN.map(|hidden| pipeline(skinned, fragment, &buffers, hidden)),
			]
		}))
	}

	/// Draws the depth of all that one view of `frame` shows and nothing shines
	/// through.
	#[allow(clippy::too_many_arguments)]
	pub fn record(
		&self,
		encoder: &mut wgpu::CommandEncoder,
		frame: &FramePass<'_>,
		view: usize,
		instances: &Growable,
		morph_sums: &wgpu::BindGroup,
		depth: &wgpu::TextureView,
		timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
	) {
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label: Some("leptoskit_3d depth first"),
			depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
				view: depth,
				depth_ops: Some(wgpu::Operations {
					load: wgpu::LoadOp::Clear(FAR_DEPTH),
					store: wgpu::StoreOp::Store,
				}),
				stencil_ops: None,
			}),
			timestamp_writes,
			..wgpu::RenderPassDescriptor::default()
		});

		let Some(instances) = &instances.buffer else {
			return;
		};
		let [x, y, width, height] = frame.views[view].viewport;
		pass.set_viewport(x, y, width, height, 0.0, 1.0);
		pass.set_bind_group(0, frame.globals, &[(view as u64 * GLOBALS_STRIDE) as u32]);
		pass.set_vertex_buffer(1, instances.slice(..));

		let mut last_pipeline = None;
		let mut last_part = None;

		for draw in frame.draws {
			// A mesh whose pipeline is still compiled isn't in the picture yet.
			let is_seen = !draw.variant.blend
				&& draw.view_mask & (1 << view) != 0
				&& frame.pipelines.mesh(draw.variant).is_some();

			if !is_seen {
				continue;
			}

			let asset = &frame.assets[draw.asset];
			let skin = draw.skin_offset.zip(asset.skin.as_ref());
			let [is_cut, is_skinned] = [draw.is_masked(frame.assets), skin.is_some()];
			let pipeline = [is_cut.into(), is_skinned.into(), hidden_side(draw.variant)];
			let part = (draw.asset, draw.material, draw.morphs, draw.vertex_offset);

			if last_pipeline.replace(pipeline) != Some(pipeline) {
				let [cut, skinned, hidden] = pipeline;
				pass.set_pipeline(&self.0[cut][skinned][hidden]);
			}

			if last_part.replace(part) != Some(part) {
				pass.set_bind_group(1, &asset.materials[draw.material].bind_group, &[]);
				pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
				pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
				pass.set_vertex_buffer(0, asset.vertices.slice(draw.vertex_offset..));
			}

			if let Some((offset, skin)) = skin {
				pass.set_vertex_buffer(2, skin.slice(offset..));
			}

			pass.draw_indexed(
				draw.first_index..draw.first_index + draw.index_count,
				0,
				draw.instances.clone(),
			);
		}
	}
}
