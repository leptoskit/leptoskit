use super::*;
/// Resolved scene inputs for a later pass. The caller chooses whether to
/// retain depth. Single sampling keeps depth and colour in the same space.
pub(super) struct SampledScene {
	pub(super) color: wgpu::TextureView,
	pub(super) attachments: Attachments,
}

pub(super) fn scene_texture(
	device: &wgpu::Device,
	size: [u32; 2],
	format: wgpu::TextureFormat,
	usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
	device
		.create_texture(&wgpu::TextureDescriptor {
			label: Some("scene input"),
			size: wgpu::Extent3d {
				width: size[0],
				height: size[1],
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format,
			usage,
			view_formats: &[],
		})
		.create_view(&wgpu::TextureViewDescriptor::default())
}

impl SampledScene {
	pub(super) fn new(
		gpu: &Gpu,
		size: [u32; 2],
		format: wgpu::TextureFormat,
		store_depth: bool,
	) -> Self {
		let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
		let depth_usage = if store_depth {
			usage
		} else if cfg!(not(target_arch = "wasm32")) {
			wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT
		} else {
			wgpu::TextureUsages::RENDER_ATTACHMENT
		};

		let depth = scene_texture(gpu.device(), size, DEPTH_FORMAT, depth_usage);
		Self {
			color: scene_texture(gpu.device(), size, format, usage),
			attachments: Attachments {
				key: (size[0], size[1], format, 1, false, 1, store_depth, false),
				color: None,
				depth_read: store_depth.then(|| depth.clone()),
				depth,
				store_depth,
			},
		}
	}
}
