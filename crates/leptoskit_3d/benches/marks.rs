//! GPU benchmark for surface marks (0 / 32 / 128 marks at 1280x720 and 1707x960)
//! on the host GPU, with CPU time and heap allocations per frame.
//!
//! Three GPU numbers, because a tile-based GPU overlaps passes:
//!
//! - `sust`: wall time of back-to-back frames divided by their count, the median
//!   of several runs. Its difference from 0 marks is what marks cost a frame.
//! - `gpu`: first pass start to last pass end of one frame, from timestamps.
//! - `pass`: begin to end of the marks pass alone, from timestamps. It starts
//!   with the pass's vertex work, which runs beside the scene's fragment work,
//!   so it includes the wait for the scene and reads high.
//!
//! ```sh
//! mbx bench --locked -p leptoskit_3d --bench marks
//! ```

fn main() {
	#[cfg(not(target_arch = "wasm32"))]
	native::main();
}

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
	use std::time::Instant;

	use leptoskit_3d::glam::Vec3;
	use leptoskit_3d::wgpu;
	use leptoskit_3d::*;

	use super::counted;

	const WARMUP_FRAMES: usize = 12;
	const CLOCK_WARM_FRAMES: usize = 40;
	const SAMPLE_COUNT: usize = 40;
	const SUSTAINED_FRAMES: usize = 80;
	const SUSTAINED_RUNS: usize = 9;
	/// Frames sent to the GPU together while timestamps are collected: enough to
	/// keep it busy, few enough that each can be measured.
	const TIMED_BATCH: usize = 3;
	/// Batches to wait for [`SAMPLE_COUNT`] timestamps before giving up.
	const MAX_TIMED_BATCHES: usize = 400;
	const FRAME_DT: f32 = 1.0 / 60.0;
	const FLOOR_SPAN_M: f32 = 32.0;
	const FLOOR_SUBDIVS: u32 = 8;
	const WALL_SIZE_M: [f32; 3] = [18.0, 4.5, 0.4];
	const CAMERA_FOV_Y: f32 = 0.75;
	const CAMERA_NEAR: f32 = 0.1;
	const CAMERA_FAR: f32 = 120.0;
	const MARK_COUNTS: [usize; 3] = [0, MAX_SURFACE_MARKS_MOBILE, MAX_SURFACE_MARKS_DESKTOP];
	const RESOLUTIONS: [(u32, u32); 2] = [(1280, 720), (1707, 960)];

	struct CaseMetrics {
		active: u32,
		gpu_frame_ms: f64,
		pass_ms: f64,
		sust_ms: f64,
		cpu_us: f64,
		allocs: usize,
		alloc_bytes: usize,
	}

	/// Marks along a row of the wall or the floor.
	const COLUMNS: usize = 12;
	/// From the middle of a row to its first mark, in marks.
	const MIDDLE_COLUMN: f32 = 5.5;
	/// From the middle of the floor to its first row, in rows.
	const MIDDLE_ROW: f32 = 4.0;
	/// One mark in this many is on the wall.
	const WALL_SHARE: usize = 3;
	const WALL_STEP_M: [f32; 2] = [1.25, 0.95];
	const WALL_FIRST_ROW_M: f32 = -1.1;
	const FLOOR_STEP_M: [f32; 2] = [1.15, 1.05];
	const WALL_MARK_M: Vec3 = Vec3::new(0.45, 0.45, 0.16);
	const FLOOR_MARK_M: Vec3 = Vec3::new(0.38, 0.38, 0.14);

	fn grid(index: usize) -> (f32, f32) {
		let column = (index % COLUMNS) as f32 - MIDDLE_COLUMN;
		let row = (index / COLUMNS) as f32;

		(column, row)
	}

	/// Every kind of mark, in rows across the wall and the floor.
	fn make_bench_mark(index: usize) -> SurfaceMark {
		let (anchor, extents) = if index.is_multiple_of(WALL_SHARE) {
			let (column, row) = grid(index / WALL_SHARE);
			let position = Vec3::new(
				column * WALL_STEP_M[0],
				WALL_FIRST_ROW_M + row * WALL_STEP_M[1],
				WALL_SIZE_M[2] / 2.0,
			);

			(
				MarkAnchor::model(NodeId(1), position, Vec3::Z, Vec3::X),
				WALL_MARK_M,
			)
		} else {
			let (column, row) = grid(index);
			let position = Vec3::new(
				column * FLOOR_STEP_M[0],
				0.0,
				(row - MIDDLE_ROW) * FLOOR_STEP_M[1] + 1.0,
			);

			(MarkAnchor::world(position, Vec3::Y, Vec3::X), FLOOR_MARK_M)
		};

		let seed = index as u32;
		let kind = match index % 4 {
			0 => MarkKind::wet_print(0.9),
			1 => MarkKind::crack(0.85, seed + 1, 0.9),
			2 => MarkKind::bare_lattice(0.8, seed + 17),
			_ => MarkKind::tint([0.16, 0.12, 0.09], 0.8),
		};

		SurfaceMark::new(anchor, kind, extents).with_seed(seed)
	}

	fn build_scene(width: u32, height: u32, mark_count: usize, hdr_taa: bool) -> World {
		let mut world = World::new();
		let floor = Arc::new(Asset::plane(
			FLOOR_SPAN_M,
			FLOOR_SPAN_M,
			FLOOR_SUBDIVS,
			ProceduralMaterial::new()
				.base_color([0.42, 0.39, 0.33, 1.0])
				.roughness(0.88),
		));
		let wall = Arc::new(Asset::box_mesh(
			WALL_SIZE_M,
			ProceduralMaterial::new()
				.base_color([0.70, 0.66, 0.60, 1.0])
				.roughness(0.90),
		));

		let eye = Vec3::new(0.0, 5.2, 13.5);
		let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::new(0.0, 0.8, 0.0), Vec3::Y);
		let proj = glam::camera::rh::proj::directx::perspective(
			CAMERA_FOV_Y,
			width as f32 / height as f32,
			CAMERA_NEAR,
			CAMERA_FAR,
		);

		let mut ops = vec![
			Op::LoadAsset {
				asset: AssetId(0),
				path: "floor.glb".into(),
			},
			Op::LoadAsset {
				asset: AssetId(1),
				path: "wall.glb".into(),
			},
			Op::Spawn {
				node: NodeId(0),
				asset: Some(AssetId(0)),
				parent: None,
			},
			Op::Spawn {
				node: NodeId(1),
				asset: Some(AssetId(1)),
				parent: None,
			},
			Op::SetTransform {
				node: NodeId(1),
				transform: Transform::from_translation(0.0, 2.25, -5.5),
			},
			Op::SetCameraMatrices {
				view: view.to_cols_array(),
				projection: proj.to_cols_array(),
			},
			Op::SetBackdrop(Backdrop::Color([0.30, 0.42, 0.58, 1.0])),
			Op::SetLight(Light {
				direction: [0.45, -0.55, -0.70],
				intensity: 2.6,
				ambient: 0.28,
				shadow: 0.0,
				..Light::default()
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

		world.apply(ops);
		world.take_loads();
		world.asset_loaded(AssetId(0), Ok(floor));
		world.asset_loaded(AssetId(1), Ok(wall));
		world.take_events();

		let marks: Vec<SurfaceMark> = (0..mark_count).map(make_bench_mark).collect();
		let budget = if mark_count <= MAX_SURFACE_MARKS_MOBILE {
			SurfaceMarkBudget::mobile()
		} else {
			SurfaceMarkBudget::desktop()
		};

		world.set_surface_mark_budget(budget);
		world.set_surface_marks(&marks);
		world.advance(0.0);

		world
	}

	fn median(values: &mut [f64]) -> f64 {
		if values.is_empty() {
			return 0.0;
		}

		values.sort_by(f64::total_cmp);
		values[values.len() / 2]
	}

	fn measure_cpu_and_allocs(
		gpu: &Gpu,
		renderer: &mut Renderer,
		target: &RenderTarget<'_>,
	) -> (f64, usize, usize) {
		let mut cpu_us = Vec::with_capacity(SAMPLE_COUNT);
		let mut allocs_list = Vec::with_capacity(SAMPLE_COUNT);
		let mut bytes_list = Vec::with_capacity(SAMPLE_COUNT);

		for _ in 0..SAMPLE_COUNT {
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
			let start = Instant::now();
			let (_, allocs, bytes) = counted::measure(|| {
				renderer.advance(FRAME_DT);
				renderer.render(target).unwrap()
			});
			cpu_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
			allocs_list.push(allocs as f64);
			bytes_list.push(bytes as f64);
		}

		(
			median(&mut cpu_us),
			median(&mut allocs_list) as usize,
			median(&mut bytes_list) as usize,
		)
	}

	fn draw_frames(renderer: &mut Renderer, target: &RenderTarget<'_>, count: usize) {
		for _ in 0..count {
			renderer.advance(FRAME_DT);
			renderer.render(target).unwrap();
		}
	}

	/// Median GPU time of a whole frame and of its marks pass, in milliseconds,
	/// while frames keep the GPU at its full clock.
	fn measure_timestamps(
		gpu: &Gpu,
		renderer: &mut Renderer,
		target: &RenderTarget<'_>,
	) -> (f64, f64) {
		draw_frames(renderer, target, CLOCK_WARM_FRAMES);

		if !renderer.set_gpu_timing(true) {
			return (f64::NAN, f64::NAN);
		}

		let mut frame_ms = Vec::with_capacity(SAMPLE_COUNT);
		let mut pass_ms = Vec::with_capacity(SAMPLE_COUNT);
		let mut last_frame = 0_u64;

		for _ in 0..MAX_TIMED_BATCHES {
			if frame_ms.len() == SAMPLE_COUNT {
				break;
			}

			draw_frames(renderer, target, TIMED_BATCH);
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

			if let Some(time) = renderer.gpu_time()
				&& time.frame != last_frame
			{
				last_frame = time.frame;
				frame_ms.push(time.duration.as_secs_f64() * 1_000.0);
				pass_ms.extend(
					renderer
						.last_frame_profile()
						.gpu_timings
						.iter()
						.filter(|timing| timing.name == "surface_marks")
						.map(|timing| timing.duration_ms),
				);
			}
		}

		renderer.set_gpu_timing(false);
		assert_eq!(frame_ms.len(), SAMPLE_COUNT, "too few timestamps came back");

		(median(&mut frame_ms), median(&mut pass_ms))
	}

	/// Median milliseconds a frame takes when frames follow without a pause.
	fn measure_sustained(gpu: &Gpu, renderer: &mut Renderer, target: &RenderTarget<'_>) -> f64 {
		let mut runs = Vec::with_capacity(SUSTAINED_RUNS);

		for _ in 0..SUSTAINED_RUNS {
			draw_frames(renderer, target, CLOCK_WARM_FRAMES);
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
			let start = Instant::now();
			draw_frames(renderer, target, SUSTAINED_FRAMES);
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
			runs.push(start.elapsed().as_secs_f64() * 1_000.0 / SUSTAINED_FRAMES as f64);
		}

		median(&mut runs)
	}

	fn bench_case(
		gpu: &Gpu,
		width: u32,
		height: u32,
		mark_count: usize,
		hdr_taa: bool,
	) -> CaseMetrics {
		let world = build_scene(width, height, mark_count, hdr_taa);
		let mut renderer = Renderer::with_world(gpu, world);
		let texture = renderer.offscreen(width, height).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, width, height);

		for _ in 0..WARMUP_FRAMES {
			renderer.advance(FRAME_DT);
			renderer.render(&target).unwrap();
			let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		}

		let (cpu_us, allocs, alloc_bytes) = measure_cpu_and_allocs(gpu, &mut renderer, &target);
		let (gpu_frame_ms, pass_ms) = measure_timestamps(gpu, &mut renderer, &target);
		let sust_ms = measure_sustained(gpu, &mut renderer, &target);

		CaseMetrics {
			active: renderer.active_surface_marks(),
			gpu_frame_ms,
			pass_ms,
			sust_ms,
			cpu_us,
			allocs,
			alloc_bytes,
		}
	}

	fn run_mode(gpu: &Gpu, width: u32, height: u32, hdr_taa: bool) {
		let mode = if hdr_taa {
			"hdr+taa(1x)"
		} else {
			"sdr(msaa4x)"
		};
		let baseline = bench_case(gpu, width, height, 0, hdr_taa);
		print_row(width, height, mode, 0, &baseline, &baseline);

		for count in &MARK_COUNTS[1..] {
			let metrics = bench_case(gpu, width, height, *count, hdr_taa);
			print_row(width, height, mode, *count, &metrics, &baseline);
		}
	}

	fn print_row(
		width: u32,
		height: u32,
		mode: &str,
		count: usize,
		metrics: &CaseMetrics,
		baseline: &CaseMetrics,
	) {
		let gpu_delta = metrics.gpu_frame_ms - baseline.gpu_frame_ms;
		let sust_delta = metrics.sust_ms - baseline.sust_ms;
		println!(
			"{width}x{height} {mode:<11} marks={count:3} (active={:3})  sust={:.4} ms (delta={:+.4})  gpu={:.4} ms (delta={:+.4})  pass={:.4} ms  cpu={:6.1} us  allocs={:3} ({:6} B)",
			metrics.active,
			metrics.sust_ms,
			sust_delta,
			metrics.gpu_frame_ms,
			gpu_delta,
			metrics.pass_ms,
			metrics.cpu_us,
			metrics.allocs,
			metrics.alloc_bytes,
		);
	}

	pub fn main() {
		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) => {
				eprintln!("skipping: {error}");
				return;
			}
		};

		println!("surface marks bench on {}", gpu.adapter().get_info().name);

		for (width, height) in RESOLUTIONS {
			run_mode(&gpu, width, height, true);
			run_mode(&gpu, width, height, false);
		}
	}
}
