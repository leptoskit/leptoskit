use super::simulation::Disturbance;
use super::*;
use crate::{Op, PostProcessConfig};

fn with_water(test: impl FnOnce(&Gpu, Water)) {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,

		Err(error) if error.is_unavailable() => return,
		Err(error) => panic!("{error}"),
	};

	let sky = scene_texture(
		gpu.device(),
		[1, 1],
		Format::Rgba8Unorm,
		Usage::TEXTURE_BINDING,
	);
	test(&gpu, Water::new(&sky));
}

#[test]
fn four_probes_converge_and_drift_with_the_current() {
	with_water(|_, water| {
		let mut water = water.motion(Vec2::X, Vec2::ZERO, 0.);
		water.set_level(0.5);
		let mut prop = Floater::new(Vec3::new(0., 1., 0.));
		for _ in 0..300 {
			prop.advance(&water, Vec2::ONE, 0., 1. / 60.);
		}

		assert!((prop.position.y - 0.5).abs() < 0.001);
		assert!((prop.velocity.x - 1.).abs() < 0.002);
		assert_eq!(prop.up, Vec3::Y);
		water.set_posts(&[(Vec2::ZERO, 0.25)]).unwrap();
		assert!(water.sample(Vec2::new(-0.25, 0.)).flow.length() < 1e-6);
		assert!(water.sample(Vec2::new(0., 0.25)).flow.x > 1.9);
		let mut rough = water.motion(Vec2::X, Vec2::ZERO, 0.07);
		let mut other = prop;
		for _ in 0..60 {
			rough.advance(1. / 60.);
			prop.advance(&rough, Vec2::splat(0.12), 0., 1. / 60.);
			other.advance(&rough, Vec2::splat(0.12), 0., 1. / 60.);
		}

		assert_eq!(prop.position, other.position);
		assert!(prop.up.x.abs() > 1e-4);
	});
}

#[test]
fn arbitrary_contacts_cannot_poison_the_field() {
	with_water(|gpu, water| {
		let mut water = water
			.quality(Quality::Mobile)
			.interactions(Vec2::ZERO, 12., |q| if q.x > 3. { 1. } else { -1. });
		let bad = Disturbance {
			position: Vec2::ZERO,
			radius: 0.1,
			speed: f32::NAN,
			velocity: Vec2::ZERO,
		};
		let hit = Disturbance {
			speed: f32::MAX,
			velocity: Vec2::splat(f32::MAX),
			..bad
		};
		assert_eq!(
			water.disturb(&[
				bad,
				Disturbance { radius: -1., ..hit },
				Disturbance {
					position: Vec2::NAN,
					..hit
				}
			]),
			0
		);
		let sample = water.sample(Vec2::ZERO);
		assert_eq!(water.disturb(&[hit; 512]), 64);
		assert_eq!(water.disturb(&[hit]), 0);
		assert_eq!(water.sample(Vec2::ZERO).height, sample.height);
		water.advance(f32::NAN);
		water.advance(f32::MAX);
		let mut r = Renderer::new(gpu);
		r.world_mut().apply([Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			..Default::default()
		})]);
		let tex = r.offscreen(48, 32).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, tex.format(), 48, 32);
		for _ in 0..20 {
			water.advance(1. / 30.);
			r.render_with_water(&target, &mut water).unwrap();
		}

		let Some(sim) = water.targets.as_ref().unwrap().sim.as_ref() else {
			assert!(
				!gpu.capabilities().is_modern()
					|| !gpu.capabilities().supports_compute
					|| !gpu.capabilities().supports_hdr_rgba16f_render
			);
			return;
		};
		let texture = sim.states[sim.index].texture();
		let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
			label: None,
			size: 192 * 192 * 8,
			usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let mut encoder = gpu
			.device()
			.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &buffer,
				layout: wgpu::TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(192 * 8),
					rows_per_image: None,
				},
			},
			texture.size(),
		);
		gpu.queue().submit([encoder.finish()]);
		buffer.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
		gpu.device()
			.poll(wgpu::PollType::wait_indefinitely())
			.unwrap();
		let bytes = buffer.get_mapped_range(..).unwrap();
		let mut peak = 0f32;
		for (index, cell) in bytes.as_chunks::<8>().0.iter().enumerate() {
			let [h, v, foam, solid] = std::array::from_fn(|i| {
				half::f16::from_le_bytes([cell[2 * i], cell[2 * i + 1]]).to_f32()
			});
			assert!(h.abs() <= 0.161 && v.abs() <= 0.046 && (0.0..=1.0).contains(&foam));
			if index % 192 >= 144 {
				assert_eq!((solid, h), (1., 0.));
			}

			peak = peak.max(h.abs());
		}

		assert!(peak > 0.);
	});
}
