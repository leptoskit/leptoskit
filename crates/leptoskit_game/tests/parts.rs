//! A model whose parts a game has moved looks, and casts a shadow, as one that
//! was made that way. `src/parts.rs` checks where each part goes.
#![cfg(not(target_arch = "wasm32"))]

#[path = "support/cart.rs"]
mod cart;

use std::sync::Arc;

use cart::boxes;
use cart::built;
use cart::cart;
use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_canvas::leptoskit_gpu::GpuHub;
use leptoskit_game::Camera3d;
use leptoskit_game::DirectionalLight3d;
use leptoskit_game::Entity;
use leptoskit_game::GameRenderer3d;
use leptoskit_game::Mesh3d;
use leptoskit_game::Part3d;
use leptoskit_game::Parts3d;
use leptoskit_game::Render3dSettings;
use leptoskit_game::Transform3d;
use leptoskit_game::World;
use leptoskit_game::leptoskit_3d::Asset;
use leptoskit_game::leptoskit_3d::ProceduralMaterial;
use leptoskit_game::propagate_transforms;

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;

/// A cart on the ground in the sun, seen from above.
struct Yard {
	world: World,
	renderer: GameRenderer3d,
	cart: Entity,
}

impl Yard {
	fn new(model: Arc<Asset>) -> Self {
		let mut world = World::new();
		let mut settings = Render3dSettings::default();
		settings.shadows.enabled = true;
		settings.shadows.max_distance = 10.0;
		world.insert(settings);
		world.spawn((
			Transform3d::from_xyz(0.5, 4.0, 2.5).looking_at(Vec3::ZERO, Vec3::Y),
			Camera3d::default(),
		));
		world.spawn((
			Transform3d::from_xyz(2.0, 3.0, 1.0).looking_at(Vec3::ZERO, Vec3::Y),
			DirectionalLight3d::default(),
		));
		let ground = Asset::plane(12.0, 12.0, 1, ProceduralMaterial::new());
		world.spawn((Transform3d::default(), Mesh3d::new(Arc::new(ground))));
		let cart = world.spawn((Transform3d::default(), Mesh3d::new(model)));
		Self {
			world,
			renderer: GameRenderer3d::new().unwrap(),
			cart,
		}
	}

	fn frame(&mut self) -> Vec<u8> {
		propagate_transforms(&mut self.world);
		self.renderer
			.render_frame(&mut self.world, None, WIDTH, HEIGHT)
			.unwrap()
	}
}

/// How many pixels differ by more than rounding does.
fn differing(a: &[u8], b: &[u8]) -> usize {
	let apart = |(a, b): (&u8, &u8)| a.abs_diff(*b) > 6;
	a.chunks(4)
		.zip(b.chunks(4))
		.filter(|(a, b)| a.iter().zip(*b).any(apart))
		.count()
}

/// The lid goes up and aside and turns; the handle turns on it.
fn opened(lid: bool) -> Parts3d {
	Parts3d::default()
		.with(
			"lid",
			Part3d {
				translation: Vec3::new(-0.3, 0.5, 0.4),
				rotation: Quat::from_rotation_z(0.9),
				visible: lid,
			},
		)
		.with("handle", Part3d::from_rotation(Quat::from_rotation_y(0.7)))
}

/// The cart built with its parts where `parts` puts them, less the hidden.
fn made_like(parts: &Parts3d) -> Arc<Asset> {
	let mut boxes = boxes(|name, origin| {
		let part = parts.0.get(name).copied().unwrap_or_default();
		Mat4::from_translation(origin + part.translation)
			* Mat4::from_quat(part.rotation)
			* Mat4::from_translation(-origin)
	});

	if !parts.0["lid"].visible {
		boxes.retain(|part| part.name == "cart");
	}

	built(&boxes)
}

#[test]
fn moved_and_hidden_parts_look_and_cast_shadows_as_if_made_there() {
	if GpuHub::global().device(None).is_err() {
		eprintln!("skipping: no GPU");
		return;
	}

	let mut yard = Yard::new(cart());
	let closed = yard.frame();
	let few = closed.len() / 4 / 1000;

	for lid in [true, false] {
		let parts = opened(lid);
		let expected = Yard::new(made_like(&parts)).frame();
		assert!(differing(&closed, &expected) > few * 10);

		yard.world.insert_component(yard.cart, parts);
		// Drawn afresh, and then from what was kept of the frame before.
		assert!(differing(&yard.frame(), &expected) <= few);
		assert!(differing(&yard.frame(), &expected) <= few);
	}

	yard.world.remove_component::<Parts3d>(yard.cart);
	assert_eq!(differing(&yard.frame(), &closed), 0);
}
