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
		const HALF: Vec2 = Vec2::splat(0.12);
		let mut other = prop;
		for _ in 0..60 {
			rough.advance(1. / 60.);
			prop.advance(&rough, HALF, 0., 1. / 60.);
			other.advance(&rough, HALF, 0., 1. / 60.);
		}

		assert_eq!(prop.position, other.position);
		assert!(prop.up.x.abs() > 1e-4);
	});
}

#[test]
/// Compare the retained textures as well as their contents. Recreating
/// the field every frame would erase both the impact and its plume.
fn arbitrary_contacts_cannot_poison_the_field() {
	with_water(|gpu, water| {
		let mut water = water
			.quality(Quality::Mobile)
			.interactions(Vec2::ZERO, 12., |q| if q.x > 3. { 1. } else { -0.16 });
		water
			.set_hulls(&[Hull::new(&[
				Vec2::new(-2., -1.),
				Vec2::new(-1., -1.),
				Vec2::new(-1., 1.),
				Vec2::new(-2., 1.),
			])
			.unwrap()])
			.unwrap();
		let bad = Disturbance {
			position: Vec2::ZERO,
			radius: 0.1,
			speed: f32::NAN,
			velocity: Vec2::ZERO,
		};
		let hit = Disturbance {
			speed: -f32::MAX,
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
		const WIDTH: u32 = 48;
		const HEIGHT: u32 = 32;
		let tex = r.offscreen(WIDTH, HEIGHT).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, tex.format(), WIDTH, HEIGHT);
		r.render_with_water(&target, &mut water).unwrap();
		let resources = water.targets.as_ref().unwrap();
		let mirror = resources.reflection.color.clone();
		let states = resources.sim.as_ref().map(|s| s.states.clone());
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
		assert_eq!(mirror, water.targets.as_ref().unwrap().reflection.color);
		assert_eq!(states.unwrap(), sim.states);
		let texture = sim.states[sim.index].texture();
		verify_cells(gpu, texture);
	});
}

fn verify_cells(gpu: &Gpu, texture: &wgpu::Texture) {
	const CELL_SIZE: u32 = 8;
	let side = texture.width() as usize;
	assert_eq!(side, 192);
	let stride = texture.width() * CELL_SIZE;

	let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
		label: None,
		size: u64::from(stride) * u64::from(texture.height()),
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
				bytes_per_row: Some(stride),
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

	let mut silt = 0f32;

	for (index, cell) in bytes.as_chunks::<8>().0.iter().enumerate() {
		let [h, v, foam, solid] = std::array::from_fn(|i| {
			half::f16::from_le_bytes([cell[2 * i], cell[2 * i + 1]]).to_f32()
		});
		assert!(h.abs() <= 0.161 && v.abs() <= 0.046 && (0.0..=1.0).contains(&foam));
		assert!((-1.0..=1.0).contains(&solid));
		silt = silt.max(-solid);

		if index % side >= side * 3 / 4
			|| ((64..80).contains(&(index % side)) && (80..112).contains(&(index / side)))
		{
			assert_eq!((solid, h), (1., 0.));
		}

		peak = peak.max(h.abs());
	}

	assert!(peak > 0.);
	assert!(silt > 0.01);
}

#[test]
fn the_wet_line_follows_the_object_and_dries() {
	with_water(|_, water| {
		let mut water = water.motion(Vec2::ZERO, Vec2::ZERO, 0.);
		let mut wet = WetSurface::default();
		let base = Vec3::new(0., -0.2, 0.);
		assert!(wet.update(&mut water, base, 0.3, 0.));
		assert!(wet.update(&mut water, Vec3::Y, 0.3, 1.));
		assert!((water.wet[1].w - 1.198).abs() < 0.0001);
		assert!(!wet.update(&mut water, Vec3::Y, 0.3, 120.));

		for _ in 0..water.pools.len() {
			assert!(water.footprint(Vec2::ZERO, 0.2));
		}

		assert!(!water.footprint(Vec2::ZERO, 0.2));

		for _ in 0..90 {
			water.advance(1.);
		}

		assert!(water.footprint(Vec2::ONE, 0.2));
		assert_eq!(water.pool_count, 1);
	});
}

#[test]
fn drops_return_once_without_another_splash() {
	with_water(|_, water| {
		let mut water = water.interactions(Vec2::ZERO, 4., |_| -0.2);
		let stone = Disturbance {
			position: Vec2::ZERO,
			radius: 0.1,
			speed: -1.,
			velocity: Vec2::ZERO,
		};
		assert_eq!(water.disturb(&[stone]), 1);
		water.advance(0.5);
		let impacts = &water.field.as_ref().unwrap().pending;
		assert_eq!(impacts.len(), 9);
		assert!(
			impacts[1..]
				.iter()
				.all(|impact| impact.shape.x.abs() + impact.shape.y.abs() > 0.)
		);
		assert_eq!(water.spray.len(), 1);
		water.advance(0.5);
		assert_eq!(water.field.as_ref().unwrap().pending.len(), 9);
		assert!(water.spray.is_empty());
	});
}
