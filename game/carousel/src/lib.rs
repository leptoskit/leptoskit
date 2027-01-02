//! Carousel: the audience goes round and the dancer stays put.
//!
//! The worked example for `leptoskit_game` in real time. [`app`] builds the
//! whole game, and [`hud`] is the interface over it. The window in `main.rs`
//! and the page in `web.rs` run the two unchanged.

mod meter;
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
mod web;

use std::f32::consts::TAU;
use std::sync::Arc;

use leptoskit::game::Animation3d;
use leptoskit::game::Camera3d;
use leptoskit::game::DirectionalLight3d;
use leptoskit::game::GameApp;
use leptoskit::game::GameSender;
use leptoskit::game::Input;
use leptoskit::game::Mesh3d;
use leptoskit::game::Render3dSettings;
use leptoskit::game::Stage;
use leptoskit::game::Time;
use leptoskit::game::Transform3d;
use leptoskit::game::World;
use leptoskit::game::glam::Quat;
use leptoskit::game::glam::Vec3;
use leptoskit::game::leptoskit_3d::Asset;
use leptoskit::game::leptoskit_3d::Backdrop;
use leptoskit::game::leptoskit_3d::LoadError;
use leptoskit::game::leptoskit_3d::Play;
use leptoskit::game::leptoskit_3d::ProceduralMaterial;
use leptoskit::game::leptoskit_3d::ShadowConfig;
use leptoskit::game::parse_hex;
use leptoskit::prelude::*;
pub use meter::Meter;
pub use meter::measure;

/// The dancer: the skinned character the `scene3d` example turns on a stand.
const DANCER: &[u8] = include_bytes!("../../../examples/scene3d/assets/models/character.glb");

/// What the **Turn back** button sends.
const TURN_BACK: &str = "turn back";

/// How far each turning ring is from the dancer, and how many shapes it has.
const TURNING: [(f32, u32); 4] = [(4.2, 20), (6.2, 32), (8.4, 44), (10.8, 60)];
/// The rows that stand still behind them.
const STANDING: [(f32, u32); 4] = [(14.0, 76), (16.6, 84), (19.4, 90), (22.4, 96)];

const PALETTE: [&str; 6] = [
	"#ff6b5e", "#ffc145", "#3fc1b0", "#4f7cff", "#f7f1e5", "#b06cf0",
];

/// A shape's place on a turning ring.
struct Rider {
	radius: f32,
	angle: f32,
	/// Radians a second. Neighbouring rings turn opposite ways.
	speed: f32,
	/// Where the shape is in its bob.
	phase: f32,
	rest: f32,
}

/// Which way the rings turn: 1 or -1, easing between them.
struct Turning {
	now: f32,
	towards: f32,
}

/// Builds the game.
///
/// It fails only if the dancer's model cannot be read.
pub fn app() -> Result<GameApp, LoadError> {
	let dancer = Arc::new(Asset::from_slice(DANCER)?);
	let mut app = GameApp::new();
	app.insert_resource(Turning {
		now: 1.0,
		towards: 1.0,
	});
	build(app.world_mut(), dancer);
	app.add_fn(Stage::FixedUpdate, "turn", turn);
	app.add_fn(Stage::FixedUpdate, "ride", ride);
	app.add_fn(Stage::FixedUpdate, "look", look);
	meter::install(&mut app);
	Ok(app)
}

/// Draws the 3D picture at a different size on every frame, down to two fifths
/// of the surface each way. No game would: this is to measure what changing
/// [`Render3dSettings::resolution`] costs.
pub fn sweep_resolution(app: &mut GameApp) {
	let mut frame = 0_u16;
	app.add_fn(Stage::Update, "sweep", move |world| {
		frame = (frame + 1) % 61;

		if let Some(settings) = world.get_mut::<Render3dSettings>() {
			settings.resolution = 1.0 - f32::from(frame) * 0.01;
		}
	});
}

/// The interface over `game`: what a frame costs, and a button.
///
/// The window builds it again in every frame, so what stays the same is in
/// [`Element::memo`].
pub fn hud(meter: Meter, game: &GameSender) -> Element {
	let game = game.clone();
	let gpu = meter
		.gpu
		.map_or_else(|| "not reported".to_owned(), |gpu| format!("{gpu:.2} ms"));

	View().class("w-full h-full").child(
		View()
			.class("absolute left-4 top-4 w-64 px-5 py-3 gap-1 flex-col bg-[#0b1a2ad9]")
			.child(reading("CPU a frame", &format!("{:.2} ms", meter.cpu)))
			.child(reading("GPU a frame", &gpu))
			.child(reading("Frames a second", &format!("{:.0}", meter.rate)))
			.child(reading("Triangles", &meter.triangles.to_string()))
			.child(reading("Draw calls", &meter.draws.to_string()))
			.child(Element::memo((), || {
				Button("Turn back")
					.class("mt-2 h-9 px-3 items-center justify-center bg-[#ffc145] text-[#0b1a2a]")
					.on_press(move || {
						game.post(TURN_BACK);
					})
			})),
	)
}

fn reading(name: &str, value: &str) -> Element {
	Element::memo((name, value), || {
		View()
			.class("flex-row items-center justify-between h-6")
			.child(Text(name).class("text-sm text-[#b9cbdc]"))
			.child(Text(value).class("text-sm font-mono text-white"))
	})
}

/// Puts everything in the world. Nothing is added or removed after it.
fn build(world: &mut World, dancer: Arc<Asset>) {
	world.insert(Render3dSettings {
		backdrop: Backdrop::Color(paint("#8cc7e6")),
		shadows: ShadowConfig {
			enabled: true,
			resolution: 2048,
			max_distance: 50.0,
			..ShadowConfig::default()
		},
		..Render3dSettings::default()
	});
	// A light with no transform shines the way it says.
	let _ = world.spawn((DirectionalLight3d {
		direction: [-0.55, -0.75, -0.4],
		..DirectionalLight3d::default()
	},));
	let _ = world.spawn((eye(0.0), Camera3d::default()));

	let ground = Asset::plane(
		400.0,
		400.0,
		1,
		ProceduralMaterial::new()
			.base_color(paint("#e9d3a9"))
			.roughness(0.95),
	);
	let _ = world.spawn((Transform3d::default(), Mesh3d::new(Arc::new(ground))));

	let stand = Asset::cylinder(
		1.7,
		1.5,
		0.5,
		48,
		ProceduralMaterial::new()
			.base_color(paint("#f7f1e5"))
			.roughness(0.6),
	);
	let _ = world.spawn((
		Transform3d::from_xyz(0.0, 0.25, 0.0),
		Mesh3d::new(Arc::new(stand)),
	));
	let _ = world.spawn((
		Transform3d::from_xyz(0.0, 0.5, 0.0).with_scale(Vec3::splat(1.5)),
		Mesh3d::new(dancer).with_tint(paint("#ff8f5e")),
		// `spin` loops, so this plays for as long as the game does.
		Animation3d(Play::new("spin")),
	));

	let shapes = shapes();

	for (ring, (radius, count)) in TURNING.into_iter().enumerate() {
		let way = if ring % 2 == 0 { 1.0 } else { -1.0 };

		for seat in 0..count {
			let (shape, rest) = &shapes[(seat as usize + ring) % shapes.len()];
			let rider = Rider {
				radius,
				angle: seat as f32 / count as f32 * TAU,
				speed: way * 1.5 / radius,
				phase: seat as f32 * 0.9,
				rest: *rest,
			};
			let _ = world.spawn((
				rider.place(0.0),
				Mesh3d::new(Arc::clone(shape)).with_tint(colour((seat + seat / 6) as usize + ring)),
				rider,
			));
		}
	}

	for (row, (radius, count)) in STANDING.into_iter().enumerate() {
		for seat in 0..count {
			let (shape, rest) = &shapes[(seat as usize * 5 + row) % shapes.len()];
			let angle = (seat as f32 + row as f32 * 0.5) / count as f32 * TAU;
			// Taller towards the back, like seats in a round theatre.
			let height = 1.2 + row as f32 * 0.7 + (angle * 5.0).sin() * 0.35;
			let _ = world.spawn((
				Transform3d::from_xyz(radius * angle.cos(), rest * height, radius * angle.sin())
					.with_rotation(Quat::from_rotation_y(-angle))
					.with_scale(Vec3::new(1.15, height, 1.15)),
				Mesh3d::new(Arc::clone(shape)).with_tint(colour((seat + seat / 6) as usize + row)),
			));
		}
	}
}

/// The six shapes, and how high the middle of each is when it stands on the
/// ground.
fn shapes() -> [(Arc<Asset>, f32); 6] {
	let material = || {
		ProceduralMaterial::new()
			.base_color([1.0; 4])
			.roughness(0.45)
	};
	[
		(Asset::sphere(0.45, 32, 16, material()), 0.45),
		(Asset::box_mesh([0.7, 0.7, 0.7], material()), 0.35),
		(Asset::capsule(0.28, 0.25, 24, 8, material()), 0.53),
		(Asset::cylinder(0.45, 0.0, 0.95, 32, material()), 0.475),
		(Asset::cylinder(0.5, 0.36, 0.5, 6, material()), 0.25),
		(Asset::cylinder(0.32, 0.32, 0.8, 32, material()), 0.4),
	]
	.map(|(shape, rest)| (Arc::new(shape), rest))
}

impl Rider {
	fn place(&self, seconds: f32) -> Transform3d {
		let bob = (seconds * 2.0 + self.phase).sin().max(0.0) * 0.6;
		Transform3d::from_xyz(
			self.radius * self.angle.cos(),
			self.rest + bob,
			self.radius * self.angle.sin(),
		)
		.with_rotation(Quat::from_rotation_y(seconds + self.phase))
	}
}

/// Reads the button, and eases the rings round to their new way.
fn turn(world: &mut World) {
	let pressed = world
		.get::<Input>()
		.is_some_and(|input| input.messages().iter().any(|message| message == TURN_BACK));
	let step = 1.5 * fixed_step(world).0;

	if let Some(turning) = world.get_mut::<Turning>() {
		if pressed {
			turning.towards = -turning.towards;
		}

		turning.now += (turning.towards - turning.now).clamp(-step, step);
	}
}

/// Moves the shapes on the turning rings.
fn ride(world: &mut World) {
	let (step, seconds) = fixed_step(world);
	let way = world.get::<Turning>().map_or(1.0, |turning| turning.now);
	world.for_each::<(&mut Rider, &mut Transform3d)>(|(rider, place)| {
		rider.angle = (rider.angle + rider.speed * way * step) % TAU;
		*place = rider.place(seconds);
	});
}

/// Walks the camera slowly round the outside.
fn look(world: &mut World) {
	let (_, seconds) = fixed_step(world);
	world.for_each::<(&mut Transform3d, &Camera3d)>(|(place, _)| *place = eye(seconds));
}

fn eye(seconds: f32) -> Transform3d {
	let angle = 0.9 + seconds * 0.05;
	Transform3d::from_xyz(angle.cos() * 17.0, 8.5, angle.sin() * 17.0)
		.looking_at(Vec3::new(0.0, 0.9, 0.0), Vec3::Y)
}

/// How long a fixed step is, and when this one is.
fn fixed_step(world: &World) -> (f32, f32) {
	world.get::<Time>().map_or((0.0, 0.0), |time| {
		(time.fixed_dt, time.fixed_ticks as f32 * time.fixed_dt)
	})
}

fn colour(index: usize) -> [f32; 4] {
	paint(PALETTE[index % PALETTE.len()])
}

/// A `#rrggbb` colour as the linear RGBA materials take.
fn paint(hex: &str) -> [f32; 4] {
	let [red, green, blue, alpha] = parse_hex(hex).unwrap_or([255, 0, 255, 255]);
	let linear = |channel: u8| (f32::from(channel) / 255.0).powf(2.2);
	[
		linear(red),
		linear(green),
		linear(blue),
		f32::from(alpha) / 255.0,
	]
}
