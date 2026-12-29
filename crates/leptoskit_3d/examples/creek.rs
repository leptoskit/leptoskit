//! Offscreen creek. Run with an output directory and a Radiance sky.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
	native::run()
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "creek/capture.rs"]
mod capture;

#[cfg(not(target_arch = "wasm32"))]
mod native {
	use super::capture::{save_hdr, save_png, sky, video};
	use glam::{Vec2, Vec3};
	use leptoskit_3d::*;
	use std::io::Write;
	use std::path::Path;

	use std::sync::Arc;
	use water::Disturbance;
	use water::{Quality, Water};

	type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

	const FPS: u32 = 30;
	const STEP: f32 = 1. / FPS as f32;
	const MOORING: Vec3 = Vec3::new(0.52, 0., 0.05);
	const HEADING: f32 = -0.31;
	const LENGTH: f32 = 4.3;
	const BEAM: f32 = 0.92;
	const BILGE_RADIUS: f32 = 0.39;
	const SCALED: (u32, u32) = (1707, 960);
	const FULL_HD: (u32, u32) = (1920, 1080);
	const ACTOR: usize = 7;
	const FULL: (u32, u32) = (2560, 1440);
	const PHONE: (u32, u32) = (1280, 720);
	const STONE: Vec2 = Vec2::new(0.1, 2.6);
	const IMPACT: u32 = 45;
	const WADING_SPEED: f32 = 0.86;
	const RAIN: std::ops::Range<u32> = 460..555;
	const PADDLE: std::ops::Range<u32> = 321..380;

	fn keel(t: f32) -> f32 {
		const FREEBOARD: f32 = 0.21;
		const RISE: f32 = 0.23;
		FREEBOARD + RISE * t.powi(4)
	}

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
		const SHORE_Z: f32 = 3.65;
		const SLOPE: f32 = 0.14;
		const BANK_ANGLE: f32 = 0.38;
		let shore = z - SHORE_Z - x * BANK_ANGLE
			+ 0.18 * (2.3 * x + z).sin()
			+ 0.06 * (5. * x - z * 3.).cos();
		(shore * SLOPE + 0.006 * (26. * x + z * 11.).sin()).max(-2.)
	}

	fn mesh(
		cols: u32,
		rows: u32,
		point: impl Fn(f32, f32) -> Vec3,
		mat: ProceduralMaterial,
	) -> Asset {
		const EPSILON: f32 = 0.0001;
		let mut pos = Vec::new();
		let mut texcoords = Vec::new();
		let mut normals = Vec::new();
		let mut indices = Vec::new();

		for j in 0..=rows {
			for i in 0..=cols {
				let across = i as f32 / cols as f32;
				let along = j as f32 / rows as f32;
				let sample = point(across, along);
				pos.push(sample);
				texcoords.push(Vec2::new(across, along));
				normals.push(
					(point(across, along + EPSILON) - sample)
						.cross(point(across + EPSILON, along) - sample)
						.normalize_or_zero(),
				);
			}
		}

		for j in 0..rows {
			for i in 0..cols {
				let k = j * (cols + 1) + i;
				let next = k + cols + 1;
				indices.extend([k, next, k + 1, k + 1, next, next + 1]);
			}
		}

		Asset::from_mesh_data("surface", &pos, &normals, &texcoords, &indices, mat)
	}

	const POSTS: [(f32, f32); 4] = [(-2.2, 2.35), (-2.48, 1.22), (-2.68, -0.65), (3.25, -1.4)];
	fn creek(r: &mut Renderer) {
		const GROUND_SIZE: Vec2 = Vec2::new(17., 15.);
		const BACK: f32 = -8.;
		let ground = mesh(
			180,
			150,
			|u, v| {
				let x = (u - 0.5) * GROUND_SIZE.x;
				let z = v * GROUND_SIZE.y + BACK;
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
					LENGTH * 0.5 * t,
					keel(t) - BILGE_RADIUS * a.cos(),
					BEAM * 0.5 * (1. - t * t) * a.sin(),
				)
			},
			material([0.165, 0.063, 0.024]),
		);
		spawn(
			r,
			6,
			hull,
			Transform::from_translation(MOORING.x, MOORING.y, MOORING.z).with_yaw(HEADING),
		);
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

	// Keep playback tied to frame numbers so that all presets draw the same contacts.
	fn play(
		renderer: &mut Renderer,
		water: &mut Water,
		frame: u32,
		actor: bool,
		wet: &mut water::WetSurface,
	) {
		let seconds = frame as f32 * STEP;
		let stone = (seconds - IMPACT as f32 * STEP).min(0.);
		renderer.world_mut().apply([
			Op::SetVisible {
				node: NodeId(7),
				visible: frame < IMPACT,
			},
			Op::SetTransform {
				node: NodeId(7),
				transform: Transform::from_translation(
					STONE.x + stone * 2.3,
					-stone * (3.95 + 4.905 * stone),
					STONE.y - stone * 2.2,
				),
			},
		]);

		if frame == IMPACT || frame == 420 {
			water.disturb(&[Disturbance {
				position: STONE,
				radius: 0.079,
				speed: -1.9,
				velocity: Vec2::new(0.5, -0.3),
			}]);
		}

		const CENTRE_TIME: f32 = 6.7;
		const CROSSING_START: f32 = 1.95;
		const CROSSING_SLOPE: f32 = 0.18;
		let x = (seconds - CENTRE_TIME) * WADING_SPEED;
		let z = CROSSING_START + CROSSING_SLOPE * x;

		if actor {
			wet.update(water, Vec3::new(x, bed(x, z), z), 0.39, STEP);
			renderer.world_mut().apply([Op::SetTransform {
				node: NodeId(8),
				transform: Transform::from_translation(x, bed(x, z), z).with_yaw(1.39),
			}]);
		}

		if (85..330).contains(&frame) {
			let (radius, speed) = if frame.is_multiple_of(FPS / 2) {
				(0.106, -1.25 * WADING_SPEED)
			} else {
				(0.071, -0.094)
			};
			let side = if frame % FPS < FPS / 2 { 1. } else { -1. };
			water.disturb(&[Disturbance {
				position: Vec2::new(x + 0.08, z + 0.09 * side),
				radius,
				speed,
				velocity: Vec2::new(WADING_SPEED, 0.15),
			}]);
		}

		if frame >= PADDLE.start {
			paddle(water, (frame - PADDLE.start) as f32 * STEP);
		}

		if RAIN.contains(&frame) {
			let n = ((frame - RAIN.start) / 6 + 1).min(12);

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

	// The blade loads up, pulls back, then rolls out of the water. Its
	// tips shed a counter-rotating pair which the current carries away.
	fn paddle(water: &mut Water, elapsed: f32) {
		const PULL: f32 = 1.35;
		const EXIT: Vec2 = Vec2::new(-0.42, 1.21);
		if elapsed < PULL {
			let phase = elapsed / PULL;
			let load = (std::f32::consts::PI * phase).sin();
			water.disturb(&[Disturbance {
				position: EXIT + Vec2::new(PULL - elapsed, -0.18 * load),
				radius: 0.093,
				speed: 0.33 * load,
				velocity: Vec2::new(-1.45 * load, 0.35 * phase),
			}]);
			return;
		}
		if elapsed < PULL + STEP {
			water.stroke(EXIT, 0.16, Vec2::new(-1.4, 0.15));
		}
	}

	fn move_hull(
		r: &mut Renderer,
		water: &mut Water,
		boat: &mut water::Floater,
		i: u32,
	) -> Result<()> {
		let t = i as f32 * STEP;
		let yaw = HEADING + 0.13 * (t * 0.79).sin();
		const MOORING_FORCE: f32 = 0.044;
		const PADDLE_IMPULSE: f32 = 0.082;
		const PROBES: Vec2 = Vec2::new(1.56, 0.32);
		let forward = Vec2::from_angle(-yaw);
		// A paddle stroke sends the canoe downstream after the crossing.
		if i < PADDLE.start {
			boat.velocity += (MOORING - boat.position) * MOORING_FORCE;
		} else if PADDLE.contains(&i) {
			boat.velocity += Vec3::new(forward.x, 0., forward.y) * PADDLE_IMPULSE;
		}

		let rotation = boat.advance(water, PROBES, yaw, STEP);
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
			let depth = keel(t) / BILGE_RADIUS;
			let beam = BEAM * 0.5 * (1. - t * t) * (1. - depth * depth).max(0.).sqrt();
			let point = boat.position + rotation * Vec3::new(2.1 * t, 0., side * beam);
			Vec2::new(point.x, point.z)
		});
		water.set_hulls(&[water::Hull::new(&outline)?])?;
		let velocity = Vec2::new(boat.velocity.x, boat.velocity.z);
		let relative = velocity - water.sample(outline[8]).flow;
		let along = relative.dot(forward).clamp(0., 2.);

		const WAKE_THRESHOLD: f32 = 0.08;
		const BOW_LIFT: f32 = 0.25;
		const SHOULDER_DRAW: f32 = 0.12;
		const STERN_DRAW: f32 = 0.14;

		if along > WAKE_THRESHOLD {
			// The bow compresses water and the two shoulders pull it down.
			// The pitch and yaw change which side displaces more water.
			let tilt = forward.perp().dot(Vec2::new(boat.up.x, boat.up.z));
			let leeway = relative.dot(forward.perp());
			let bias = (leeway * 1.8 + 14. * tilt + 0.15 * (t * 5.2).sin()).clamp(-0.55, 0.55);
			let pitch = forward.dot(Vec2::new(boat.up.x, boat.up.z));
			let load = (1. + 18. * pitch + 0.15 * (t * 7.4).cos()).clamp(0.6, 1.4);
			let bow = outline[8] + forward * 0.06 + forward.perp() * bias * 0.16;
			let offset = forward.perp() * BEAM * 0.54;
			let shoulder = bow - forward * 1.25;
			let pressure = Disturbance {
				position: bow,
				radius: 0.17,
				speed: along * BOW_LIFT * load,
				velocity: relative,
			};
			let trough = Disturbance {
				position: shoulder - offset,
				speed: -along * SHOULDER_DRAW * (1. - bias),
				..pressure
			};

			// As the stern leaves a cell, water closes in behind the hull.
			// Apply the drawdown over a fraction of the beam independently
			// of the simulation grid and the number of cells it uncovered.
			let stern = Disturbance {
				position: outline[0] - forward * 0.14 - forward.perp() * bias * 0.23,
				radius: BEAM * 0.27,
				speed: -along * STERN_DRAW * (2. - load),
				..pressure
			};
			water.disturb(&[
				pressure,
				stern,
				trough,
				Disturbance {
					position: shoulder + offset,
					speed: -along * SHOULDER_DRAW * (1. + bias),
					..trough
				},
			]);
		}

		Ok(())
	}

	fn populate(
		r: &mut Renderer,
		gpu: &Gpu,
		args: &[String],
		quality: Quality,
		variant: &str,
	) -> Result<Water> {
		creek(r);
		spawn(
			r,
			7,
			Asset::sphere(0.048, 16, 12, material([0.071, 0.055, 0.03])),
			Transform::IDENTITY,
		);

		if let Some(walker) = args.get(ACTOR) {
			spawn(
				r,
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

		let sky = sky(gpu, &args[2])?;
		const PATCH_METRES: f32 = 12.;
		const POST_RADIUS: f32 = 0.075;
		const HIGH_TIDE: f32 = 0.135;
		let mut water = Water::new(&sky)
			.quality(quality)
			.reflection(if variant.ends_with("ssr") {
				water::Reflection::ScreenSpace
			} else {
				water::Reflection::Planar
			})
			.interactions(Vec2::ZERO, PATCH_METRES, |q| bed(q.x, q.y));
		water.set_posts(&POSTS.map(|(x, z)| (Vec2::new(x, z), POST_RADIUS)))?;
		water.set_level(HIGH_TIDE);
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
		Ok(water)
	}

	// The realtime profiler can return the same completed frame repeatedly.
	fn record_timings(renderer: &Renderer, last: &mut u64, live: bool) {
		let frame = if live {
			let Some(measured) = renderer.gpu_time() else {
				return;
			};

			if measured.frame <= *last {
				return;
			}

			println!(
				"{},gpu_frame,{:.6}",
				measured.frame - 1,
				measured.duration.as_secs_f64() * 1000.
			);
			measured.frame
		} else {
			renderer.frames()
		};

		assert!(frame > *last);
		*last = frame;

		for timing in &renderer.last_frame_profile().gpu_timings {
			println!("{},{},{:.6}", frame - 1, timing.name, timing.duration_ms);
		}
	}

	fn framing(mode: &str, w: u32, h: u32) -> ViewParams {
		let mut view = camera(w, h);
		const HIGH: Vec3 = Vec3::new(0.1, 3.2, 2.1);
		const CENTRE: Vec3 = Vec3::new(0.65, 0., 0.1);

		if mode == "overhead" {
			view.view = glam::camera::rh::view::look_at_mat4(HIGH, CENTRE, Vec3::Y);
		}

		view
	}

	/// Draw all variants with the same camera path and fixed time step.
	pub fn run() -> Result<()> {
		let args: Vec<_> = std::env::args().collect();

		if args.len() < 4 {
			return Err("creek OUTPUT_DIR SKY.hdr|grey NAME [video|hdr|overhead|bench|live|still] [full|scaled|hd|mobile|plain][-ssr|-dry] [frames] [walker.glb]".into());
		}

		let out = Path::new(&args[1]);
		std::fs::create_dir_all(out)?;
		let mode = args.get(4).map_or("still", String::as_str);
		let variant = args.get(5).map_or("full", String::as_str);

		let quality = match variant {
			"mobile" | "mobile-ssr" | "mobile-dry" => Quality::Mobile,
			"plain" => Quality::Plain,
			_ => Quality::Full,
		};

		let frames = args.get(6).map_or(Ok(51), |s| s.parse::<u32>())?;

		let gpu = Gpu::headless()?;
		let mut r = Renderer::new(&gpu);
		eprintln!("{:?}", gpu.capabilities());
		let mut water = populate(&mut r, &gpu, &args, quality, variant)?;

		let live = mode == "live";
		let benchmark = live || mode == "bench";

		let (w, h) = match (benchmark || mode == "still", variant.split('-').next()) {
			(true, Some("scaled")) => SCALED,
			(true, Some("hd")) => FULL_HD,

			(true, _) if quality == Quality::Full => FULL,
			_ => PHONE,
		};

		let mut movie = if mode == "video" {
			Some(video(out, w, h)?)
		} else {
			None
		};

		let texture = r.offscreen(w, h)?;
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let mut target = RenderTarget::new(&view, texture.format(), w, h);
		let views = [framing(mode, w, h)];

		target.views = &views;

		if live {
			if !r.set_gpu_timing(true) {
				return Err("GPU timing unavailable".into());
			}
		} else {
			r.set_gpu_profiling(benchmark);
		}

		let mut last = 0;
		let mut boat = water::Floater::new(MOORING);
		let mut wet = water::WetSurface::default();

		for i in 0..frames {
			// Headless submission has no swapchain to limit frames in flight.
			// Keep the GPU busy, but leave room in the timestamp readback ring.
			if live && i.is_multiple_of(2) {
				gpu.device().poll(wgpu::PollType::wait_indefinitely())?;
			}

			move_hull(&mut r, &mut water, &mut boat, i)?;
			play(&mut r, &mut water, i, args.get(ACTOR).is_some(), &mut wet);
			r.advance(STEP);
			water.advance(STEP);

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

			if benchmark {
				record_timings(&r, &mut last, live);
			}
		}

		if let Some(mut writer) = movie {
			drop(writer.stdin.take());

			if !writer.wait()?.success() {
				return Err("ffmpeg failed".into());
			}

			return Ok(());
		}

		if benchmark {
			return Ok(());
		}

		if mode == "hdr" {
			save_hdr(
				&gpu,
				water.hdr_scene().ok_or("HDR unavailable")?,
				&out.join(format!("{}.hdr", args[3])),
			)?;
		}

		save_png(
			&out.join(format!("{}.png", args[3])),
			&r.read_back(&texture)?,
			w,
			h,
		)
	}
}
