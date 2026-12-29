//! Offscreen creek. Run with an output directory and a Radiance sky.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
	native::run()
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
	use glam::{Vec2, Vec3};
	use leptoskit_3d::*;
	use std::io::Write;
	use std::path::Path;
	use std::process::{Command, Stdio};
	use std::sync::Arc;
	use water::Disturbance;
	use water::{Quality, Water};
	use wgpu::util::DeviceExt;

	type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

	fn spawn(r: &mut Renderer, id: u32, asset: Asset, transform: Transform) {
		let w = r.world_mut();
		let node = NodeId(id);
		let asset_id = AssetId(id);
		w.apply([
			Op::LoadAsset {
				asset: asset_id,
				path: format!("creek/{id}.glb"),
			},
			Op::Spawn {
				node,
				asset: Some(asset_id),
				parent: None,
			},
			Op::SetTransform { node, transform },
		]);
		w.take_loads();
		w.asset_loaded(asset_id, Ok(Arc::new(asset)));
		w.take_events();
	}

	fn material(rgb: [f32; 3]) -> ProceduralMaterial {
		ProceduralMaterial::new()
			.base_color([rgb[0], rgb[1], rgb[2], 1.])
			.roughness(0.83)
			.double_sided(true)
	}

	fn bed(x: f32, z: f32) -> f32 {
		let shore =
			z - 3.65 - x * 0.38 + 0.18 * (2.3 * x + z).sin() + 0.06 * (5. * x - z * 3.).cos();
		(shore * 0.14 + 0.006 * (26. * x + z * 11.).sin()).max(-2.)
	}

	fn mesh(
		cols: u32,
		rows: u32,
		point: impl Fn(f32, f32) -> Vec3,
		mat: ProceduralMaterial,
	) -> Asset {
		let mut pos = Vec::new();
		let mut uv = Vec::new();
		let mut normals = Vec::new();
		let mut indices = Vec::new();
		for j in 0..=rows {
			for i in 0..=cols {
				let u = i as f32 / cols as f32;
				let v = j as f32 / rows as f32;
				let p = point(u, v);
				pos.push(p);
				uv.push(Vec2::new(u, v));
				normals.push(
					(point(u, v + 0.0001) - p)
						.cross(point(u + 0.0001, v) - p)
						.normalize_or_zero(),
				);
				let k = j * (cols + 1) + i;
				if i < cols && j < rows {
					let next = k + cols + 1;
					indices.extend([k, next, k + 1, k + 1, next, next + 1]);
				}
			}
		}
		Asset::from_mesh_data("surface", &pos, &normals, &uv, &indices, mat)
	}

	const POSTS: [(f32, f32); 4] = [(-2.2, 2.35), (-2.48, 1.22), (-2.68, -0.65), (3.25, -1.4)];
	fn creek(r: &mut Renderer) {
		let ground = mesh(
			180,
			150,
			|u, v| {
				let x = (u - 0.5) * 17.;
				let z = v * 15. - 8.;
				Vec3::new(x, bed(x, z), z)
			},
			material([0.38, 0.182, 0.092]),
		);
		spawn(r, 1, ground, Transform::IDENTITY);
		for (i, (x, z)) in POSTS.into_iter().enumerate() {
			let post = Asset::cylinder(
				0.087,
				0.058,
				2.0 + 0.42 * (i as f32 * 2.3).sin(),
				14,
				material([0.128, 0.062, 0.025]),
			);
			spawn(
				r,
				2 + i as u32,
				post,
				Transform::from_translation(x, -0.14, z),
			);
		}
		let hull = mesh(
			60,
			32,
			|u, v| {
				let t = u * 2. - 1.;
				let a = (v - 0.5) * 3.5;
				Vec3::new(
					2.15 * t,
					0.21 + 0.23 * t.powi(4) - 0.39 * a.cos(),
					0.46 * (1. - t * t) * a.sin(),
				)
			},
			material([0.165, 0.063, 0.024]),
		);
		spawn(
			r,
			6,
			hull,
			Transform::from_translation(0.52, 0., 0.05).with_yaw(-0.31),
		);
	}

	fn sky(gpu: &Gpu, path: &str) -> Result<wgpu::TextureView> {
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
		let peak = img
			.pixels
			.iter()
			.enumerate()
			.max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
			.unwrap()
			.0;
		eprintln!(
			"sky {}x{} peak {:?} at {},{} middle {:?}",
			w,
			img.height,
			img.pixels[peak],
			peak % w,
			peak / w,
			img.pixels[w * img.height as usize * 2 / 5]
		);
		for row in img.pixels.chunks_exact_mut(w) {
			row.rotate_left((peak % w + w - w * 28 / 100) % w);
		}
		let texels: Vec<_> = img
			.pixels
			.into_iter()
			.flat_map(|c| c.map(|v| half::f16::from_f32(v.min(20.)).to_bits()))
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

	fn camera(w: u32, h: u32) -> ViewParams {
		ViewParams {
			view: glam::camera::rh::view::look_at_mat4(
				Vec3::new(-0.6, 1.23, 5.8),
				Vec3::new(0., 0.03, 0.),
				Vec3::Y,
			),
			projection: glam::camera::rh::proj::directx::perspective(
				0.83,
				w as f32 / h as f32,
				0.05,
				300.,
			),
			viewport: [0., 0., w as f32, h as f32],
		}
	}

	fn play(renderer: &mut Renderer, water: &mut Water, frame: u32, actor: bool) {
		let seconds = frame as f32 / 30.;
		let stone = (seconds - 1.5).min(0.);
		renderer.world_mut().apply([
			Op::SetVisible {
				node: NodeId(7),
				visible: seconds < 1.5,
			},
			Op::SetTransform {
				node: NodeId(7),
				transform: Transform::from_translation(
					0.1 + stone * 2.3,
					-stone * (3.95 + 4.905 * stone),
					2.6 - stone * 2.2,
				),
			},
		]);
		if frame == 45 || frame == 420 {
			water.disturb(&[Disturbance {
				position: Vec2::new(0.1, 2.6),
				radius: 0.079,
				speed: -1.9,
				velocity: Vec2::new(0.5, -0.3),
			}]);
		}
		let x = (seconds - 6.7) * 0.86;
		let z = 1.95 + 0.18 * x;
		if actor {
			renderer.world_mut().apply([Op::SetTransform {
				node: NodeId(8),
				transform: Transform::from_translation(x, bed(x, z), z).with_yaw(1.39),
			}]);
		}
		if (85..330).contains(&frame) {
			let step = frame.is_multiple_of(15);
			let side = if frame % 30 < 15 { 1. } else { -1. };
			water.disturb(&[Disturbance {
				position: Vec2::new(x + 0.08, z + 0.09 * side),
				radius: if step { 0.106 } else { 0.071 },
				speed: if step { -0.97 } else { -0.094 },
				velocity: Vec2::new(0.86, 0.15),
			}]);
		}
		if (321..380).contains(&frame) && frame.is_multiple_of(2) {
			water.disturb(&[Disturbance {
				position: Vec2::new(0.93 - (frame - 321) as f32 * 0.026, 0.91),
				radius: 0.11,
				speed: 0.42,
				velocity: Vec2::new(-1.4, 0.),
			}]);
		}
		if (460..555).contains(&frame) {
			let n = ((frame - 460) / 6 + 1).min(12);
			for j in 0..n {
				let seed = (frame * 43 + j * 53) as f32;
				water.disturb(&[Disturbance {
					position: Vec2::new((seed * 31.7).sin() * 4., (seed * 3.236).cos() * 3.5),
					radius: 0.024,
					speed: -0.17,
					velocity: Vec2::ZERO,
				}]);
			}
		}
	}

	fn video(out: &Path, w: u32, h: u32) -> Result<std::process::Child> {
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

	fn save_hdr(gpu: &Gpu, source: &wgpu::TextureView, path: &Path) -> Result<()> {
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
		let row = (size.width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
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
				line[..size.width as usize * 8]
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

	fn move_hull(
		r: &mut Renderer,
		water: &mut Water,
		boat: &mut water::Floater,
		i: u32,
	) -> Result<()> {
		let t = i as f32 / 30.;
		let yaw = -0.31 + 0.13 * (t * 0.79).sin();
		// Linear mooring spring at the bow.
		boat.velocity += (Vec3::new(0.52, 0., 0.05) - boat.position) * 0.044;
		let rotation = boat.advance(water, Vec2::new(1.56, 0.32), yaw, 1. / 30.);
		r.world_mut().apply([Op::SetTransform {
			node: NodeId(6),
			transform: Transform {
				translation: boat.position.to_array(),
				rotation: rotation.to_array(),
				..Transform::IDENTITY
			},
		}]);
		let outline = std::array::from_fn::<_, 16, _>(|j| {
			let t = (j.min(16 - j) as f32 - 4.) * 0.25;
			let side = if j < 8 { 1. } else { -1. };
			let depth = (0.21 + 0.23 * t.powi(4)) / 0.39;
			let beam = 0.46 * (1. - t * t) * (1. - depth * depth).max(0.).sqrt();
			let q = boat.position + rotation * Vec3::new(2.1 * t, 0., side * beam);
			Vec2::new(q.x, q.z)
		});
		water.set_hulls(&[water::Hull::new(&outline)?])?;
		Ok(())
	}

	pub fn run() -> Result<()> {
		let args: Vec<_> = std::env::args().collect();
		if args.len() < 4 {
			return Err("creek OUTPUT_DIR SKY.hdr|grey NAME [video|hdr|overhead|bench|still] [full|mobile|plain][-ssr|-dry] [frames] [walker.glb]".into());
		}
		let out = Path::new(&args[1]);
		std::fs::create_dir_all(out)?;
		let mode = args.get(4).map_or("still", String::as_str);
		let variant = args.get(5).map_or("full", String::as_str);
		let quality = match args.get(5).map(String::as_str) {
			Some("mobile" | "mobile-ssr" | "mobile-dry") => Quality::Mobile,
			Some("plain") => Quality::Plain,
			_ => Quality::Full,
		};
		let frames = args.get(6).map_or(Ok(51), |s| s.parse::<u32>())?;
		let gpu = Gpu::headless()?;
		let mut r = Renderer::new(&gpu);
		eprintln!("{:?}", gpu.capabilities());
		creek(&mut r);
		spawn(
			&mut r,
			7,
			Asset::sphere(0.048, 16, 12, material([0.071, 0.055, 0.03])),
			Transform::IDENTITY,
		);
		if let Some(walker) = args.get(7) {
			spawn(
				&mut r,
				8,
				Asset::from_slice(&std::fs::read(walker)?)?,
				Transform::IDENTITY,
			);
			let mut clip = Play::new("walk");
			clip.speed = 0.82;
			r.world_mut().apply([Op::Play {
				node: NodeId(8),
				play: clip,
			}]);
		}
		let sky = sky(&gpu, &args[2])?;
		let mut water = Water::new(&sky)
			.quality(quality)
			.reflection(if variant.ends_with("ssr") {
				water::Reflection::ScreenSpace
			} else {
				water::Reflection::Planar
			})
			.interactions(Vec2::ZERO, 12., |q| bed(q.x, q.y));
		water.set_posts(&POSTS.map(|(x, z)| (Vec2::new(x, z), 0.075)))?;
		water.set_level(0.135);
		water.set_level(0.);
		for i in 0..6 {
			let x = -0.9 + i as f32 * 0.24;
			water.footprint(
				Vec2::new(x, 4.15 + x * 0.43 + 0.07 * (i as f32 * 3.1 + 1.4).sin()),
				0.235,
			);
		}
		water.advance(0.9);
		r.world_mut().apply([
			Op::SetPostProcess(PostProcessConfig {
				hdr: true,
				tonemap: ToneMapper::AgX,
				..Default::default()
			}),
			Op::SetExposure(0.83),
			Op::SetLight(Light {
				direction: [-0.19, -0.15, 1.],
				color: [1., 0.73, 0.43],
				intensity: 3.,
				shadow: 0.,
				ambient: 0.48,
				camera_space: false,
			}),
		]);
		let (w, h) = if mode == "bench" && quality == Quality::Full {
			(2560, 1440)
		} else {
			(1280, 720)
		};
		let mut movie = if mode == "video" {
			Some(video(out, w, h)?)
		} else {
			None
		};
		let texture = r.offscreen(w, h)?;
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, texture.format(), w, h);
		let mut views = [camera(w, h)];
		if mode == "overhead" {
			views[0].view = glam::camera::rh::view::look_at_mat4(
				Vec3::new(0.1, 3.2, 2.1),
				Vec3::new(0.65, 0., 0.1),
				Vec3::Y,
			);
		}
		target.views = &views;
		r.set_gpu_profiling(mode == "bench");
		let mut boat = water::Floater::new(Vec3::new(0.52, 0., 0.05));
		for i in 0..frames {
			move_hull(&mut r, &mut water, &mut boat, i)?;
			play(&mut r, &mut water, i, args.get(7).is_some());
			r.advance(1. / 30.);
			water.advance(1. / 30.);
			if variant.ends_with("dry") {
				r.render(&target)?;
			} else {
				r.render_with_water(&target, &mut water)?;
			}
			if let Some(writer) = movie.as_mut() {
				writer
					.stdin
					.as_mut()
					.ok_or("ffmpeg pipe closed")?
					.write_all(&r.read_back(&texture)?)?;
			}
			if mode == "bench" {
				for timing in &r.last_frame_profile().gpu_timings {
					println!("{i},{},{:.6}", timing.name, timing.duration_ms);
				}
			}
		}
		if let Some(mut writer) = movie {
			drop(writer.stdin.take());
			if !writer.wait()?.success() {
				return Err("ffmpeg failed".into());
			}
			return Ok(());
		}
		if mode == "bench" {
			return Ok(());
		}
		if mode == "hdr" {
			save_hdr(
				&gpu,
				water.hdr_scene().ok_or("HDR unavailable")?,
				&out.join(format!("{}.hdr", args[3])),
			)?;
		}
		let pixels = r.read_back(&texture)?;
		let mut png = png::Encoder::new(
			std::fs::File::create(out.join(format!("{}.png", args[3])))?,
			w,
			h,
		);
		png.set_color(png::ColorType::Rgba);
		png.write_header()?.write_image_data(&pixels)?;
		Ok(())
	}
}
