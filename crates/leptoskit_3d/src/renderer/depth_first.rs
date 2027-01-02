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

/// Its pipelines: whole parts (`[static_packed_12b, skinned_packed_12b, deformed_48b]`),
/// then cutout parts (`[static_48b, skinned_48b]`).
pub(super) struct DepthFirst {
	whole: [Sides; 3],
	cut: [Sides; 2],
}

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

		let packed_buffers = crate::gpu::depth_vertex_layouts_packed().map(Some);
		let whole_full_buffers = crate::gpu::depth_vertex_layouts(false).map(Some);
		let cut_buffers = crate::gpu::depth_vertex_layouts(true).map(Some);

		Self {
			whole: [
				HIDDEN.map(|hidden| pipeline("vs_whole", None, &packed_buffers[..2], hidden)),
				HIDDEN.map(|hidden| pipeline("vs_whole_skinned", None, &packed_buffers, hidden)),
				HIDDEN.map(|hidden| pipeline("vs_whole", None, &whole_full_buffers[..2], hidden)),
			],
			cut: [
				HIDDEN.map(|hidden| pipeline("vs_cut", Some("fs_cut"), &cut_buffers[..2], hidden)),
				HIDDEN
					.map(|hidden| pipeline("vs_cut_skinned", Some("fs_cut"), &cut_buffers, hidden)),
			],
		}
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

		let mut state = DepthBindState::default();

		for (draw_idx, draw) in frame.draws.iter().enumerate() {
			let deformed_items = frame
				.deformed
				.and_then(|deformed| deformed.draw_items(draw_idx));

			if !is_depth_draw_seen(frame, draw, view, deformed_items.is_some()) {
				continue;
			}

			let asset = &frame.assets[draw.asset];
			let is_cut = draw.is_masked(frame.assets);
			let skin = deformed_items
				.is_none()
				.then(|| draw.skin_offset.zip(asset.skin.as_ref()))
				.flatten();
			let key = depth_pipeline_key(is_cut, deformed_items.is_some(), skin.is_some(), draw);

			if state.pipeline.replace(key) != Some(key) {
				pass.set_pipeline(self.pipeline_for(key));
			}

			let target = DepthDraw {
				asset,
				draw,
				morph_sums,
			};

			if let (Some(deformed), Some(items)) = (frame.deformed, deformed_items) {
				state.draw_deformed(&mut pass, target, deformed, items);
				continue;
			}

			state.draw_regular(&mut pass, target, instances, skin, is_cut);
		}
	}

	/// Selects the depth-first pipeline matching `key = [is_cut, variant, hidden]`.
	fn pipeline_for(&self, [cut, kind, hidden]: [usize; 3]) -> &wgpu::RenderPipeline {
		if cut == 0 {
			&self.whole[kind][hidden]
		} else {
			&self.cut[kind][hidden]
		}
	}
}

/// Builds the `[is_cut, variant, hidden]` pipeline lookup key for a depth-first draw.
fn depth_pipeline_key(
	is_cut: bool,
	deformed: bool,
	skinned: bool,
	draw: &super::Draw,
) -> [usize; 3] {
	let variant = match (is_cut, deformed) {
		(false, true) => 2,
		_ => usize::from(skinned),
	};
	[usize::from(is_cut), variant, hidden_side(draw.variant)]
}

/// Whether `draw` contributes opaque depth to `view` once its pipeline is ready.
fn is_depth_draw_seen(
	frame: &FramePass<'_>,
	draw: &super::Draw,
	view: usize,
	deformed: bool,
) -> bool {
	if draw.variant.blend || draw.view_mask & (1 << view) == 0 {
		return false;
	}

	let effective = if deformed {
		crate::gpu::Variant {
			skinned: false,
			..draw.variant
		}
	} else {
		draw.variant
	};

	frame.pipelines.mesh(effective).is_some()
}

/// Per-draw asset and bind-group references shared by regular and deformed depth draws.
#[derive(Clone, Copy)]
struct DepthDraw<'a> {
	asset: &'a crate::upload::GpuAsset,
	draw: &'a super::Draw,
	morph_sums: &'a wgpu::BindGroup,
}

/// Tracks redundant GPU state bindings across draws in one depth-first pass.
#[derive(Default)]
struct DepthBindState {
	pipeline: Option<[usize; 3]>,
	part: Option<(usize, usize, crate::morph_sums::MorphSource, u64, bool)>,
	vb1_deformed: Option<bool>,
}

impl DepthBindState {
	fn draw_deformed<'a>(
		&mut self,
		pass: &mut wgpu::RenderPass<'a>,
		target: DepthDraw<'a>,
		deformed: &'a crate::compute_skin::DeformedFrame<'a>,
		items: &[(u32, u32)],
	) {
		let DepthDraw {
			asset,
			draw,
			morph_sums,
		} = target;
		let part = (draw.asset, draw.material, draw.morphs, u64::MAX, true);

		if self.part.replace(part) != Some(part) {
			pass.set_bind_group(1, &asset.materials[draw.material].bind_group, &[]);
			pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			pass.set_vertex_buffer(0, deformed.cur_buf.slice(..));
		}

		if self.vb1_deformed.replace(true) != Some(true) {
			pass.set_vertex_buffer(1, deformed.instances_buf.slice(..));
		}

		let indices = draw.first_index..draw.first_index + draw.index_count;

		for &(base_vertex, deformed_inst) in items {
			pass.draw_indexed(
				indices.clone(),
				base_vertex as i32,
				deformed_inst..deformed_inst + 1,
			);
		}
	}

	fn draw_regular<'a>(
		&mut self,
		pass: &mut wgpu::RenderPass<'a>,
		target: DepthDraw<'a>,
		instances: &'a wgpu::Buffer,
		skin: Option<(u64, &'a wgpu::Buffer)>,
		is_cut: bool,
	) {
		let DepthDraw {
			asset,
			draw,
			morph_sums,
		} = target;
		let part = (
			draw.asset,
			draw.material,
			draw.morphs,
			draw.vertex_offset,
			is_cut,
		);

		if self.part.replace(part) != Some(part) {
			pass.set_bind_group(1, &asset.materials[draw.material].bind_group, &[]);
			pass.set_bind_group(2, asset.morphs(draw.morphs, morph_sums), &[]);
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			pass.set_vertex_buffer(0, depth_vertex_slice(asset, draw.vertex_offset, is_cut));
		}

		if self.vb1_deformed.replace(false) != Some(false) {
			pass.set_vertex_buffer(1, instances.slice(..));
		}

		if let Some((offset, skin_buf)) = skin {
			pass.set_vertex_buffer(2, skin_buf.slice(offset..));
		}

		pass.draw_indexed(
			draw.first_index..draw.first_index + draw.index_count,
			0,
			draw.instances.clone(),
		);
	}
}

/// Returns the vertex buffer slice for a depth-first draw (full 48 B for cutouts,
/// packed 12 B position-only for whole opaque draws).
fn depth_vertex_slice(
	asset: &crate::upload::GpuAsset,
	offset: u64,
	is_cut: bool,
) -> wgpu::BufferSlice<'_> {
	const POSITION_STRIDE_RATIO: u64 = 4;
	const _: () = assert!(
		size_of::<crate::asset::Vertex>() == POSITION_STRIDE_RATIO as usize * size_of::<[f32; 3]>()
	);

	if is_cut {
		asset.vertices.slice(offset..)
	} else {
		asset.positions.slice(offset / POSITION_STRIDE_RATIO..)
	}
}
