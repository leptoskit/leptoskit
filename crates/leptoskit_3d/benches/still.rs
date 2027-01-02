//! How long a finished picture takes: `render_to_rgba`, from the first of its
//! frames to its pixels in memory. With `AntiAliasing::OverTime` that is 65
//! frames of a scene in which nothing moves.
//!
//! Every scene is measured twice. `same` draws one picture again and again, as
//! a screenshot tool does. `turned` turns the camera between two pictures, as a
//! turntable does, so nothing can be kept from one picture to the next.
//!
//! It prints the median of each, and a hash of the pixels, so that two versions
//! of the renderer can be compared on the same GPU: a faster one has to draw the
//! very same picture.
//!
//! ```sh
//! cargo bench -p leptoskit_3d --bench still -- [scene] [samples]
//! LEPTOSKIT_3D_PICTURES=folder cargo bench -p leptoskit_3d --bench still
//! LEPTOSKIT_3D_PASSES=1 cargo bench -p leptoskit_3d --bench still
//! LEPTOSKIT_3D_SIZE=160x90 cargo bench -p leptoskit_3d --bench still
//! LEPTOSKIT_3D_LIVE=1 cargo bench -p leptoskit_3d --bench still
//! ```
//!
//! With `LEPTOSKIT_3D_PICTURES` set it also writes each picture's pixels to that
//! folder, and with `LEPTOSKIT_3D_PASSES` it says what each pass of a picture's
//! last frame took the GPU. `LEPTOSKIT_3D_SIZE` is how large the pictures are, 640 by 360
//! otherwise. With `LEPTOSKIT_3D_LIVE` it draws frames as a game does, one after
//! another, and not pictures: first with nothing moving, then with one thing, then
//! with the camera. Without a GPU adapter there is nothing to measure.

fn main() {
	#[cfg(not(target_arch = "wasm32"))]
	native::main();
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/support/fixture.rs"]
mod fixture;

/// The browser cannot wait for its GPU.
#[cfg(not(target_arch = "wasm32"))]
mod native {
	use std::sync::Arc;
	use std::time::Duration;
	use std::time::Instant;

	use leptoskit_3d::*;

	use super::fixture;

	/// How large a picture is, unless the environment says otherwise.
	const SIZE: [u32; 2] = [640, 360];
	const SAMPLES: usize = 5;

	struct Scene {
		name: &'static str,
		build: fn() -> World,
	}

	const SCENES: [Scene; 9] = [
		Scene {
			name: "studio",
			build: studio,
		},
		Scene {
			name: "forest",
			build: forest,
		},
		Scene {
			name: "characters",
			build: characters,
		},
		Scene {
			name: "hair",
			build: hair,
		},
		Scene {
			name: "stage",
			build: stage,
		},
		Scene {
			name: "outdoors",
			build: outdoors,
		},
		Scene {
			name: "metered",
			build: metered,
		},
		Scene {
			name: "plain",
			build: plain,
		},
		Scene {
			name: "one_frame",
			build: one_frame,
		},
	];

	/// The camera of a picture, `turn` radians around the middle of the scene.
	fn camera(turn: f32) -> Op {
		let (sin, cos) = turn.sin_cos();
		let (half_sin, half_cos) = (turn * 0.5).sin_cos();
		// Looking down by 0.35 radians, and then turned about the y axis.
		let (tilt_sin, tilt_cos) = (-0.175_f32).sin_cos();
		Op::SetCamera {
			transform: Transform {
				translation: [sin * 9.0, 4.2, cos * 9.0],
				rotation: [
					half_cos * tilt_sin,
					half_sin * tilt_cos,
					-half_sin * tilt_sin,
					half_cos * tilt_cos,
				],
				scale: [1.0; 3],
			},
			fov_y: 0.8,
			near: 0.1,
			far: 100.0,
		}
	}

	/// A world with `assets`, and a node for each of `places`: which asset, and
	/// where.
	fn world(assets: Vec<Asset>, places: &[(u32, [f32; 3])], more: Vec<Op>) -> World {
		let mut world = World::new();
		let mut ops = vec![
			camera(0.0),
			Op::SetBackdrop(Backdrop::Color([0.3, 0.35, 0.4, 1.0])),
		];

		for asset in 0..assets.len() as u32 {
			ops.push(Op::LoadAsset {
				asset: AssetId(asset),
				path: format!("{asset}.glb"),
			});
		}

		for (node, (asset, [x, y, z])) in (0..).zip(places) {
			ops.push(Op::Spawn {
				node: NodeId(node),
				asset: Some(AssetId(*asset)),
				parent: None,
			});
			ops.push(Op::SetTransform {
				node: NodeId(node),
				transform: Transform::from_translation(*x, *y, *z),
			});
		}

		ops.extend(more);
		world.apply(ops);
		world.take_loads();

		for (asset, loaded) in (0..).zip(assets) {
			world.asset_loaded(AssetId(asset), Ok(Arc::new(loaded)));
		}

		world.take_events();
		world.advance(0.0);
		world
	}

	/// A grid of `across` by `across` places, `apart` metres apart.
	fn grid(across: u32, apart: f32, height: f32) -> impl Iterator<Item = [f32; 3]> {
		let middle = (across - 1) as f32 * 0.5;
		(0..across * across).map(move |index| {
			let (column, row) = (index % across, index / across);
			let [x, z] = [column, row].map(|step| (step as f32 - middle) * apart);
			[x, height, z]
		})
	}

	fn floor() -> Asset {
		let material = ProceduralMaterial::new().base_color([0.5, 0.48, 0.45, 1.0]);
		Asset::plane(30.0, 30.0, 8, material.roughness(0.9))
	}

	fn props() -> Vec<Asset> {
		let [red, blue, gold] = [[0.7, 0.1, 0.1], [0.1, 0.2, 0.7], [0.9, 0.7, 0.2]]
			.map(|[r, g, b]| ProceduralMaterial::new().base_color([r, g, b, 1.0]));
		vec![
			floor(),
			Asset::sphere(0.5, 96, 48, red.roughness(0.3)),
			Asset::torus(0.4, 0.15, 96, 48, gold.metallic(1.0).roughness(0.25)),
			Asset::box_mesh([0.7, 1.4, 0.7], blue.emissive([0.2, 0.5, 1.0], 2.5)),
		]
	}

	fn shadows(resolution: u32) -> Op {
		Op::SetShadows(ShadowConfig {
			enabled: true,
			cascades: 4,
			resolution,
			max_distance: 40.0,
			..ShadowConfig::default()
		})
	}

	fn over_time(more: impl FnOnce(&mut PostProcessConfig)) -> Op {
		let mut config = PostProcessConfig {
			hdr: true,
			tonemap: ToneMapper::AcesFitted,
			anti_aliasing: AntiAliasing::OverTime,
			..PostProcessConfig::default()
		};
		more(&mut config);
		Op::SetPostProcess(config)
	}

	fn bloom(config: &mut PostProcessConfig) {
		config.bloom.enabled = true;
	}

	/// The floor, and things of every kind all over it.
	fn scattered(across: u32, apart: f32) -> Vec<(u32, [f32; 3])> {
		let things = (0..)
			.zip(grid(across, apart, 0.7))
			.map(|(index, place): (u32, _)| (1 + index % 3, place));
		std::iter::once((0, [0.0; 3])).chain(things).collect()
	}

	/// Twenty-five things, with fine shadow maps and bloom.
	fn studio() -> World {
		let more = vec![shadows(2048), over_time(bloom)];
		world(props(), &scattered(5, 1.8), more)
	}

	/// Four hundred things, so there is much for the shadow maps to draw.
	fn forest() -> World {
		let more = vec![shadows(2048), over_time(bloom)];
		world(props(), &scattered(20, 1.3), more)
	}

	/// Six skinned characters, in a pose that holds still.
	fn characters() -> World {
		let character = Asset::from_slice(&fixture::character(40)).unwrap();
		let mut places = vec![(0, [0.0; 3])];
		places.extend((0..6).map(|index| {
			let [column, row] = [index % 3, index / 3].map(|step| step as f32);
			(1, [column * 1.4 - 1.4, 0.0, row * 1.6 - 0.8])
		}));
		let mut more = vec![shadows(2048), over_time(bloom)];
		more.extend((1..7).map(|node| Op::Play {
			node: NodeId(node),
			play: Play::new("sway"),
		}));
		world(vec![floor(), character], &places, more)
	}

	/// Things under veils whose shadow is as thick as they are, which is drawn with
	/// another pattern in each frame.
	fn hair() -> World {
		let mut assets = props();
		let veil = r#","extras":{"shadow_by_alpha":true}"#;
		assets.push(Asset::from_slice(&fixture::veil(1.5, 0.5, veil)).unwrap());
		let mut places = scattered(4, 2.0);
		places.extend(grid(4, 2.0, 2.2).map(|place| (4, place)));
		world(assets, &places, vec![shadows(2048), over_time(bloom)])
	}

	/// Everything that one picture can ask for: lamps with shadows of their own,
	/// contact shadows, local exposure, and bloom.
	fn stage() -> World {
		let lamps = grid(2, 5.0, 5.0).map(|[x, y, z]| {
			let mut lamp = PunctualLight::spot(
				[x, y, z],
				[-x * 0.1, -1.0, -z * 0.1],
				[1.0, 0.8, 0.6],
				60.0,
				12.0,
				0.4,
				0.7,
			);
			lamp.casts_shadow = true;
			lamp
		});
		let more = vec![
			shadows(2048),
			Op::SetPunctualLights(lamps.collect()),
			over_time(|config| {
				bloom(config);
				config.contact_shadows = Some(ContactShadows::natural());
				config.local_exposure = Some(LocalExposure::natural());
			}),
		];
		world(props(), &scattered(5, 1.8), more)
	}

	/// Under a sky, with an exposure that follows the light.
	fn outdoors() -> World {
		let more = vec![
			shadows(2048),
			Op::SetSky(Some(Sky::default())),
			Op::SetBackdrop(Backdrop::Sky),
			over_time(|config| {
				bloom(config);
				config.adaptation = Some(Adaptation::natural());
			}),
		];
		world(props(), &scattered(5, 1.8), more)
	}

	/// With the exposure read from a histogram of each frame.
	fn metered() -> World {
		let more = vec![
			shadows(2048),
			over_time(|config| {
				bloom(config);
				config.auto_exposure.enabled = true;
			}),
		];
		world(props(), &scattered(5, 1.8), more)
	}

	/// No shadow maps and no bloom, so there is nothing to draw but the scene.
	fn plain() -> World {
		world(props(), &scattered(5, 1.8), vec![over_time(|_| {})])
	}

	/// The studio from four samples for each pixel: one frame, and not 65.
	fn one_frame() -> World {
		let smooth = over_time(|config| {
			bloom(config);
			config.anti_aliasing = AntiAliasing::Samples;
		});
		world(props(), &scattered(5, 1.8), vec![shadows(2048), smooth])
	}

	/// 64 bits that tell two pictures apart (FNV-1a).
	fn hash(pixels: &[u8]) -> u64 {
		pixels.iter().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
			(hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
		})
	}

	fn median(mut times: Vec<Duration>) -> f64 {
		times.sort();
		times[times.len() / 2].as_secs_f64() * 1000.0
	}

	/// Draws `samples` pictures, each from where `turn` says, and returns how long
	/// one takes and all their pixels.
	fn measure(
		renderer: &mut Renderer,
		[width, height]: [u32; 2],
		samples: usize,
		turn: impl Fn(usize) -> f32,
	) -> (f64, Vec<u8>) {
		let mut times = Vec::new();
		let mut pictures = Vec::new();

		for sample in 0..samples {
			renderer.world_mut().apply([camera(turn(sample))]);
			let start = Instant::now();
			let picture = renderer.render_to_rgba(width, height).unwrap();
			times.push(start.elapsed());
			pictures.extend(picture);
		}

		(median(times), pictures)
	}

	/// How long a frame takes, from the start of it until the GPU has drawn it, and
	/// the pixels of the last of `samples`. `change` is what happens before each.
	fn live(
		renderer: &mut Renderer,
		[width, height]: [u32; 2],
		samples: usize,
		change: impl Fn(f32) -> Option<Op>,
	) -> (f64, Vec<u8>) {
		/// How many frames the renderer has to settle first.
		const SETTLE: usize = 4;
		let gpu = renderer.gpu().clone();
		let texture = renderer.offscreen(width, height).unwrap();
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, wgpu::TextureFormat::Rgba8Unorm, width, height);
		let mut times = Vec::new();

		for frame in 0..SETTLE + samples {
			renderer.world_mut().apply(change(frame as f32 * 0.01));
			renderer.world_mut().advance(1.0 / 60.0);
			let start = Instant::now();
			renderer.render(&target).unwrap();
			gpu.device()
				.poll(wgpu::PollType::wait_indefinitely())
				.unwrap();
			times.push(start.elapsed());
		}

		let pixels = renderer.read_back(&texture).unwrap();
		(median(times.split_off(SETTLE)), pixels)
	}

	/// Draws frames of `scene` instead of pictures.
	fn measure_live(scene: &Scene, renderer: &mut Renderer, size: [u32; 2], samples: usize) {
		let moved = |step| Op::SetTransform {
			node: NodeId(1),
			transform: Transform::from_translation(step, 0.7, 0.0),
		};
		let (still, a) = live(renderer, size, samples, |_| None);
		let (one, b) = live(renderer, size, samples, |step| Some(moved(step)));
		let (walk, c) = live(renderer, size, samples, |step| Some(camera(step)));
		println!(
			"{:<11} still {still:6.1} ms  one moves {one:6.1} ms  camera {walk:6.1} ms  {:016x} {:016x} {:016x}",
			scene.name,
			hash(&a),
			hash(&b),
			hash(&c),
		);
	}

	/// How large the pictures are that the environment asks for.
	fn size() -> [u32; 2] {
		let wanted = std::env::var("LEPTOSKIT_3D_SIZE").ok();
		let parse = |wanted: String| {
			let (width, height) = wanted.split_once('x')?;
			Some([width.parse().ok()?, height.parse().ok()?])
		};
		wanted.and_then(parse).unwrap_or(SIZE)
	}

	pub fn main() {
		let mut wanted = None;
		let mut samples = SAMPLES;

		for argument in std::env::args().skip(1) {
			if let Ok(count) = argument.parse() {
				samples = count;
			} else if !argument.starts_with('-') {
				wanted = Some(argument);
			}
		}

		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) => {
				eprintln!("skipping: {error}");
				return;
			}
		};
		let folder = std::env::var_os("LEPTOSKIT_3D_PICTURES").map(std::path::PathBuf::from);
		let size = size();
		let [width, height] = size;
		println!(
			"{width} by {height} on {}, the median of {samples} pictures",
			gpu.adapter().get_info().name
		);

		for scene in &SCENES {
			if wanted.as_deref().is_some_and(|wanted| wanted != scene.name) {
				continue;
			}

			let mut renderer = Renderer::with_world(&gpu, (scene.build)());

			if std::env::var_os("LEPTOSKIT_3D_LIVE").is_some() {
				measure_live(scene, &mut renderer, size, samples);
				continue;
			}

			// Compiles the shaders and uploads the models.
			measure(&mut renderer, size, 1, |_| -1.0);
			let (same, still) = measure(&mut renderer, size, samples, |_| 0.0);
			let (turned, turning) = measure(&mut renderer, size, samples, |sample| {
				0.1 + sample as f32 * 0.1
			});
			println!(
				"{:<11} same {same:8.1} ms  turned {turned:8.1} ms  {:016x} {:016x}",
				scene.name,
				hash(&still),
				hash(&turning),
			);

			if std::env::var_os("LEPTOSKIT_3D_PASSES").is_some() {
				renderer.set_gpu_profiling(true);
				measure(&mut renderer, size, 1, |_| 2.0);
				let passes = &renderer.last_frame_profile().gpu_timings;

				for pass in passes {
					println!("    {pass:?}");
				}
			}

			if let Some(folder) = &folder {
				let all = [still, turning].concat();
				std::fs::write(folder.join(format!("{}.rgba", scene.name)), all).unwrap();
			}
		}
	}
}
