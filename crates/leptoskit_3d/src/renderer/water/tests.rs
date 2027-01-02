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
		Format::Rgba16Float,
		Usage::TEXTURE_BINDING | Usage::COPY_DST,
	);
	test(&gpu, Water::new(&sky));
}

/// The waves of `water`, once a frame has been drawn.
fn simulation(water: &Water) -> &Simulation {
	let targets = water.targets.as_ref().unwrap();
	targets.surface.sim.as_ref().unwrap()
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
		let mut r = hdr_renderer(gpu);
		const WIDTH: u32 = 48;
		const HEIGHT: u32 = 32;
		let tex = r.offscreen(WIDTH, HEIGHT).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, tex.format(), WIDTH, HEIGHT);
		r.render_with_water(&target, &mut water).unwrap();
		let resources = water.targets.as_ref().unwrap();
		let mirror = resources.reflection.color.clone();
		let states = resources.surface.sim.as_ref().map(|s| s.states.clone());
		for _ in 0..20 {
			water.advance(1. / 30.);
			r.render_with_water(&target, &mut water).unwrap();
		}

		let Some(sim) = water.targets.as_ref().unwrap().surface.sim.as_ref() else {
			assert!(
				!gpu.capabilities().is_modern()
					|| !gpu.capabilities().supports_compute
					|| !gpu.capabilities().supports_hdr_rgba16f_render
			);
			return;
		};
		assert_eq!(mirror, water.targets.as_ref().unwrap().reflection.color);
		assert_eq!(states.unwrap(), sim.states);
		verify_cells(gpu, &sim.states[sim.index]);
	});
}

// The state textures support copying. For the graph's HDR target, blit
// to a private staging texture first so render flags stay unchanged.
fn read_half(gpu: &Gpu, source: &wgpu::TextureView) -> Vec<[f32; 4]> {
	const CELL_SIZE: u32 = 8;
	let texture = source.texture();
	assert_eq!(texture.format(), Format::Rgba16Float);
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
	let staging;
	let copy = if texture.usage().contains(Usage::COPY_SRC) {
		texture
	} else {
		staging = scene_texture(
			gpu.device(),
			[texture.width(), texture.height()],
			texture.format(),
			Usage::COPY_SRC | Usage::RENDER_ATTACHMENT,
		);
		wgpu::util::TextureBlitter::new(gpu.device(), texture.format()).copy(
			gpu.device(),
			&mut encoder,
			source,
			&staging,
		);

		staging.texture()
	};

	encoder.copy_texture_to_buffer(
		copy.as_image_copy(),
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
	bytes
		.as_chunks::<8>()
		.0
		.iter()
		.map(|cell| {
			std::array::from_fn(|i| {
				half::f16::from_le_bytes([cell[2 * i], cell[2 * i + 1]]).to_f32()
			})
		})
		.collect()
}

fn verify_cells(gpu: &Gpu, texture: &wgpu::TextureView) {
	let side = texture.texture().width() as usize;
	assert_eq!(side, 192);
	let mut peak = 0f32;
	let mut silt = 0f32;

	for (index, [h, v, foam, solid]) in read_half(gpu, texture).into_iter().enumerate() {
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
fn a_drip_lands_once_where_its_trajectory_crosses_the_surface() {
	const FLIGHT: f32 = 0.2;
	const DROP_RADIUS: f32 = 0.002;

	with_water(|_, mut water| {
		let release = Vec3::new(0., 0.5 * GRAVITY * FLIGHT * FLIGHT, 0.);
		let bead = |w: &mut Water| w.drip(release, Vec3::X, DROP_RADIUS);
		assert!(!bead(&mut water));
		water = water.interactions(Vec2::ZERO, 4., |_| -1.);
		assert!(!water.drip(Vec3::NAN, Vec3::ZERO, DROP_RADIUS));
		assert!(!water.drip(release, Vec3::NAN, DROP_RADIUS));
		assert!(!water.drip(release, Vec3::X, -1.));
		assert!(!water.drip(-release, Vec3::ZERO, DROP_RADIUS));
		assert!(!water.drip(release + Vec3::Y * 3., Vec3::ZERO, DROP_RADIUS));
		assert!(!water.drip(release + Vec3::Z * 3., Vec3::ZERO, DROP_RADIUS));
		assert!(!water.drip(release, Vec3::ZERO, f32::NAN));
		assert!(bead(&mut water));
		water.advance(FLIGHT / 2.);
		assert!(water.field.as_ref().unwrap().pending.is_empty());
		water.advance(FLIGHT);
		water.advance(FLIGHT);
		assert!(water.drips.is_empty() && water.spray.is_empty());
		let field = water.field.as_ref().unwrap();
		assert_eq!(field.pending.len(), 1);
		let ring = field.pending[0].shape;
		assert!((ring.x - FLIGHT).abs() < 0.0001 && ring.w < 0., "{ring:?}");
	});
}

#[test]
fn drips_and_splashes_share_a_bounded_draw() {
	with_water(|gpu, water| {
		let mut water = water.interactions(Vec2::ZERO, 4., |_| -1.);
		const SIZE: u32 = 32;
		let bead = |w: &mut Water| w.drip(Vec3::Y, Vec3::ZERO, 0.001);

		for _ in 1..SPRAY_LIMIT {
			assert!(bead(&mut water));
		}

		assert_eq!(
			water.disturb(&[Disturbance {
				position: Vec2::ZERO,
				radius: 0.05,
				speed: -1.,
				velocity: Vec2::ZERO,
			}]),
			1
		);
		assert!(!bead(&mut water));
		water.advance(1. / 60.);

		if can_simulate(gpu) {
			let mut r = hdr_renderer(gpu);
			let tex = r.offscreen(SIZE, SIZE).unwrap();
			let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
			let target = RenderTarget::new(&view, tex.format(), SIZE, SIZE);
			r.render_with_water(&target, &mut water).unwrap();
			assert!(
				read_half(gpu, water.hdr_scene().unwrap())
					.iter()
					.flatten()
					.all(|v| v.is_finite())
			);
		}

		water.advance(1.);
		assert!(bead(&mut water));
	});
}

#[test]
fn a_stroke_sheds_bubbles_on_both_sides_then_expires() {
	with_water(|gpu, mut water| {
		let blade = |w: &mut Water| w.stroke(Vec2::ZERO, 0.19, -Vec2::X);
		assert!(!blade(&mut water));
		water = water
			.quality(Quality::Mobile)
			.motion(Vec2::ZERO, Vec2::ZERO, 0.)
			.interactions(Vec2::ZERO, 6., |_| -0.8);
		assert!(!water.stroke(Vec2::NAN, 0.2, Vec2::X));
		assert!(!water.stroke(Vec2::ZERO, -1., Vec2::X));
		assert!(!water.stroke(Vec2::ZERO, 0.19, Vec2::ZERO));
		assert!(!water.stroke(Vec2::splat(5.), 0.19, Vec2::X));
		assert!(blade(&mut water));
		if can_simulate(gpu) {
			let mut r = hdr_renderer(gpu);
			let view = r
				.offscreen(32, 32)
				.unwrap()
				.create_view(&wgpu::TextureViewDescriptor::default());
			let target = RenderTarget::new(&view, view.texture().format(), 32, 32);
			for _ in 0..15 {
				water.advance(1. / 30.);
				r.render_with_water(&target, &mut water).unwrap();
			}

			let sim = simulation(&water);
			let cells = read_half(gpu, &sim.states[sim.index]);
			// A paddle redistributes the surface. It must not pump water
			// into the patch while its two vortices spin down.
			let mean = cells.iter().map(|c| c[0]).sum::<f32>() / cells.len() as f32;
			let peak = cells.iter().map(|c| c[0].abs()).fold(0., f32::max);
			eprintln!("Paddle after 0.5 s: mean {mean} m, peak {peak} m");
			assert!(peak > 0.0005 && mean.abs() < 0.00002);
			let sums = cells
				.chunks_exact(cells.len() / 2)
				.map(|half| half.iter().map(|c| c[2]).sum::<f32>());
			for foam in sums {
				assert!(foam > 0.5 && foam < 100., "bubble sum {foam}");
			}
		}
		for _ in 1..STROKE_LIMIT {
			assert!(blade(&mut water));
		}

		assert!(!blade(&mut water));
		for _ in 0..3 {
			water.advance(1.);
		}

		assert!(water.strokes.is_empty());
		assert!(blade(&mut water));
	});
}

#[test]
fn long_sessions_keep_wave_phase_and_contact_ages() {
	with_water(|_, water| {
		let mut water = water.interactions(Vec2::ZERO, 6., |_| -1.);
		// Beyond f32's resolution even for a one-second increment.
		water.elapsed = 2f64.powi(25) - 1. / 256.;
		let point = Vec2::new(1., -0.5);
		let before = water.sample(point);
		let uv = water.scroll(Vec2::new(1., -1.));
		let splash = Disturbance {
			position: point,
			velocity: Vec2::ZERO,
			radius: 0.1,
			speed: -1.,
		};
		assert_eq!(water.disturb(&[splash]), 1);
		assert!(water.footprint(point, 0.25));
		water.advance(1. / 128.);
		let next = water.sample(point);
		let delta = (next.height - before.height).abs();
		assert!(delta > 1e-7 && delta < 0.0004, "height change {delta}");
		assert!((next.normal - before.normal).length() < 0.003);
		let moved = water.scroll(Vec2::new(1., -1.));
		let shift = (moved - uv + 256.).rem_euclid(Vec2::splat(512.)) - 256.;
		assert_eq!(shift, Vec2::new(1., -1.) / 128.);
		assert_eq!(water.spray[0].velocity.z, 1. / 128.);
		assert_eq!(water.pools[0].w, 1. / 128.);
		water.advance(1.);
		assert!(water.spray.is_empty());
		assert_eq!(water.field.unwrap().pending.len(), 9);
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

fn hdr_renderer(gpu: &Gpu) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	renderer
		.world_mut()
		.apply([Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			..Default::default()
		})]);
	renderer
}

fn smooth_over_time() -> Op {
	Op::SetPostProcess(PostProcessConfig {
		hdr: true,
		anti_aliasing: crate::AntiAliasing::OverTime,
		..Default::default()
	})
}

fn can_simulate(gpu: &Gpu) -> bool {
	let caps = gpu.capabilities();
	caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render
}

#[test]
fn a_new_surface_below_zero_starts_without_a_flood_mark() {
	with_water(|_, mut water| {
		water.set_level(-0.82);
		assert_eq!(water.high_mark, -0.82);
		water.set_level(-1.);
		water.advance(10.);
		assert!((water.high_mark + 0.84).abs() < 1e-6);
		water.advance(90.);
		assert_eq!(water.high_mark, -1.);
	});
}

#[test]
fn the_sun_loses_light_at_grazing_incidence() {
	assert_eq!(sun_transmission(0.), 0.);
	assert!((sun_transmission(1.) - 0.9796).abs() < 0.0001);
	let elevation = 5f32.to_radians().sin();
	let entering = elevation * sun_transmission(elevation);
	assert!((0.035..0.04).contains(&entering), "{entering}");
}

#[test]
fn a_caster_shades_the_water_without_resetting_its_waves() {
	use crate::{Asset, AssetId, NodeId, ProceduralMaterial, ShadowConfig, Transform};
	with_water(|gpu, water| {
		if !can_simulate(gpu) || !gpu.capabilities().supports_storage_in_fragment {
			return;
		}

		let mut r = hdr_renderer(gpu);
		let mut water =
			water
				.motion(Vec2::ZERO, Vec2::ZERO, 0.)
				.interactions(Vec2::ZERO, 6., |_| -2.);
		let world = r.world_mut();
		let asset = AssetId(1);
		let node = NodeId(1);
		world.apply([
			Op::LoadAsset {
				asset,
				path: "shade.glb".into(),
			},
			Op::Spawn {
				node,
				asset: Some(asset),
				parent: None,
			},
			Op::SetTransform {
				node,
				transform: Transform::from_translation(1., 1., 0.),
			},
			Op::SetLight(crate::Light {
				camera_space: false,
				direction: [-1., -1., 0.],
				intensity: 4.,
				..Default::default()
			}),
		]);
		world.take_loads();
		world.asset_loaded(
			asset,
			Ok(Arc::new(Asset::box_mesh(
				[0.8; 3],
				ProceduralMaterial::new(),
			))),
		);
		world.take_events();
		const SIZE: u32 = 64;
		let tex = r.offscreen(SIZE, SIZE).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), SIZE, SIZE);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(Vec3::new(0., 2., 3.), Vec3::ZERO, Vec3::Y),
			projection: glam::camera::rh::proj::directx::perspective(0.8, 1., 0.05, 50.),
			viewport: [0., 0., 64., 64.],
		}];
		target.views = &views;
		let mut draw = |enabled| {
			r.world_mut().apply([Op::SetShadows(ShadowConfig {
				enabled,
				max_distance: 12.,
				resolution: 512,
				..Default::default()
			})]);
			r.advance(0.);
			r.render_with_water(&target, &mut water).unwrap();
			let color = read_half(gpu, water.hdr_scene().unwrap())[32 * 64 + 32][0];
			let sim = simulation(&water);
			(color, sim.states[0].clone())
		};
		// Enable on the first frame so the shadow compiler runs synchronously.
		let (shade, state) = draw(true);
		let (lit, retained) = draw(false);
		assert_eq!(state, retained);
		assert!(lit > 0. && shade < lit * 0.1, "lit {lit}, shade {shade}");
		assert_eq!(draw(true).0, shade);
	});
}

fn white_sky(gpu: &Gpu, water: &mut Water) {
	let sky = water.sky.on(gpu).texture();
	gpu.queue().write_texture(
		sky.as_image_copy(),
		bytemuck::cast_slice(&[half::f16::ONE.to_bits(); 4]),
		wgpu::TexelCopyBufferLayout::default(),
		sky.size(),
	);
}

fn bank_box(gpu: &Gpu, material: crate::ProceduralMaterial, light: crate::Light) -> Renderer {
	use crate::{Asset, AssetId, NodeId};
	let mut r = hdr_renderer(gpu);
	let asset = AssetId(1);
	let world = r.world_mut();
	world.apply([
		Op::LoadAsset {
			asset,
			path: "post.glb".into(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(asset),
			parent: None,
		},
		Op::SetLight(light),
	]);
	world.take_loads();
	world.asset_loaded(asset, Ok(Arc::new(Asset::box_mesh([0.8; 3], material))));
	world.take_events();
	r.advance(0.);

	r
}

#[test]
fn a_wet_bank_shines_once_and_dries() {
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let light = crate::Light {
			direction: [0., -1., 0.],
			ambient: 0.,
			shadow: 0.,
			..Default::default()
		};
		let clay = crate::ProceduralMaterial::new().roughness(0.86);
		let mut r = bank_box(gpu, clay.clone().tidal(true), light);
		let tex = r.offscreen(64, 64).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), 64, 64);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(Vec3::Y, Vec3::ZERO, Vec3::NEG_Z),
			projection: glam::camera::rh::proj::directx::perspective(0.9, 1., 0.01, 5.),
			viewport: [0., 0., 64., 64.],
		}];
		target.views = &views;
		let draw = |r: &mut Renderer, water: &mut Water| {
			r.render_with_water(&target, water).unwrap();
			let lit = read_half(gpu, &water.targets.as_ref().unwrap().scene.color);
			let final_frame = read_half(gpu, water.hdr_scene().unwrap());
			// The bank fills the entire image. The water pass must leave
			// even the brightest specular reflection untouched.
			let changed = lit.iter().zip(&final_frame).position(|(a, b)| a != b);
			assert_eq!(changed, None, "first changed bank pixel");
			lit[32 * 64 + 32][0]
		};
		let mut water = water.motion(Vec2::ZERO, Vec2::ZERO, 0.);
		// The top of the box is 0.40 m above zero.
		water.set_level(0.35);
		let dry = draw(&mut r, &mut water);
		water.set_level(0.41);
		water.set_level(0.35);
		let wet = draw(&mut r, &mut water);
		assert_eq!(draw(&mut bank_box(gpu, clay, light), &mut water), dry);
		assert!(wet > dry * 1.5, "wet highlight {wet}, dry {dry}");
		water.advance(30.);
		assert_eq!(draw(&mut r, &mut water), dry);
	});
}

// The wall, submerged face and meniscus tests read rows of this square target.
const WALL_SIZE: u32 = 128;
const WALL_WIDTH: usize = WALL_SIZE as usize;

#[test]
fn a_dark_wall_blocks_the_sky_in_rough_water() {
	use crate::{Light, NodeId, ProceduralMaterial, Transform};

	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut water = water.motion(Vec2::ZERO, Vec2::X * 2., 0.).optics(Optics {
			scatter: Vec3::ZERO,
			sky_tint: Vec3::ONE,
			grazing_tint: Vec3::ONE,
			..Optics::TIDAL_CREEK
		});
		white_sky(gpu, &mut water);

		let black = ProceduralMaterial::new().base_color([0., 0., 0., 1.]);
		let mut r = bank_box(
			gpu,
			black,
			Light {
				intensity: 0.,
				ambient: 0.,
				..Default::default()
			},
		);
		let node = NodeId(1);
		r.world_mut().apply([Op::SetTransform {
			node,
			transform: Transform {
				translation: [0., 3., -5.],
				scale: [20., 10., 0.25],
				..Transform::IDENTITY
			},
		}]);
		let tex = r.offscreen(WALL_SIZE, WALL_SIZE).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), WALL_SIZE, WALL_SIZE);
		let eye = Vec3::new(0., 0.5, 4.);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
			projection: glam::camera::rh::proj::directx::perspective(0.8, 1., 0.01, 50.),
			viewport: [0., 0., WALL_SIZE as f32, WALL_SIZE as f32],
		}];
		target.views = &views;

		// These grazing rays hit water in front of the wall. Turning the
		// wall off must reveal a bright sky over exactly the same waves.
		let mut strip = |visible| {
			r.world_mut().apply([Op::SetVisible { node, visible }]);
			r.advance(0.);
			r.render_with_water(&target, &mut water).unwrap();
			let pixels = read_half(gpu, water.hdr_scene().unwrap());
			pixels.as_chunks::<WALL_WIDTH>().0[64..70]
				.iter()
				.flat_map(|row| &row[44..84])
				.map(|p| p[0])
				.sum::<f32>()
				/ 240.
		};
		let open = strip(false);
		let covered = strip(true);
		assert!(open > 0.25, "sky {open}");
		assert!(covered < 0.001, "wall {covered}, sky {open}");

		// The wall continues beyond the image. Even the last column
		// must stay dark when the wind bends a ray outside the mirror.
		let close = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(eye * 0.3, Vec3::ZERO, Vec3::Y),
			..views[0]
		}];
		target.views = &close;
		for wind in [Vec2::ZERO, Vec2::X * 2.] {
			water = water.motion(Vec2::ZERO, wind, 0.);
			r.render_with_water(&target, &mut water).unwrap();
			let pixels = read_half(gpu, water.hdr_scene().unwrap());
			for row in &pixels.as_chunks::<WALL_WIDTH>().0[64..70] {
				assert!(
					row[0][0] < 0.001 && row[WALL_WIDTH - 1][0] < 0.001,
					"wind {wind:?}, edges {:?} {:?}",
					row[0],
					row[WALL_WIDTH - 1]
				);
			}
		}
	});
}

#[test]
fn a_submerged_vertical_face_loses_blue_light() {
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		// A neutral, self-lit face isolates the path through the water.
		// At 8 cm down even a vertical ray loses most of its blue light.
		let white = crate::ProceduralMaterial::new().emissive([1.; 3], 1.);
		let mut r = bank_box(
			gpu,
			white,
			crate::Light {
				intensity: 0.,
				ambient: 0.,
				..Default::default()
			},
		);
		let mut water = water.motion(Vec2::ZERO, Vec2::ZERO, 0.).optics(Optics {
			absorption: Vec3::new(0.1, 1., 20.),
			scatter: Vec3::ZERO,
			bed_tint: Vec3::ONE,
			..Optics::TIDAL_CREEK
		});
		let tex = r.offscreen(WALL_SIZE, WALL_SIZE).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), WALL_SIZE, WALL_SIZE);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(
				Vec3::new(0., 0.34, 1.),
				Vec3::new(0., -0.08, 0.4),
				Vec3::Y,
			),
			projection: glam::camera::rh::proj::directx::perspective(0.8, 1., 0.01, 5.),
			viewport: [0., 0., WALL_SIZE as f32, WALL_SIZE as f32],
		}];
		target.views = &views;
		r.render_with_water(&target, &mut water).unwrap();
		let pixels = read_half(gpu, water.hdr_scene().unwrap());
		let rows = pixels.as_chunks::<WALL_WIDTH>().0;
		let dry = rows[WALL_WIDTH / 4][WALL_WIDTH / 2];
		let wet = rows[WALL_WIDTH / 2][WALL_WIDTH / 2];
		assert!(
			dry[0] > 0.9 && (dry[2] - dry[0]).abs() < 0.01,
			"dry {dry:?}"
		);
		assert!(wet[0] > 0.5 && wet[2] < 0.25 * wet[0], "submerged {wet:?}");

		// Follow the green channel through the longer return path. At
		// this coefficient the face remains visible all the way down.
		let mut previous = wet[1];
		for row in rows.iter().skip(WALL_WIDTH / 2 + 8).step_by(8).take(5) {
			let green = row[WALL_WIDTH / 2][1];
			assert!((0.1..previous).contains(&green), "{previous} to {green}");
			previous = green;
		}
	});
}

#[test]
fn the_contact_highlight_climbs_with_the_water() {
	use crate::ProceduralMaterial;
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut water = water.motion(Vec2::ZERO, Vec2::ZERO, 0.).optics(Optics {
			sky_tint: Vec3::ONE,
			..Optics::TIDAL_CREEK
		});
		white_sky(gpu, &mut water);
		let black = ProceduralMaterial::new().base_color([0., 0., 0., 1.]);
		let mut r = bank_box(
			gpu,
			black,
			crate::Light {
				intensity: 0.,
				ambient: 0.,
				..Default::default()
			},
		);
		let tex = r.offscreen(WALL_SIZE, WALL_SIZE).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), WALL_SIZE, WALL_SIZE);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(
				Vec3::new(0., 0.11, 0.6),
				Vec3::new(0., 0., 0.4),
				Vec3::Y,
			),
			projection: glam::camera::rh::proj::directx::perspective(0.70, 1., 0.01, 5.),
			viewport: [0., 0., WALL_SIZE as f32, WALL_SIZE as f32],
		}];
		target.views = &views;
		// Against a black vertical wall, the uniform white sky should
		// be visible in a narrow band at the waterline, even without sun.
		let mut line = |level, hulls: &[Hull]| {
			water.set_level(level);
			water.set_hulls(hulls).unwrap();
			r.render_with_water(&target, &mut water).unwrap();
			let pixels = read_half(gpu, water.hdr_scene().unwrap());
			(40..65)
				.filter(|&row| pixels[row * WALL_WIDTH + WALL_WIDTH / 2][0] > 0.135)
				.collect::<Vec<_>>()
		};
		let low = line(0., &[]);
		let high = line(0.016, &[]);
		assert!((1..=4).contains(&low.len()), "low tide {low:?}");
		assert!((1..=4).contains(&high.len()), "high tide {high:?}");
		assert!(low[0] >= high[0] + 9 && low[0] <= high[0] + 13);
		// A receding tide leaves the contact, but no film on a dry prop.
		assert_eq!(line(0., &[]), low);
		// The same wall seen inside a masked boat must stay dry.
		let hull = Hull::new(&[
			Vec2::new(-0.5, 0.),
			Vec2::new(0.5, 0.),
			Vec2::new(0.5, 0.55),
			Vec2::new(-0.5, 0.55),
		])
		.unwrap();
		assert!(line(0., &[hull]).is_empty());
	});
}

#[test]
fn lifted_silt_needs_depth_and_fades_below_clear_water() {
	with_water(|gpu, mut water| {
		if !can_simulate(gpu) {
			return;
		}

		// A red tracer under white light isolates the lifted sediment.
		// Freeze one field and look through three depths at the same bed.
		const SIDE: u32 = 64;
		const BED: f32 = 0.4;
		const DEPTHS: [f32; 3] = [0.025, 0.16, 0.9];
		const EXTINCTION: f32 = 15.;

		let mut renderer = bank_box(
			gpu,
			crate::ProceduralMaterial::new().base_color([0., 0., 0., 1.]),
			crate::Light {
				intensity: 0.,
				ambient: 0.,
				..Default::default()
			},
		);
		white_sky(gpu, &mut water);
		let mut water = water
			.motion(Vec2::ZERO, Vec2::ZERO, 0.)
			.optics(Optics {
				sediment: Vec3::X,
				absorption: Vec3::splat(EXTINCTION),
				scatter: Vec3::ZERO,
				scum: Vec3::ZERO,
				foam: Vec3::ZERO,
				sky_tint: Vec3::ZERO,
				..Optics::TIDAL_CREEK
			})
			.interactions(Vec2::ZERO, 4., |_| BED);
		water.disturb(&[Disturbance {
			position: Vec2::ZERO,
			velocity: Vec2::ZERO,
			speed: -0.54,
			radius: 0.18,
		}]);
		water.advance(1. / 60.);

		let tex = renderer.offscreen(SIDE, SIDE).unwrap();
		let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, tex.format(), SIDE, SIDE);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(2. * Vec3::Y, Vec3::ZERO, -Vec3::Z),
			projection: glam::camera::rh::proj::directx::perspective(0.42, 1., 0.01, 5.),
			viewport: [0., 0., SIDE as f32, SIDE as f32],
		}];
		target.views = &views;
		let [edge, shallow, deep] = DEPTHS.map(|depth| {
			water.set_level(BED + depth);
			renderer.render_with_water(&target, &mut water).unwrap();
			let pixels = read_half(gpu, water.hdr_scene().unwrap());
			let centre = pixels[((SIDE + 1) * SIDE / 2) as usize];
			centre[0] - centre[1]
		});

		eprintln!("tracer at edge {edge}, in shallows {shallow}, at depth {deep}");
		assert!((0.01..0.04).contains(&edge), "edge {edge}");
		assert!((0.04..0.09).contains(&shallow), "shallows {shallow}");
		assert!((0.0..0.0001).contains(&deep), "deep {deep}");
	});
}

#[test]
fn water_radiance_scales_with_the_sun_and_sky() {
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut r = hdr_renderer(gpu);
		// Suppress reflected sky here to isolate the diffuse albedo.
		// Compare the transmitted red light under a uniform sky and a directional sun.
		const SUN_COSINE: f32 = 0.6;
		const SUN_POWER: f32 = 2.;
		let optics = Optics {
			sky_tint: Vec3::ZERO,
			grazing_tint: Vec3::ZERO,
			scatter: Vec3::splat(0.25),
			..Optics::TIDAL_CREEK
		};
		let mut water = water
			.optics(optics)
			.interactions(Vec2::ZERO, 12., |_| -0.14);
		let impact = Disturbance {
			position: Vec2::ZERO,
			radius: 0.28,
			speed: -1.8,
			velocity: Vec2::X,
		};
		water.disturb(&[impact]);
		water.advance(0.06);

		const WIDTH: u32 = 160;
		const HEIGHT: u32 = 128;
		let view = r
			.offscreen(WIDTH, HEIGHT)
			.unwrap()
			.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, view.texture().format(), WIDTH, HEIGHT);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(Vec3::new(0., 1., 1.5), Vec3::ZERO, Vec3::Y),
			projection: glam::camera::rh::proj::directx::perspective(
				0.8,
				WIDTH as f32 / HEIGHT as f32,
				0.05,
				100.,
			),
			viewport: [0., 0., WIDTH as f32, HEIGHT as f32],
		}];

		target.views = &views;
		// Keep the state and camera fixed. Read the linear picture before
		// the display transform, including foam, sediment and the splash.
		let mut draw = |sky: f32, sun: f32| {
			let tex = water.sky.on(gpu).texture();
			let rgb = [sky, sky * 0.5, sky * 0.25, 1.].map(|v| half::f16::from_f32(v).to_bits());
			gpu.queue().write_texture(
				tex.as_image_copy(),
				bytemuck::cast_slice(&rgb),
				wgpu::TexelCopyBufferLayout::default(),
				tex.size(),
			);
			r.world_mut().apply([Op::SetLight(crate::Light {
				camera_space: false,
				ambient: 0.,
				shadow: 0.,
				intensity: sun,
				direction: [0.8, -SUN_COSINE, 0.],
				..Default::default()
			})]);
			r.render_with_water(&target, &mut water).unwrap();
			read_half(gpu, water.hdr_scene().unwrap())
		};

		let dark = draw(0., 0.);
		assert!(dark.iter().all(|p| p[..3] == [0.; 3]));
		let lit = draw(1., SUN_POWER);
		let bright = draw(2., 2. * SUN_POWER);
		let direct = draw(0., SUN_POWER);
		let sky = draw(1., 0.);
		assert!(direct.iter().any(|p| p[0] > 0.05));
		assert!(sky.iter().any(|p| p[0] > 0.05));
		let ratio = direct[0][0] / sky[0][0];
		let expected =
			SUN_COSINE * SUN_POWER * sun_transmission(SUN_COSINE) / (0.934 * std::f32::consts::PI);
		assert!(
			(ratio - expected).abs() < 0.001,
			"{ratio} versus {expected}"
		);

		let mut worst = 0f32;
		for (a, b) in lit.iter().zip(bright) {
			for i in 0..3 {
				let expected = 2. * a[i];
				let tolerance =
					expected * half::f16::EPSILON.to_f32() + half::f16::from_bits(1).to_f32();
				worst = worst.max((b[i] - expected).abs());
				assert!(
					(b[i] - expected).abs() <= tolerance,
					"{a:?} doubled to {b:?}"
				);
			}
		}

		eprintln!(
			"{} black pixels, worst linear doubling error {worst}, sun/sky ratio {ratio}",
			dark.len()
		);
	});
}

// Sum across Z before projecting the impulse onto modes along X.
// The leapfrog energy v² + omega² h(t) h(t-1) measures the envelope,
// even at a zero crossing where all energy has become kinetic.
fn wave_bands(cells: &[[f32; 4]]) -> (f32, f32, f32) {
	const SIDE: usize = 384;
	const COURANT_SQUARED: f32 = 0.4;
	const LONG_MODE: usize = 30; // 12 m / 0.4 m
	let mut columns = [Vec2::ZERO; SIDE];

	for (i, cell) in cells.iter().enumerate() {
		columns[i % SIDE] += Vec2::new(cell[0], cell[1]);
	}

	let energy = |mode: usize| {
		let k = std::f32::consts::TAU * mode as f32 / SIDE as f32;
		let mut h = Vec2::ZERO;
		let mut velocity = Vec2::ZERO;

		for (i, &column) in columns.iter().enumerate() {
			let basis = Vec2::from_angle(k * i as f32);

			h += basis * column.x;
			velocity += basis * column.y;
		}

		let omega_squared = 2. * COURANT_SQUARED * (1. - k.cos());
		velocity.length_squared() + omega_squared * h.dot(h - velocity)
	};
	let short = (SIDE / 4..=SIDE / 2).map(energy).sum();
	(short, energy(LONG_MODE).sqrt(), energy(12).sqrt())
}

#[test]
fn an_impulse_loses_grid_scale_energy_but_keeps_the_long_wave() {
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		const SPAN: f32 = 12.;
		const SIDE: u32 = 32;
		const HALF_SECOND: usize = 30;
		const STEP: f32 = 1. / 60.;
		let mut r = hdr_renderer(gpu);
		let mut water = water
			.quality(Quality::Full)
			.interactions(Vec2::ZERO, SPAN, |_| -1.);
		let view = r
			.offscreen(SIDE, SIDE)
			.unwrap()
			.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, view.texture().format(), SIDE, SIDE);
		let dx = SPAN / water.field.as_ref().unwrap().side as f32;
		let contact = Disturbance {
			position: Vec2::splat(dx * 0.5),
			radius: dx * 3.,
			speed: -0.49,
			velocity: Vec2::ZERO,
		};
		assert_eq!(water.disturb(&[contact]), 1);
		let mut measure = |steps| {
			for _ in 0..steps {
				water.advance(STEP);
				r.render_with_water(&target, &mut water).unwrap();
			}

			let sim = simulation(&water);
			wave_bands(&read_half(gpu, &sim.states[sim.index]))
		};

		let (short, long, metre) = measure(1);
		let (tail, crest, _) = measure(HALF_SECOND);
		assert!(short > 0. && long > 0.);
		eprintln!(
			"After 0.5 s, 2–4 cell energy {:.2}%, 40 cm amplitude {:.2}%",
			100. * tail / short,
			100. * crest / long
		);
		assert!(tail < short * 0.1);
		assert!(crest > long * 0.7 && crest <= long);
		let (_, wake, swell) = measure(5 * HALF_SECOND);
		eprintln!(
			"After 3 s, 40 cm amplitude {:.2}%, 1 m amplitude {:.2}%",
			100. * wake / long,
			100. * swell / metre
		);
		assert!(wake > long * 0.6 && wake <= long);
		assert!(swell > metre * 0.7 && swell <= metre);
	});
}

fn post_and_mover(gpu: &Gpu) -> Renderer {
	use crate::{Asset, AssetId, NodeId, ProceduralMaterial, Transform};
	const POST: [f32; 3] = [1.4, 5., 0.15];
	const RADIANCE: f32 = 8.;

	let mut r = hdr_renderer(gpu);
	let world = r.world_mut();

	// The nearer green mover would hide the red post from the capture point.
	for (id, z, colour) in [(1, -10., [1., 0., 0.]), (2, -5., [0., 1., 0.])] {
		let asset = AssetId(id);
		let node = NodeId(id);
		world.apply([
			Op::LoadAsset {
				asset,
				path: "post.glb".into(),
			},
			Op::Spawn {
				node,
				asset: Some(asset),
				parent: None,
			},
			Op::SetTransform {
				node,
				transform: Transform::from_translation(0., POST[1] * 0.5, z),
			},
		]);
		world.take_loads();
		let mat = ProceduralMaterial::new()
			.base_color([0., 0., 0., 1.])
			.emissive(colour, RADIANCE);
		world.asset_loaded(asset, Ok(Arc::new(Asset::box_mesh(POST, mat))));
		world.take_events();
	}

	world.apply([Op::SetLight(crate::Light {
		intensity: 0.,
		ambient: 0.,
		..Default::default()
	})]);
	r.advance(0.);

	r
}

#[test]
fn captured_and_live_banks_follow_camera_exposure() {
	use crate::{NodeId, Sky};

	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut r = post_and_mover(gpu);
		let banks = Surroundings::new(Vec3::ZERO, 10.);
		let sky = |ev100| {
			Op::SetSky(Some(Sky {
				ev100,
				sun_illuminance: [0.; 3],
				sky_illuminance: 1.,
				visibility: f32::INFINITY,
				..Sky::default()
			}))
		};
		r.world_mut().apply([
			sky(3.),
			Op::SetVisible {
				node: NodeId(2),
				visible: false,
			},
		]);
		r.advance(0.);
		r.capture_surroundings(&banks, |id, _| id == NodeId(1))
			.unwrap();
		let mut water = water
			.motion(Vec2::ZERO, Vec2::ZERO, 0.)
			.surroundings(&banks);
		let texture = r.offscreen(128, 128).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, texture.format(), 128, 128);
		let views = [ViewParams {
			view: glam::camera::rh::view::look_at_mat4(Vec3::new(0., 1., 3.), Vec3::ZERO, Vec3::Y),
			projection: glam::camera::rh::proj::directx::perspective(0.9, 1., 0.05, 50.),
			viewport: [0., 0., 128., 128.],
		}];
		target.views = &views;
		// Hiding the emissive post in the live view reveals the stored one
		// in the same pixel. One stop should halve both linear radiances.
		let mut red = |ev, visible| {
			r.world_mut().apply([
				sky(ev),
				Op::SetVisible {
					node: NodeId(1),
					visible,
				},
			]);
			r.advance(0.);
			r.render_with_water(&target, &mut water).unwrap();
			read_half(gpu, water.hdr_scene().unwrap())[64 * 128 + 64][0]
		};
		for visible in [true, false] {
			let bright = red(3., visible);
			let dim = red(4., visible);
			assert!(bright > 0.05);
			assert!(
				(dim / bright - 0.5).abs() < 0.01,
				"live {visible}: {bright} to {dim}"
			);
		}
	});
}

#[test]
fn capture_keeps_the_post_and_leaves_out_the_mover() {
	use crate::NodeId;

	const SIDE: u32 = 128;
	const FOV: f32 = 0.9;
	const NEAR: f32 = 0.05;
	const FAR: f32 = 50.;
	const MIN_RED: f32 = 0.15;

	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut r = post_and_mover(gpu);
		let banks = Surroundings::new(Vec3::ZERO, 10.);
		let static_post = |id, name: &str| id == NodeId(1) && name == "box";
		r.capture_surroundings(&banks, static_post).unwrap();
		assert_eq!(r.frames(), 0, "a capture consumed the first frame");
		let strip = banks.ready(gpu).unwrap();
		let initial = read_half(gpu, &strip.view);
		assert!(initial.iter().any(|p| p[0] > 7. && p[3] == 1.));
		assert!(initial.iter().all(|p| p[1] < 0.001));

		r.world_mut().apply([Op::SetExposure(0.125)]);
		r.capture_surroundings(&banks, static_post).unwrap();
		let again = banks.ready(gpu).unwrap();
		assert_eq!(strip.view, again.view);
		assert_eq!(initial, read_half(gpu, &again.view));

		// Remove both from the live mirror. Only the strip can show the post.
		r.world_mut().apply([1, 2].map(|i| Op::SetVisible {
			node: NodeId(i),
			visible: false,
		}));
		r.advance(0.);
		let texture = r.offscreen(SIDE, SIDE).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let projection = glam::camera::rh::proj::directx::perspective(FOV, 1., NEAR, FAR);
		let draw = |r: &mut Renderer, water: &mut Water, x: f32| {
			let mut target = RenderTarget::new(&view, texture.format(), SIDE, SIDE);
			let camera = glam::camera::rh::view::look_at_mat4(
				Vec3::new(x, 1., 3.),
				Vec3::new(x, 0., 0.),
				Vec3::Y,
			);
			let views = [ViewParams {
				view: camera,
				projection,
				viewport: [0., 0., SIDE as f32, SIDE as f32],
			}];
			target.views = &views;
			r.render_with_water(&target, water).unwrap();
			read_half(gpu, water.hdr_scene().unwrap())
		};
		let mut water = water.motion(Vec2::ZERO, Vec2::ZERO, 0.);
		let plain = draw(&mut r, &mut water, 2.);
		let empty = Surroundings::new(Vec3::ZERO, 10.);
		water = water.surroundings(&empty);
		assert_eq!(draw(&mut r, &mut water, 2.), plain);
		r.capture_surroundings(&empty, |_, _| false).unwrap();
		assert_eq!(draw(&mut r, &mut water, 2.), plain);

		let invalid = Surroundings::new(Vec3::ZERO, f32::NAN);
		assert!(r.capture_surroundings(&invalid, |_, _| true).is_err());
		assert!(invalid.ready(gpu).is_none());

		water = water.surroundings(&banks);

		for x in [-2., 2.] {
			let pixels = draw(&mut r, &mut water, x);
			let (rows, _) = pixels.as_chunks::<{ SIDE as usize }>();
			let row = &rows[(SIDE / 2) as usize];
			let lit: Vec<_> = row
				.iter()
				.enumerate()
				.filter(|(_, p)| p[0] > MIN_RED)
				.map(|(i, _)| i as f32 + 0.5)
				.collect();
			assert!(!lit.is_empty(), "no reflection at {x}");
			let middle = lit.iter().sum::<f32>() / lit.len() as f32;
			// The centre ray drops 1 m in 3 m. Its reflection reaches the
			// bank 13 m ahead, at a slant depth of 13 * sqrt(10) / 3.
			let expected =
				(SIDE / 2) as f32 * (1. - x * projection.x_axis.x * 3. / (13. * 10_f32.sqrt()));
			assert!((middle - expected).abs() < 2., "{middle} vs {expected}");
		}
	});
}

/// A window that is dragged larger must not still the waves in it, or compile
/// its shaders again.
#[test]
fn another_size_of_picture_keeps_the_waves() {
	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut r = hdr_renderer(gpu);
		let mut water = water.interactions(Vec2::ZERO, 8., |_| -1.);
		let mut draw = |water: &mut Water, size: u32| {
			let picture = r.offscreen(size, size).unwrap();
			let view = picture.create_view(&wgpu::TextureViewDescriptor::default());
			let target = RenderTarget::new(&view, picture.format(), size, size);
			water.advance(1. / 60.);
			r.render_with_water(&target, water).unwrap();
			let sim = simulation(water);
			let pipelines = &water.targets.as_ref().unwrap().surface.pipelines;
			let waves = read_half(gpu, &sim.states[sim.index]);
			let height = waves
				.iter()
				.fold(0_f32, |most, cell| most.max(cell[0].abs()));
			(sim.states.clone(), pipelines.clone(), height)
		};
		water.disturb(&[Disturbance {
			position: Vec2::ZERO,
			radius: 0.3,
			speed: -2.,
			velocity: Vec2::ZERO,
		}]);
		let (states, pipelines, before) = draw(&mut water, 32);
		let (kept, same, after) = draw(&mut water, 48);
		assert!(before > 0. && after > before * 0.5, "{before} {after}");
		assert_eq!((kept, same), (states, pipelines));
	});
}

/// Water made before there was a GPU looks like water made with one, and goes
/// on with the next when that one is lost.
#[test]
fn a_picture_of_the_sky_is_mirrored_on_any_gpu() {
	with_water(|gpu, _| {
		let sky = HdrImage::procedural_sky(
			[0.1, 0.3, 0.9],
			[0.9, 0.6, 0.3],
			[0.1; 3],
			[0.3, 0.4, -1.],
			[1., 0.8, 0.5],
			4.,
			64,
			32,
		);
		let mut sent = Sky::from_picture(&sky);
		let mut from_texture = Water::new(sent.on(gpu));
		let mut from_picture = Water::under(&sky);
		let draw = |gpu: &Gpu, water: &mut Water| {
			let mut r = hdr_renderer(gpu);
			r.render_to_rgba_with_water(48, 32, water).unwrap()
		};
		let first = draw(gpu, &mut from_picture);
		assert_eq!(first, draw(gpu, &mut from_texture));
		assert!(
			first
				.as_chunks::<4>()
				.0
				.iter()
				.any(|pixel| pixel[..3] != first[..3])
		);
		let other = Gpu::headless().unwrap();
		assert_ne!(gpu.generation(), other.generation());
		assert_eq!(first, draw(&other, &mut from_picture));
	});
}

/// Plain water puts itself through the tone curve when nothing does it later.
#[test]
fn plain_water_looks_the_same_with_hdr_and_without() {
	with_water(|gpu, _| {
		if !can_simulate(gpu) {
			return;
		}

		let picture = HdrImage {
			width: 1,
			height: 1,
			pixels: vec![[0.5, 0.7, 0.9, 1.]],
		};
		let draw = |hdr: bool, sky: Option<crate::Sky>| {
			let mut r = bank_box(
				gpu,
				crate::ProceduralMaterial::new(),
				crate::Light::default(),
			);
			let camera = crate::Transform {
				translation: [0., 1., 3.],
				..crate::Transform::IDENTITY
			};
			r.world_mut().apply([
				Op::SetPostProcess(PostProcessConfig {
					hdr,
					..Default::default()
				}),
				Op::SetExposure(1.4),
				Op::SetSky(sky),
				Op::SetBackdrop(Backdrop::Sky),
				Op::SetCamera {
					transform: camera,
					fov_y: 0.9,
					near: 0.1,
					far: 100.,
				},
			]);
			let mut water = Water::under(&picture).quality(Quality::Plain);
			r.render_to_rgba_with_water(48, 32, &mut water).unwrap()
		};

		for sky in [None, Some(crate::Sky::default())] {
			let (plain, hdr) = (draw(false, sky), draw(true, sky));
			let apart = plain.iter().zip(&hdr).map(|(a, b)| a.abs_diff(*b)).max();
			assert!(apart <= Some(2), "{apart:?} apart under {sky:?}");
		}
	});
}

#[test]
fn a_creek_is_finished_once_it_stands_still() {
	const SIZE: u32 = 64;
	const SPEED: Vec2 = Vec2::X;
	const WAVES: f32 = 0.05;

	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut water = water.motion(SPEED, Vec2::ZERO, WAVES);
		let mut renderer = hdr_renderer(gpu);
		renderer.world_mut().apply([
			smooth_over_time(),
			Op::SetBackdrop(Backdrop::Color([0.2, 0.3, 0.4, 1.])),
		]);
		let texture = renderer.offscreen(SIZE, SIZE).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, Format::Rgba8Unorm, SIZE, SIZE);
		let mut frame = |water: &mut Water, seconds: f32| {
			water.advance(seconds);
			renderer.advance(0.);
			renderer.render_with_water(&target, water).unwrap();
			// How many frames the last picture holds, on the water.
			let near = SIZE * (SIZE - 4) + SIZE / 2;
			let kept = read_half(gpu, water.hdr_scene().unwrap())[near as usize][3].abs();
			(renderer.world().needs_frame(), kept)
		};

		for _ in 0..70 {
			let (needs_frame, kept) = frame(&mut water, 1. / 60.);
			assert!(needs_frame && kept < 3., "its waves go on: {kept}");
		}

		let still: Vec<_> = (0..70).map(|_| frame(&mut water, 0.)).collect();
		let frames = still.iter().filter(|(needs_frame, _)| *needs_frame).count();
		assert_eq!(frames, 63, "the 64th is the last: {still:?}");
		assert!(still[69].1 > 60., "{still:?}");
		let (needs_frame, kept) = frame(&mut water, 1. / 60.);
		assert!(needs_frame && kept < 3., "{kept}");
	});
}

/// No motion tells where a drop comes from. Mixed with the frames before, it
/// would nearly vanish and leave a trail.
#[test]
fn drops_that_fall_are_whole_and_leave_no_trail() {
	const SIZE: u32 = 96;
	const CAMERA: crate::Transform = crate::Transform::from_translation(0., 0.6, 1.5);
	/// How far drops are apart, where they set out.
	const APART: f32 = 0.08;
	/// The least light that is seen.
	const FAINT: f32 = 0.02;

	with_water(|gpu, water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut water = water.interactions(Vec2::ZERO, 8., |_| -1.);
		let mut renderer = hdr_renderer(gpu);
		renderer.world_mut().apply([
			smooth_over_time(),
			Op::SetBackdrop(Backdrop::Color([0.2, 0.3, 0.4, 1.])),
			Op::SetCamera {
				transform: CAMERA,
				fov_y: 0.3,
				near: 0.05,
				far: 100.,
			},
		]);
		let texture = renderer.offscreen(SIZE, SIZE).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, Format::Rgba8Unorm, SIZE, SIZE);
		// How bright each pixel above the horizon is, where only drops are.
		let frame = |renderer: &mut Renderer, water: &mut Water, seconds: f32| -> Vec<f32> {
			water.advance(seconds);
			renderer.render_with_water(&target, water).unwrap();
			let picture = read_half(gpu, water.hdr_scene().unwrap());
			let above = picture.iter().take((SIZE * SIZE / 2 - SIZE) as usize);
			above.map(|pixel| pixel[1]).collect()
		};

		for drop in 0..12 {
			let x = ((drop % 4) as f32 - 1.5) * APART;
			assert!(water.drip(Vec3::new(x, 0.75, 0.), Vec3::ZERO, 0.006));
			frame(&mut renderer, &mut water, 1. / 60.);
		}

		let mixed = frame(&mut renderer, &mut water, 1. / 60.);
		renderer.cut();
		let alone = frame(&mut renderer, &mut water, 0.);
		renderer
			.world_mut()
			.apply([Op::SetPostProcess(PostProcessConfig {
				hdr: true,
				..Default::default()
			})]);
		let plain = frame(&mut renderer, &mut water, 0.);
		let [now, whole, plain] =
			[&mixed, &alone, &plain].map(|picture| picture.iter().sum::<f32>());
		assert!(whole > 5. && now > whole * 0.8, "{now} of {whole}");
		assert!(
			(whole / plain - 1.).abs() < 0.2,
			"{whole}, and {plain} without"
		);

		// The two are shifted by less than a pixel.
		let side = SIZE as usize;
		let near =
			|at: usize| [0, 1, side - 1, side, side + 1].map(|by| [at.saturating_sub(by), at + by]);
		let lit = |at: usize| alone.get(at).is_some_and(|light| *light > FAINT);
		let trail = (0..mixed.len())
			.filter(|at| mixed[*at] > FAINT && !near(*at).as_flattened().iter().any(|at| lit(*at)));
		let trail: Vec<_> = trail.map(|at| (at % side, at / side, mixed[at])).collect();
		assert!(trail.is_empty(), "it leaves a trail: {trail:?}");
	});
}

/// Water is always on the move, so nothing tells what has only just come out from
/// behind something.
#[test]
fn what_passes_in_front_of_water_leaves_no_trail() {
	use crate::{NodeId, Transform};
	const SIZE: u32 = 96;
	const CAMERA: Transform = Transform::from_translation(0., 1.5, 2.);
	/// Where it is at first, and how far it goes in a frame.
	const START: Vec3 = Vec3::new(-0.5, 2.5, -5.);
	const PACE: f32 = 0.05;

	with_water(|gpu, mut water| {
		if !can_simulate(gpu) {
			return;
		}

		let mut renderer = post_and_mover(gpu);
		renderer.world_mut().apply([
			smooth_over_time(),
			Op::SetBackdrop(Backdrop::Color([0., 0., 0., 1.])),
			Op::SetLight(crate::Light {
				intensity: 0.,
				ambient: 0.,
				shadow: 0.,
				..Default::default()
			}),
			Op::Remove { node: NodeId(1) },
			Op::SetCamera {
				transform: CAMERA,
				fov_y: 0.7,
				near: 0.05,
				far: 100.,
			},
		]);
		let texture = renderer.offscreen(SIZE, SIZE).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, Format::Rgba8Unorm, SIZE, SIZE);

		// It glows, goes right by a pixel in each frame, and stands on the water.
		for step in 0..24 {
			renderer.world_mut().apply([Op::SetTransform {
				node: NodeId(2),
				transform: Transform::from_translation(
					START.x + step as f32 * PACE,
					START.y,
					START.z,
				),
			}]);
			renderer.advance(1. / 60.);
			water.advance(1. / 60.);
			renderer.render_with_water(&target, &mut water).unwrap();
		}

		let picture = read_half(gpu, water.hdr_scene().unwrap());
		let row: Vec<_> = picture[60 * SIZE as usize..].iter().map(|c| c[1]).collect();
		assert!(row[50] > 7., "it is here: {}", row[50]);
		let trail = &row[24..45];
		assert!(trail.iter().all(|light| *light < 0.01), "{trail:?}");
	});
}
