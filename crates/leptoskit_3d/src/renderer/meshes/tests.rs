//! Which mesh pipelines a scene compiles, and when. Each test has a device of
//! its own, on which nothing is compiled yet.

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use glam::Mat4;
use glam::Vec3;

use super::*;
use crate::Asset;
use crate::AssetId;
use crate::Backdrop;
use crate::Gpu;
use crate::Ink;
use crate::LightProbes;
use crate::NodeId;
use crate::Op;
use crate::ProbeSettings;
use crate::ProceduralMaterial;
use crate::ShadowConfig;
use crate::Sky;
use crate::Standing;
use crate::Style;
use crate::Toon;
use crate::Transform;
use crate::asset::Thin;
use crate::renderer::RenderTarget;
use crate::renderer::kept::tests::mud;

const SIZE: u32 = 32;

fn ball(material: ProceduralMaterial) -> Asset {
	Asset::sphere(0.5, 16, 12, material)
}

fn plain() -> ProceduralMaterial {
	ProceduralMaterial::new().roughness(0.4)
}

fn coated() -> ProceduralMaterial {
	plain().clearcoat(1.0, 0.1)
}

fn leaf() -> Asset {
	let mut leaf = ball(plain());
	leaf.materials[0].thin = Some(Thin {
		share: 0.5,
		share_texture: None,
		color: [1.0; 3],
		color_texture: None,
	});
	leaf
}

fn toon() -> Style {
	Style {
		shading: Shading::Toon(Toon::default()),
		ink: None,
	}
}

/// A scene on screen, whose frames don't wait as a still does.
struct Screen {
	renderer: Renderer,
	texture: wgpu::Texture,
	models: u32,
}

impl Screen {
	/// `None` where there is no GPU.
	fn new() -> Option<Self> {
		let gpu = Gpu::headless().ok()?;
		let mut renderer = Renderer::new(&gpu);
		renderer.world_mut().apply([
			Op::SetCamera {
				transform: Transform::from_translation(0.0, 0.0, 3.0),
				fov_y: 0.8,
				near: 0.1,
				far: 50.0,
			},
			// Where something shows through, nothing covers samples.
			Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
		]);
		Some(Self {
			texture: renderer.offscreen(SIZE, SIZE).unwrap(),
			renderer,
			models: 0,
		})
	}

	/// Puts `model` in view.
	fn add(&mut self, model: Asset) {
		self.models += 1;
		let asset = AssetId(self.models);
		let world = self.renderer.world_mut();
		world.apply([
			Op::LoadAsset {
				asset,
				path: "model.glb".to_owned(),
			},
			Op::Spawn {
				node: NodeId(self.models),
				asset: Some(asset),
				parent: None,
			},
		]);
		world.take_loads();
		world.asset_loaded(asset, Ok(Arc::new(model)));
		world.take_events();
	}

	/// Moves the model that was added last.
	fn place(&mut self, transform: Transform) {
		let node = NodeId(self.models);
		self.renderer
			.world_mut()
			.apply([Op::SetTransform { node, transform }]);
	}

	fn draw(&mut self) {
		let view = self
			.texture
			.create_view(&wgpu::TextureViewDescriptor::default());
		let target = RenderTarget::new(&view, self.texture.format(), SIZE, SIZE);
		self.renderer.advance(0.0);
		self.renderer.render(&target).unwrap();
	}

	/// The last frame.
	fn picture(&self) -> Vec<u8> {
		self.renderer.read_back(&self.texture).unwrap()
	}

	fn pipelines(&self) -> Arc<Pipelines> {
		self.renderer.gpu.shared().only_pipelines()
	}

	/// Compiles the pipeline that draws `variant`, in place of the thread.
	fn compile(&self, variant: Variant) {
		let gpu = &self.renderer.gpu;
		gpu.shared()
			.compile_mesh(gpu.device(), &self.pipelines(), variant);
	}

	/// How many pipelines of each class are compiled that cover whole pixels, but
	/// for classes with none.
	fn compiled(&self) -> Vec<(MeshClass, usize)> {
		let pipelines = self.pipelines();
		MeshClass::ALL
			.into_iter()
			.map(|class| {
				let count = crate::gpu::Varyings::ALL
					.into_iter()
					.flat_map(|varyings| {
						Variant::all(class).map(move |variant| Variant {
							varyings,
							..variant
						})
					})
					.filter(|it| pipelines.has(*it))
					.count();
				(class, count)
			})
			.filter(|(_, count)| *count > 0)
			.collect()
	}

	/// Whether the frame is as it should be, and nothing stands in.
	fn is_done(&self) -> bool {
		!self.renderer.world().needs_frame()
	}

	/// What the last frame was drawn without.
	fn waiting(&self) -> u32 {
		self.renderer.stats().waiting
	}
}

#[test]
fn a_first_frame_compiles_what_it_draws_and_a_thread_the_rest() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.add(ball(coated()));
	screen.add(ball(plain().double_sided(true)));
	screen.draw();
	assert_eq!(
		screen.compiled(),
		[(MeshClass::Plain, 1), (MeshClass::Layered, 1)]
	);
	assert!(screen.is_done());

	screen.draw();
	let start = Instant::now();

	while screen.compiled() != [(MeshClass::Plain, 16), (MeshClass::Layered, 16)] {
		assert!(start.elapsed() < Duration::from_mins(2));
		std::thread::sleep(Duration::from_millis(5));
	}
}

/// A model often loads a moment after the scene is on screen.
#[test]
fn what_enters_an_empty_scene_finds_pipelines() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.draw();
	let plain_ones = [(MeshClass::Plain, 16)];
	assert_eq!(screen.compiled(), plain_ones);

	screen
		.pipelines()
		.pretend_started(Variant::simplest(MeshClass::Layered));
	screen.add(ball(coated().double_sided(true)));
	screen.draw();
	assert_eq!(
		screen.compiled(),
		plain_ones,
		"the frame waits for no other"
	);
	assert_eq!(screen.renderer.stats().instances, 1, "it is drawn");
}

#[test]
fn a_style_needs_full_pipelines_and_no_others() {
	let lines = |facing| Style {
		shading: Shading::Pbr,
		ink: Some(Ink {
			facing,
			..Ink::default()
		}),
	};

	for (style, class) in [
		(toon(), MeshClass::Full),
		(lines(0.5), MeshClass::Full),
		(lines(0.0), MeshClass::Plain),
	] {
		let Some(mut screen) = Screen::new() else {
			return;
		};
		screen.add(ball(plain()));
		screen.renderer.world_mut().apply([Op::SetStyle(style)]);
		screen.draw();
		assert_eq!(screen.compiled(), [(class, 1)], "{style:?}");
	}
}

/// What else a scene of plain surfaces can meet, and what draws it.
fn newcomers() -> [(Asset, Variant); 5] {
	let edges = Variant {
		coverage: crate::gpu::Coverage::Covered,
		..Variant::simplest(MeshClass::Plain)
	};
	[
		(ball(coated()), Variant::simplest(MeshClass::Layered)),
		(
			ball(plain().tidal(true)),
			Variant::simplest(MeshClass::Tidal),
		),
		(leaf(), Variant::simplest(MeshClass::Thin)),
		(
			ball(plain().subsurface(1.0, [1.0; 3], 0.001)),
			Variant::simplest(MeshClass::Skin),
		),
		(ball(plain().alpha_mask(0.5)), edges),
	]
}

/// Each enters while a thread is still on its pipelines.
#[test]
fn others_stand_in_until_a_thread_is_done() {
	for (model, own) in newcomers() {
		let Some(mut screen) = Screen::new() else {
			return;
		};
		screen.add(ball(plain()));
		screen.draw();
		let pipelines = screen.pipelines();
		pipelines.pretend_started(own);
		screen.add(model);
		screen.draw();
		assert!(!pipelines.has(own), "the frame waits for no {own:?}");
		assert_eq!(screen.renderer.stats().instances, 2, "both are drawn");
		assert_eq!(screen.waiting(), 1, "one more simply than it should be");
		assert!(!screen.is_done(), "{own:?} is still to come");

		screen.compile(own);
		screen.draw();
		screen.draw();
		assert!(screen.is_done(), "{own:?} is there");
		assert_eq!(screen.waiting(), 0);
	}
}

/// The probes put the haze's light where its colours otherwise are, and what stands
/// in knows only those.
#[test]
fn haze_stays_as_it_is_until_the_probes_light_it() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	let sky = Sky {
		visibility: 5.0,
		ground: [0.0; 3],
		..Sky::default()
	};
	screen.renderer.world_mut().apply([Op::SetSky(Some(sky))]);
	screen.add(ball(plain()));
	screen.draw();
	let before = screen.picture();

	// Between a floor and a lid it is dark.
	let slab = Asset::box_mesh([8.0, 0.2, 8.0], plain());
	let things = [Vec3::NEG_Y, Vec3::Y].map(|place| Standing {
		asset: &slab,
		place: Mat4::from_translation(place),
		moving: &[],
	});
	let settings = ProbeSettings {
		near: [Vec3::splat(-2.0), Vec3::splat(2.0)],
		bricks: 60,
		..ProbeSettings::default()
	};
	let probes = LightProbes::from_bytes(&LightProbes::bake(&things, &settings)).unwrap();
	let own = Variant {
		probes: true,
		..Variant::simplest(MeshClass::Plain)
	};
	screen.pipelines().pretend_started(own);
	screen
		.renderer
		.world_mut()
		.set_light_probes(Some(Arc::new(probes)));
	screen.draw();
	assert_eq!(screen.waiting(), 1);
	assert!(furthest(&screen.picture(), &before) <= 1);

	screen.compile(own);
	screen.draw();
	assert_eq!(screen.waiting(), 0);
	assert!(furthest(&screen.picture(), &before) > 20);
}

fn furthest(one: &[u8], other: &[u8]) -> u8 {
	let pairs = one.iter().zip(other);
	pairs
		.map(|(one, other)| one.abs_diff(*other))
		.max()
		.unwrap()
}

#[test]
fn a_thread_compiles_what_comes_in() {
	let ground = (mud(), Variant::simplest(MeshClass::Ground));

	for (model, own) in newcomers().into_iter().chain([ground]) {
		let Some(mut screen) = Screen::new() else {
			return;
		};
		screen.add(ball(plain()));
		screen.draw();
		screen.add(model);
		screen.draw();
		let start = Instant::now();

		while !screen.is_done() {
			assert!(start.elapsed() < Duration::from_mins(2), "{own:?}");
			std::thread::sleep(Duration::from_millis(5));
			screen.draw();
		}

		assert!(screen.pipelines().has(own), "{own:?}");
	}
}

/// Without its layers it would be bare, so it is left out.
#[test]
fn ground_comes_in_when_its_pipelines_are_done() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	let own = Variant::simplest(MeshClass::Ground);
	screen.draw();
	let empty = screen.picture();
	screen.pipelines().pretend_started(own);
	screen.add(mud());
	screen.draw();
	assert_eq!(screen.picture(), empty);
	assert_eq!(screen.waiting(), 1);
	assert!(!screen.is_done(), "it is still to come");

	screen.compile(own);
	screen.draw();
	assert_ne!(screen.picture(), empty);
	assert_eq!(screen.waiting(), 0);
}

#[test]
fn nothing_waits_for_what_is_out_of_view() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.add(ball(plain()));
	screen.draw();
	assert_eq!(screen.waiting(), 0, "a first frame waits itself");

	let own = Variant::simplest(MeshClass::Layered);
	screen.pipelines().pretend_started(own);
	screen.add(ball(coated()));
	screen.place(Transform::from_translation(0.0, 0.0, 10.0));
	screen.draw();
	assert_eq!(screen.waiting(), 0, "it is behind the camera");

	screen.place(Transform::default());
	screen.draw();
	assert_eq!(screen.waiting(), 1);
}

#[test]
fn a_scene_waits_for_the_models_it_shows() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	let (asset, node) = (AssetId(1), NodeId(1));
	let world = screen.renderer.world_mut();
	world.apply([
		Op::LoadAsset {
			asset,
			path: "model.glb".to_owned(),
		},
		Op::Spawn {
			node,
			asset: Some(asset),
			parent: None,
		},
	]);
	screen.draw();
	assert_eq!(screen.waiting(), 1);

	let show = |visible| Op::SetVisible { node, visible };
	screen.renderer.world_mut().apply([show(false)]);
	screen.draw();
	assert_eq!(screen.waiting(), 0, "nobody would see it");

	let world = screen.renderer.world_mut();
	world.apply([show(true)]);
	world.asset_loaded(asset, Err("there is no such file".to_owned()));
	screen.draw();
	assert_eq!(screen.waiting(), 0, "it will never come");
}

/// Until they are there, everything is drawn without them.
#[test]
fn a_scene_waits_for_its_shadow_maps() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.add(ball(plain()));
	screen.add(ball(plain()));
	screen.draw();

	if !screen
		.renderer
		.gpu
		.capabilities()
		.supports_storage_in_fragment
	{
		return;
	}

	let (finish, finished) = std::sync::mpsc::channel::<()>();
	screen.renderer.pending_lighting = Some(std::thread::spawn(move || {
		finished.recv().unwrap();
		None
	}));
	let shadows = |enabled| {
		Op::SetShadows(ShadowConfig {
			enabled,
			..ShadowConfig::default()
		})
	};
	screen.renderer.world_mut().apply([shadows(true)]);
	screen.draw();
	assert_eq!(screen.waiting(), 2);

	screen.renderer.world_mut().apply([shadows(false)]);
	screen.draw();
	assert_eq!(screen.waiting(), 0, "it has no use for them now");
	finish.send(()).unwrap();
}

#[test]
fn a_change_of_style_goes_on_with_what_there_is() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.add(ball(plain()));
	screen.draw();
	let pipelines = screen.pipelines();
	let full = Variant::simplest(MeshClass::Full);
	pipelines.pretend_started(full);
	screen.renderer.world_mut().apply([Op::SetStyle(toon())]);
	screen.draw();
	assert!(!pipelines.has(full));
	assert!(!screen.is_done());
}

#[test]
fn a_still_waits_for_its_own_pipelines() {
	let Some(mut screen) = Screen::new() else {
		return;
	};
	screen.add(ball(plain()));
	screen.renderer.render_to_rgba(SIZE, SIZE).unwrap();
	let pipelines = screen.pipelines();
	let layered = Variant::simplest(MeshClass::Layered);
	pipelines.pretend_started(layered);
	screen.add(ball(coated()));
	screen.renderer.render_to_rgba(SIZE, SIZE).unwrap();
	assert!(pipelines.has(layered));
	assert_eq!(screen.waiting(), 0);
}
