//! Benchmarks multi-object and multi-character outdoor scenes on the host GPU:
//! CPU frame prep time, steady-state heap allocations, draw call counts, GPU
//! pass timings, and pixel hashes for bit-identical parity verification.
//!
//! ```sh
//! mbx bench --locked -p leptoskit_3d --bench crowd
//! ```

fn main() {
	#[cfg(not(target_arch = "wasm32"))]
	native::main();
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/support/fixture.rs"]
mod fixture;

/// Counts heap allocations and bytes on the active thread without allocating.
#[cfg(not(target_arch = "wasm32"))]
#[expect(unsafe_code, reason = "a counting global allocator requires unsafe")]
mod counted {
	#![allow(clippy::missing_const_for_thread_local)]
	use std::alloc::GlobalAlloc;
	use std::alloc::Layout;
	use std::alloc::System;
	use std::cell::Cell;

	thread_local! {
		static STATS: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
	}

	struct Counting;

	#[global_allocator]
	static ALLOCATOR: Counting = Counting;

	fn record(bytes: usize) {
		let _ = STATS.try_with(|cell| {
			if let Some((count, total)) = cell.get() {
				cell.set(Some((count + 1, total + bytes)));
			}
		});
	}

	// SAFETY: Delegates directly to `System` with identical arguments and never allocates.
	unsafe impl GlobalAlloc for Counting {
		unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
			record(layout.size());
			// SAFETY: Caller upholds GlobalAlloc layout invariants.
			unsafe { System.alloc(layout) }
		}

		unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
			// SAFETY: `ptr` was allocated by `System` with `layout`.
			unsafe { System.dealloc(ptr, layout) }
		}

		unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
			record(new_size);
			// SAFETY: Caller upholds GlobalAlloc realloc invariants.
			unsafe { System.realloc(ptr, layout, new_size) }
		}
	}

	/// Runs `work` and returns `(output, allocation_count, allocated_bytes)`.
	pub fn measure<T>(work: impl FnOnce() -> T) -> (T, usize, usize) {
		STATS.set(Some((0, 0)));
		let output = work();
		let (count, bytes) = STATS.take().unwrap_or_default();
		(output, count, bytes)
	}
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
	use std::sync::Arc;
	use std::time::Duration;
	use std::time::Instant;

	use leptoskit_3d::wgpu;
	use leptoskit_3d::*;

	use super::counted;
	use super::fixture;

	const WIDTH: u32 = 1280;
	const HEIGHT: u32 = 720;
	const WARMUP: usize = 6;
	const SAMPLES: usize = 25;

	fn prop_assets() -> Vec<Arc<Asset>> {
		let green = ProceduralMaterial::new().base_color([0.2, 0.55, 0.25, 1.0]);
		let stone = ProceduralMaterial::new().base_color([0.48, 0.46, 0.44, 1.0]);
		let wood = ProceduralMaterial::new().base_color([0.45, 0.28, 0.14, 1.0]);
		let gold = ProceduralMaterial::new()
			.base_color([0.85, 0.68, 0.2, 1.0])
			.metallic(0.9)
			.roughness(0.25);
		let floor = ProceduralMaterial::new()
			.base_color([0.38, 0.42, 0.34, 1.0])
			.roughness(0.9);
		vec![
			Arc::new(Asset::plane(120.0, 120.0, 8, floor)),
			Arc::new(Asset::sphere(0.45, 16, 10, green.roughness(0.75))),
			Arc::new(Asset::box_mesh([0.7, 1.2, 0.7], stone.roughness(0.85))),
			Arc::new(Asset::cylinder(0.22, 0.22, 1.6, 12, wood.roughness(0.8))),
			Arc::new(Asset::torus(0.35, 0.12, 16, 10, gold)),
		]
	}

	fn camera_op(turn: f32, distance: f32, height: f32) -> Op {
		let (sin, cos) = turn.sin_cos();
		let (half_sin, half_cos) = (turn * 0.5).sin_cos();
		let (tilt_sin, tilt_cos) = (-0.18_f32).sin_cos();
		Op::SetCamera {
			transform: Transform {
				translation: [sin * distance, height, cos * distance],
				rotation: [
					half_cos * tilt_sin,
					half_sin * tilt_cos,
					-half_sin * tilt_sin,
					half_cos * tilt_cos,
				],
				scale: [1.0; 3],
			},
			fov_y: 0.85,
			near: 0.1,
			far: 180.0,
		}
	}

	fn shadow_outdoor_ops(hdr_taa: bool) -> Vec<Op> {
		let mut ops = vec![
			Op::SetBackdrop(Backdrop::Color([0.35, 0.48, 0.65, 1.0])),
			Op::SetLight(Light {
				direction: [0.4, -0.85, -0.35],
				intensity: 2.5,
				ambient: 0.3,
				shadow: 0.0,
				..Light::default()
			}),
			Op::SetShadows(ShadowConfig {
				enabled: true,
				cascades: 4,
				resolution: 2048,
				max_distance: 80.0,
				..ShadowConfig::default()
			}),
		];

		if hdr_taa {
			let mut post = PostProcessConfig {
				hdr: true,
				tonemap: ToneMapper::AcesFitted,
				anti_aliasing: AntiAliasing::OverTime,
				..PostProcessConfig::default()
			};
			post.bloom.enabled = true;
			ops.push(Op::SetPostProcess(post));
		}

		ops
	}

	/// Builds a world with `static_count` props and `char_count` animated skinned characters.
	fn build_world(
		static_count: u32,
		char_count: u32,
		character: &Arc<Asset>,
		extra: Vec<Op>,
	) -> World {
		let mut assets = prop_assets();
		let char_asset_id = AssetId(assets.len() as u32);
		assets.push(Arc::clone(character));

		let mut world = World::with_limits(SceneLimits {
			nodes: 8192,
			assets: 64,
		});
		let mut ops = vec![
			camera_op(0.0, 26.0, 10.0),
			Op::Spawn {
				node: NodeId(0),
				asset: Some(AssetId(0)),
				parent: None,
			},
		];

		for (idx, _) in assets.iter().enumerate() {
			ops.push(Op::LoadAsset {
				asset: AssetId(idx as u32),
				path: format!("asset_{idx}.glb"),
			});
		}

		let side = (static_count as f32).sqrt().ceil().max(1.0) as u32;
		let half = (side as f32 - 1.0) * 0.5;

		for i in 0..static_count {
			let node = NodeId(1 + i);
			let gx = (i % side) as f32 - half;
			let gz = (i / side) as f32 - half;
			ops.push(Op::Spawn {
				node,
				asset: Some(AssetId(1 + (i % 4))),
				parent: None,
			});
			ops.push(Op::SetTransform {
				node,
				transform: Transform::from_translation(gx * 1.4, 0.6, gz * 1.4 - 4.0),
			});
		}

		let char_cols = (char_count as f32).sqrt().ceil().max(1.0) as u32;
		let char_half = (char_cols as f32 - 1.0) * 0.5;
		let char_base = 1 + static_count;

		for i in 0..char_count {
			let node = NodeId(char_base + i);
			let cx = (i % char_cols) as f32 - char_half;
			let cz = (i / char_cols) as f32 - char_half;
			ops.push(Op::Spawn {
				node,
				asset: Some(char_asset_id),
				parent: None,
			});
			ops.push(Op::SetTransform {
				node,
				transform: Transform::from_translation(cx * 1.8, 0.0, cz * 1.8 + 4.0),
			});
			ops.push(Op::Play {
				node,
				play: Play::new("sway").phase((i as f32) / (char_count.max(1) as f32)),
			});
		}

		ops.extend(extra);
		world.apply(ops);
		world.take_loads();

		for (idx, asset) in assets.into_iter().enumerate() {
			world.asset_loaded(AssetId(idx as u32), Ok(asset));
		}

		world.take_events();
		world.advance(0.0);
		world
	}

	fn fnv1a(bytes: &[u8]) -> u64 {
		bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
			(hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
		})
	}

	fn median_us(times: &mut [Duration]) -> f64 {
		times.sort_unstable();
		times[times.len() / 2].as_secs_f64() * 1_000_000.0
	}

	/// Measures steady-state CPU prep/encode time, heap allocations, draw stats,
	/// total CPU+GPU wall frame time, GPU timestamp passes, and rendered pixel hash.
	fn measure_case(gpu: &Gpu, label: &str, world: World, mut step: impl FnMut(&mut World, usize)) {
		let mut renderer = Renderer::with_world(gpu, world);
		let texture = renderer.offscreen(WIDTH, HEIGHT).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, WIDTH, HEIGHT);

		for frame in 0..WARMUP {
			step(renderer.world_mut(), frame);
			renderer.advance(1.0 / 60.0);
			renderer.render(&target).unwrap();
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		}

		// Measure CPU frame prep+encode (GPU idle at start of each sample) + allocations.
		let mut cpu_times = Vec::with_capacity(SAMPLES);
		let mut alloc_counts = Vec::with_capacity(SAMPLES);
		let mut alloc_bytes = Vec::with_capacity(SAMPLES);

		for sample in 0..SAMPLES {
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
			step(renderer.world_mut(), WARMUP + sample);
			let start = Instant::now();
			let (_, allocs, bytes) = counted::measure(|| {
				renderer.advance(1.0 / 60.0);
				renderer.render(&target).unwrap()
			});
			cpu_times.push(start.elapsed());
			alloc_counts.push(allocs);
			alloc_bytes.push(bytes);
		}

		// Measure full CPU+GPU wall frame time and GPU pass timings.
		let mut gpu_wall_times = Vec::with_capacity(SAMPLES);

		for sample in 0..SAMPLES {
			step(renderer.world_mut(), WARMUP + SAMPLES + sample);
			let start = Instant::now();
			renderer.advance(1.0 / 60.0);
			renderer.render(&target).unwrap();
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
			gpu_wall_times.push(start.elapsed());
		}

		renderer.set_gpu_profiling(true);
		step(renderer.world_mut(), WARMUP + SAMPLES * 2);
		renderer.advance(1.0 / 60.0);
		let stats = renderer.render(&target).unwrap();
		let pass_total_us: f64 = renderer
			.last_frame_profile()
			.gpu_timings
			.iter()
			.map(|timing| timing.duration_ms * 1_000.0)
			.sum();
		let pass_timings = renderer.last_frame_profile().gpu_timings.clone();
		renderer.set_gpu_profiling(false);

		let pixels = renderer.read_back(&texture).unwrap();

		// Measure sustained back-to-back GPU frame throughput (warm M4 clocks, no idle poll).
		const SUSTAINED: usize = 30;
		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		let sust_start = Instant::now();

		for sample in 0..SUSTAINED {
			step(renderer.world_mut(), WARMUP + SAMPLES * 2 + 1 + sample);
			renderer.advance(1.0 / 60.0);
			renderer.render(&target).unwrap();
		}

		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		let sust_us = sust_start.elapsed().as_secs_f64() * 1_000_000.0 / SUSTAINED as f64;

		alloc_counts.sort_unstable();
		alloc_bytes.sort_unstable();
		let cpu_med = median_us(&mut cpu_times);
		let wall_med = median_us(&mut gpu_wall_times);
		let alloc_med = alloc_counts[alloc_counts.len() / 2];
		let bytes_med = alloc_bytes[alloc_bytes.len() / 2];

		println!(
			"{label:<32} cpu={cpu_med:7.1}us  wall={wall_med:7.1}us  sust={sust_us:7.1}us  gpu={pass_total_us:7.1}us  allocs={alloc_med:4} ({bytes_med:7} B)  draws={:3} inst={:4} sh_draws={:3} sh_maps={} tri={:7} hash={:016x}",
			stats.draws,
			stats.instances,
			stats.shadow_draws,
			stats.shadow_maps,
			stats.triangles,
			fnv1a(&pixels),
		);

		if std::env::var_os("LEPTOSKIT_3D_PASSES").is_some() {
			for pass in &pass_timings {
				println!(
					"    {:<24} {:7.1} us",
					pass.name,
					pass.duration_ms * 1_000.0
				);
			}
		}
	}

	fn move_subset(world: &mut World, count: u32, frame: usize) {
		let offset = (frame as f32) * 0.03;
		world.apply((0..count).map(|i| Op::SetTransform {
			node: NodeId(1 + i),
			transform: Transform::from_translation(
				i as f32 * 1.4 - 4.0,
				0.6 + offset.sin() * 0.5,
				0.0,
			),
		}));
	}

	pub fn main() {
		let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) => {
				eprintln!("skipping: {error}");
				return;
			}
		};
		println!(
			"crowd bench {}x{} on {}",
			WIDTH,
			HEIGHT,
			gpu.adapter().get_info().name
		);
		let character = Arc::new(Asset::from_slice(&fixture::character(40)).unwrap());

		type Step = Box<dyn FnMut(&mut World, usize)>;
		let run = |name: &str, world: World, step: Step| {
			if filter
				.as_deref()
				.is_some_and(|wanted| !name.contains(wanted))
			{
				return;
			}

			measure_case(&gpu, name, world, step);
		};

		run(
			"static_500_still",
			build_world(500, 0, &character, shadow_outdoor_ops(true)),
			Box::new(|_, _| {}),
		);
		run(
			"static_500_5move",
			build_world(500, 0, &character, shadow_outdoor_ops(true)),
			Box::new(|world, frame| move_subset(world, 5, frame)),
		);
		run(
			"static_2000_still",
			build_world(2000, 0, &character, shadow_outdoor_ops(true)),
			Box::new(|_, _| {}),
		);
		run(
			"static_2000_10move",
			build_world(2000, 0, &character, shadow_outdoor_ops(true)),
			Box::new(|world, frame| move_subset(world, 10, frame)),
		);
		run(
			"static_2000_camera",
			build_world(2000, 0, &character, shadow_outdoor_ops(true)),
			Box::new(|world, frame| {
				world.apply([camera_op(frame as f32 * 0.015, 26.0, 10.0)]);
			}),
		);
		run(
			"mixed_2000_plus_20_chars",
			build_world(2000, 20, &character, shadow_outdoor_ops(true)),
			Box::new(|_, _| {}),
		);
		run(
			"chars_20_shadowed",
			build_world(0, 20, &character, shadow_outdoor_ops(true)),
			Box::new(|_, _| {}),
		);
		run(
			"chars_50_shadowed",
			build_world(0, 50, &character, shadow_outdoor_ops(true)),
			Box::new(|_, _| {}),
		);
		let mut inked_ops = shadow_outdoor_ops(false);
		inked_ops.push(Op::SetStyle(Style::hand_drawn()));
		run(
			"inked_500_plus_10_chars",
			build_world(500, 10, &character, inked_ops),
			Box::new(|_, _| {}),
		);
		run(
			"static_2000_soft_shadows",
			build_world(2000, 0, &character, vec![]),
			Box::new(|world, frame| move_subset(world, 5, frame)),
		);
	}
}
