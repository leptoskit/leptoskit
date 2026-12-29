//! Native capture and panorama input for the offscreen example.
use leptoskit_3d::*;
use std::path::Path;
use std::process::{Command, Stdio};
use wgpu::util::DeviceExt;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn sky(gpu: &Gpu, path: &str) -> Result<wgpu::TextureView> {
	let mut img = if path == "grey" {
		HdrImage {
			width: 1,
			height: 1,
			pixels: vec![[0.5, 0.5, 0.5, 1.]],
		}
	} else {
		HdrImage::from_radiance_hdr(&std::fs::read(path)?)?
	};

	let w = img.width as usize;
	const SUN_PERCENT: usize = 28;
	const SUN_LIMIT: f32 = 20.;
	let peak = img
		.pixels
		.iter()
		.enumerate()
		.max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
		.unwrap()
		.0;

	for row in img.pixels.chunks_exact_mut(w) {
		row.rotate_left((peak % w + w - w * SUN_PERCENT / 100) % w);
	}

	let texels: Vec<_> = img
		.pixels
		.into_iter()
		.flat_map(|c| c.map(|v| half::f16::from_f32(v.min(SUN_LIMIT)).to_bits()))
		.collect();
	Ok(gpu
		.device()
		.create_texture_with_data(
			gpu.queue(),
			&wgpu::TextureDescriptor {
				label: Some("creek sky"),
				size: wgpu::Extent3d {
					width: img.width,
					height: img.height,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: wgpu::TextureFormat::Rgba16Float,
				usage: wgpu::TextureUsages::TEXTURE_BINDING,
				view_formats: &[],
			},
			wgpu::util::TextureDataOrder::LayerMajor,
			bytemuck::cast_slice(&texels),
		)
		.create_view(&wgpu::TextureViewDescriptor::default()))
}

pub(super) fn video(out: &Path, w: u32, h: u32) -> Result<std::process::Child> {
	Ok(Command::new("ffmpeg")
		.args([
			"-v",
			"error",
			"-y",
			"-f",
			"rawvideo",
			"-pixel_format",
			"rgba",
			"-video_size",
			&format!("{w}x{h}"),
			"-framerate",
			"30",
			"-i",
			"-",
			"-an",
			"-c:v",
			"libx264",
			"-preset",
			"veryfast",
			"-threads",
			"3",
			"-crf",
			"16",
			"-pix_fmt",
			"yuv420p",
			"-movflags",
			"+faststart",
		])
		.arg(out.join("creek.mp4"))
		.stdin(Stdio::piped())
		.spawn()?)
}

pub(super) fn save_hdr(gpu: &Gpu, source: &wgpu::TextureView, path: &Path) -> Result<()> {
	let device = gpu.device();
	let size = source.texture().size();
	let format = wgpu::TextureFormat::Rgba16Float;

	let texture = device.create_texture(&wgpu::TextureDescriptor {
		label: Some("HDR still"),
		size,
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format,
		usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
		view_formats: &[],
	});
	const PIXEL_BYTES: u32 = 8;
	let row = (size.width * PIXEL_BYTES).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
	let buffer = device.create_buffer(&wgpu::BufferDescriptor {
		label: Some("HDR readback"),
		size: u64::from(row) * u64::from(size.height),
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	wgpu::util::TextureBlitter::new(device, format).copy(
		device,
		&mut encoder,
		source,
		&texture.create_view(&wgpu::TextureViewDescriptor::default()),
	);

	encoder.copy_texture_to_buffer(
		texture.as_image_copy(),
		wgpu::TexelCopyBufferInfo {
			buffer: &buffer,
			layout: wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(row),
				rows_per_image: None,
			},
		},
		size,
	);
	gpu.queue().submit([encoder.finish()]);

	let (tx, rx) = std::sync::mpsc::channel();
	buffer.map_async(wgpu::MapMode::Read, .., move |result| {
		let _ = tx.send(result);
	});
	device.poll(wgpu::PollType::wait_indefinitely())?;
	rx.recv()??;

	let bytes = buffer.get_mapped_range(..)?;
	let pixels: Vec<[f32; 4]> = bytes
		.chunks_exact(row as usize)
		.flat_map(|line| {
			line[..size.width as usize * PIXEL_BYTES as usize]
				.as_chunks::<8>()
				.0
				.iter()
				.map(|px| {
					std::array::from_fn(|i| {
						half::f16::from_le_bytes([px[2 * i], px[2 * i + 1]]).to_f32()
					})
				})
		})
		.collect();
	let peak = pixels.iter().flatten().copied().fold(0., f32::max);
	eprintln!(
		"linear peak {peak}, finite {}",
		pixels.iter().flatten().all(|v| v.is_finite())
	);
	std::fs::write(
		path,
		HdrImage {
			width: size.width,
			height: size.height,
			pixels,
		}
		.to_radiance_hdr(),
	)?;
	Ok(())
}

pub(super) fn save_png(path: &Path, pixels: &[u8], width: u32, height: u32) -> Result<()> {
	let mut png = png::Encoder::new(std::fs::File::create(path)?, width, height);
	png.set_color(png::ColorType::Rgba);
	png.write_header()?.write_image_data(pixels)?;
	Ok(())
}
