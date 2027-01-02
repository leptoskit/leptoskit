//! What a frame doesn't do again, because the last one left it as it should be, must
//! not show. Each test draws a scene twice, once with everything done every time.

use std::sync::Arc;

use super::*;
use crate::Adaptation;
use crate::Asset;
use crate::LocalExposure;
use crate::ProceduralMaterial;
use crate::protocol::*;

/// How large a picture is.
const SIZE: [u32; 2] = [96, 64];
const FLOOR: NodeId = NodeId(0);
const BALL: NodeId = NodeId(1);
const BOX: NodeId = NodeId(2);
const RIG: NodeId = NodeId(3);
const VEIL: NodeId = NodeId(4);
/// Has more shapes than a shader adds up by itself.
const QUAD: NodeId = NodeId(5);
/// How many cascades the sun has.
const CASCADES: u32 = 3;

fn gpu() -> Option<Gpu> {
	match Gpu::headless() {
		Ok(gpu) => {
			let caps = gpu.capabilities();
			let can = caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render;
			can.then_some(gpu)
		}

		Err(error) if error.is_unavailable() => None,
		Err(error) => panic!("{error}"),
	}
}

fn models() -> Vec<Arc<Asset>> {
	let plain = ProceduralMaterial::new;
	let veil = r#","extras":{"shadow_by_alpha":true}"#;
	let models = [
		Asset::plane(12.0, 12.0, 2, plain()),
		Asset::sphere(0.5, 16, 8, plain().base_color([0.8, 0.2, 0.1, 1.0])),
		Asset::box_mesh(
			[0.6, 1.2, 0.6],
			plain().emissive([0.2, 0.5, 1.0], 2.5).alpha_mask(0.5),
		),
		Asset::from_slice(&fixture::rig()).unwrap(),
		Asset::from_slice(&fixture::veil(1.2, 0.5, veil)).unwrap(),
		Asset::from_slice(&fixture::sliding_quad(6)).unwrap(),
	];
	models.map(Arc::new).into()
}

fn place(node: NodeId, [x, y, z]: [f32; 3]) -> Op {
	Op::SetTransform {
		node,
		transform: Transform::from_translation(x, y, z),
	}
}

fn camera(x: f32) -> Op {
	Op::SetCamera {
		transform: Transform::from_translation(x, 1.2, 5.0),
		fov_y: 0.8,
		near: 0.1,
		far: 40.0,
	}
}

fn shadows(change: impl FnOnce(&mut ShadowConfig)) -> Op {
	let mut config = ShadowConfig {
		enabled: true,
		cascades: CASCADES as u8,
		resolution: 256,
		max_distance: 20.0,
		..ShadowConfig::default()
	};
	change(&mut config);
	Op::SetShadows(config)
}

fn over_time(change: impl FnOnce(&mut PostProcessConfig)) -> Op {
	let mut config = PostProcessConfig {
		hdr: true,
		anti_aliasing: AntiAliasing::OverTime,
		..PostProcessConfig::default()
	};
	config.bloom.enabled = true;
	change(&mut config);
	Op::SetPostProcess(config)
}

fn lamp(x: f32, casts_shadow: bool) -> PunctualLight {
	let spot = PunctualLight::spot(
		[x, 4.0, 1.0],
		[-x * 0.2, -1.0, -0.2],
		[1.0; 3],
		60.0,
		12.0,
		0.3,
		0.7,
	);
	PunctualLight {
		casts_shadow,
		..spot
	}
}

fn sun(x: f32) -> Op {
	Op::SetLight(Light {
		direction: [x, -1.0, -0.4],
		..Light::default()
	})
}

fn renderer(gpu: &Gpu, models: &[Arc<Asset>], setting: &[Op]) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let world = renderer.world_mut();

	for (id, model) in (0..).zip(models) {
		let (asset, node) = (AssetId(id), NodeId(id));
		world.apply([
			Op::LoadAsset {
				asset,
				path: format!("{id}.glb"),
			},
			Op::Spawn {
				node,
				asset: Some(asset),
				parent: None,
			},
		]);
		world.asset_loaded(asset, Ok(Arc::clone(model)));
	}

	world.apply([
		camera(0.0),
		// Frames that something shows through are not mixed over time.
		Op::SetBackdrop(Backdrop::Color([0.1, 0.12, 0.15, 1.0])),
		sun(0.3),
		shadows(|_| {}),
		over_time(|_| {}),
		place(FLOOR, [0.0, -0.5, 0.0]),
		place(BALL, [-1.2, 0.0, 0.0]),
		place(BOX, [1.2, 0.1, -1.0]),
		place(RIG, [0.0, 0.0, -0.5]),
		// Where nothing sees it, nor its shadow.
		place(VEIL, [0.0, -50.0, 0.0]),
		place(QUAD, [0.3, 0.3, 1.0]),
	]);
	world.apply(setting.iter().cloned());
	renderer
}

/// Two renderers of one scene, one of which does all of it every time.
struct Twins {
	spares: Renderer,
	toils: Renderer,
}

impl Twins {
	fn new(gpu: &Gpu, setting: &[Op]) -> Self {
		let models = models();
		let [spares, mut toils] = [(); 2].map(|()| renderer(gpu, &models, setting));
		toils.spares_nothing = true;
		Self { spares, toils }
	}

	fn change(&mut self, ops: &[Op], seconds: f32) {
		for renderer in [&mut self.spares, &mut self.toils] {
			renderer.world_mut().apply(ops.iter().cloned());
			renderer.advance(seconds);

			// A thread compiles what the change needs, and frames go on without it until
			// then. Which twin finds it first is up to chance, so both wait for it, as
			// they do in their first frame.
			if !ops.is_empty() {
				renderer.frames = 0;
			}
		}
	}

	/// Gives the quad all of its shapes by `weight`.
	fn shape(&mut self, weight: f32) {
		for renderer in [&mut self.spares, &mut self.toils] {
			let world = renderer.world_mut();
			assert!(world.shape_model(QUAD, (0..6).map(|shape| (shape, weight))));
			renderer.advance(0.0);
		}
	}

	/// Has both draw a picture, and returns how many shadow maps the last frame of
	/// it drew.
	fn assert_same_still(&mut self, [width, height]: [u32; 2], moment: &str) -> u32 {
		let [ours, theirs] = [&mut self.spares, &mut self.toils]
			.map(|renderer| renderer.render_to_rgba(width, height).unwrap());
		assert_same(&ours, &theirs, moment);
		self.assert_mixed(moment);
		self.spares.stats.shadow_maps
	}

	/// Makes sure that the frames were mixed over time, where the scene asks for it.
	fn assert_mixed(&self, moment: &str) {
		for renderer in [&self.spares, &self.toils] {
			let asked = renderer.world.settings.post_process.anti_aliasing;
			let is_mixed = renderer.over_time.is_some();
			assert_eq!(is_mixed, asked == AntiAliasing::OverTime, "{moment}");
		}
	}

	/// Has both draw one frame for a screen, and returns how many shadow maps it drew.
	fn assert_same_frame(&mut self, moment: &str) -> u32 {
		let [ours, theirs] = [&mut self.spares, &mut self.toils].map(|renderer| {
			let texture = renderer.offscreen(SIZE[0], SIZE[1]).unwrap();
			let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
			let format = wgpu::TextureFormat::Rgba8Unorm;
			let target = RenderTarget::new(&view, format, SIZE[0], SIZE[1]);
			renderer.render(&target).unwrap();
			renderer.read_back(&texture).unwrap()
		});
		assert_same(&ours, &theirs, moment);
		self.assert_mixed(moment);
		self.spares.stats.shadow_maps
	}
}

fn assert_same(ours: &[u8], theirs: &[u8], moment: &str) {
	let pairs = || ours.chunks(4).zip(theirs.chunks(4));
	let differ = pairs().filter(|(ours, theirs)| ours != theirs).count();
	assert_eq!(ours.len(), theirs.len(), "{moment}");
	assert_eq!(differ, 0, "{moment}: pixels that differ");
	// A picture of nothing would agree with any other.
	assert!(pairs().any(|(pixel, _)| pixel != &ours[..4]), "{moment}");
}

/// Each way to light and finish a picture, by name.
fn settings() -> Vec<(&'static str, Vec<Op>)> {
	let lamps = vec![lamp(-1.5, true), lamp(1.5, true), lamp(0.0, false)];
	let hdr_lamps = || Op::SetPunctualLights(lamps.clone());
	vec![
		("sun", vec![]),
		("no shadows", vec![shadows(|config| config.enabled = false)]),
		("lamps", vec![hdr_lamps()]),
		(
			"all at once",
			vec![
				hdr_lamps(),
				over_time(|config| {
					config.contact_shadows = Some(ContactShadows::natural());
					config.local_exposure = Some(LocalExposure::natural());
				}),
			],
		),
		("veiled", vec![hdr_lamps(), place(VEIL, [0.0, 1.0, 0.5])]),
		(
			"histogram",
			vec![over_time(|config| config.auto_exposure.enabled = true)],
		),
		(
			"sky",
			vec![
				Op::SetSky(Some(Sky::default())),
				Op::SetBackdrop(Backdrop::Sky),
				over_time(|config| config.adaptation = Some(Adaptation::natural())),
			],
		),
		(
			"samples",
			vec![over_time(|config| {
				config.anti_aliasing = AntiAliasing::Samples;
			})],
		),
	]
}

/// What can happen to a scene from one picture to the next.
fn happenings() -> Vec<(&'static str, Vec<Op>)> {
	let play = |name: &str| Op::Play {
		node: RIG,
		play: Play::new(name),
	};
	vec![
		("nothing", vec![]),
		("a caster moves", vec![place(BALL, [-0.9, 0.2, 0.3])]),
		(
			"a caster is hidden",
			vec![Op::SetVisible {
				node: BOX,
				visible: false,
			}],
		),
		(
			"a caster casts nothing",
			vec![Op::SetShadow {
				node: BALL,
				cast: false,
			}],
		),
		("the sun turns", vec![sun(-0.5)]),
		(
			"a lamp moves",
			vec![Op::SetPunctualLights(vec![
				lamp(-1.0, true),
				lamp(1.5, true),
			])],
		),
		(
			"one lamp casts nothing",
			vec![Op::SetPunctualLights(vec![
				lamp(-1.0, false),
				lamp(1.5, true),
			])],
		),
		("joints move", vec![play("nod")]),
		("shapes change", vec![play("swell")]),
		(
			"coarser maps",
			vec![shadows(|config| config.resolution = 128)],
		),
		("no maps", vec![shadows(|config| config.enabled = false)]),
		("maps again", vec![shadows(|_| {})]),
		(
			"fewer cascades",
			vec![shadows(|config| config.cascades = 1)],
		),
		("more cascades", vec![shadows(|_| {})]),
		("the camera moves", vec![camera(0.7)]),
		("a veil comes", vec![place(VEIL, [0.3, 1.0, 0.5])]),
		("a model goes", vec![Op::Remove { node: RIG }]),
	]
}

/// Draws stills of what can happen in one of the [`settings`]. `every` says how many
/// of the [`happenings`] there are to one still.
fn assert_same_stills(setting: &str, every: usize) {
	let Some(gpu) = gpu() else {
		eprintln!("skipping: no GPU adapter");
		return;
	};

	let ops = settings().into_iter().find(|(name, _)| *name == setting);
	let mut twins = Twins::new(&gpu, &ops.expect("a setting of that name").1);
	twins.assert_same_still(SIZE, setting);

	for (index, (happening, ops)) in happenings().into_iter().enumerate() {
		twins.change(&ops, 0.1);

		if index % every == 0 {
			twins.assert_same_still(SIZE, &format!("{setting}, {happening}"));
		}
	}

	twins.shape(0.1);
	twins.assert_same_still(SIZE, &format!("{setting}, shapes add up"));
	twins.assert_same_still([40, 70], &format!("{setting}, another size"));
	twins.assert_same_still(SIZE, &format!("{setting}, the first size again"));
}

#[test]
fn a_still_in_the_sun_is_the_same_whatever_is_spared() {
	assert_same_stills("sun", 4);
}

#[test]
fn a_still_without_shadows_is_the_same_whatever_is_spared() {
	assert_same_stills("no shadows", 4);
}

#[test]
fn a_still_by_lamps_is_the_same_whatever_is_spared() {
	assert_same_stills("lamps", 4);
}

#[test]
fn a_still_of_all_at_once_is_the_same_whatever_is_spared() {
	assert_same_stills("all at once", 1);
}

#[test]
fn a_still_under_a_veil_is_the_same_whatever_is_spared() {
	assert_same_stills("veiled", 4);
}

#[test]
fn a_still_with_a_histogram_is_the_same_whatever_is_spared() {
	assert_same_stills("histogram", 4);
}

#[test]
fn a_still_under_a_sky_is_the_same_whatever_is_spared() {
	assert_same_stills("sky", 4);
}

#[test]
fn a_still_of_one_frame_is_the_same_whatever_is_spared() {
	assert_same_stills("samples", 1);
}

#[test]
fn a_frame_on_a_screen_is_the_same_whatever_is_spared() {
	let Some(gpu) = gpu() else {
		eprintln!("skipping: no GPU adapter");
		return;
	};

	for (setting, ops) in settings() {
		let mut twins = Twins::new(&gpu, &ops);

		for (happening, ops) in happenings() {
			twins.change(&ops, 0.02);

			for frame in 0..3 {
				twins.assert_same_frame(&format!("{setting}, {happening}, frame {frame}"));
				// Every other time a while goes by between the last two.
				twins.change(&[], if frame == 1 { 0.02 } else { 0.0 });
			}
		}

		for weight in [0.1, 0.1, 0.0] {
			twins.shape(weight);
			twins.assert_same_frame(&format!("{setting}, shapes by {weight}"));
		}
	}
}

#[test]
fn only_what_changes_in_a_shadow_map_draws_it_again() {
	let Some(gpu) = gpu() else {
		eprintln!("skipping: no GPU adapter");
		return;
	};

	let lamps = |x| Op::SetPunctualLights(vec![lamp(x, true), lamp(1.5, true)]);
	let mut twins = Twins::new(&gpu, &[lamps(-1.5)]);
	let (suns, tiles) = (CASCADES, 2);
	let mut maps = |ops: &[Op], moment| {
		twins.change(ops, 0.0);
		twins.assert_same_frame(moment)
	};

	assert_eq!(maps(&[], "the first frame"), suns + tiles);
	assert_eq!(maps(&[], "nothing"), 0);
	// A frame's data also says what the poses were in the last one. So it takes a frame
	// more until it is as the one before.
	maps(&[lamps(-1.3)], "the first change");
	assert_eq!(maps(&[lamps(-1.2)], "a lamp moves"), tiles);
	assert_eq!(maps(&[sun(0.5)], "the sun turns"), suns);
	assert_eq!(maps(&[], "nothing again"), 0);

	let paint = Op::SetMaterial {
		node: BALL,
		part: None,
		material: MaterialOverride {
			color: Some([0.1, 0.9, 0.1, 1.0]),
			..MaterialOverride::default()
		},
	};
	assert_eq!(maps(&[paint], "a colour changes"), 0);
	assert!(maps(&[place(BALL, [-1.0, 0.1, 0.0])], "a caster moves") > 0);
	assert_eq!(maps(&[], "it stays there"), 0);
	twins.shape(0.1);
	assert!(twins.assert_same_frame("shapes add up") > 0);
	twins.shape(0.1);
	twins.assert_same_frame("the same shapes");
	twins.shape(0.1);
	assert_eq!(twins.assert_same_frame("the same shapes again"), 0);

	let mut maps = |ops: &[Op], moment| {
		twins.change(ops, 0.0);
		twins.assert_same_frame(moment)
	};
	// The pattern of a veil's shadow is another one in each frame.
	assert!(maps(&[place(VEIL, [0.0, 1.0, 0.5])], "a veil comes") > 0);
	assert!(maps(&[], "a veil stays") > 0);
}
