//! Draws parts with many morph targets, and checks that a part whose targets
//! are added up once a frame looks like one that was made in that shape.
//! Machines with no GPU adapter (some CI runners) skip these tests.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

mod support;

use std::sync::Arc;

use leptoskit_3d::*;
use support::card::gpu;
use support::fixture;

const BUMPS: usize = 7;
const SIZE: u32 = 160;
const FLOOR: u32 = 100;
const RIG: u32 = 101;
const CROWD: std::ops::Range<u32> = 200..230;

/// What each head does: two use most of their bumps, one uses only two, and
/// one is at rest.
const FACES: [[f32; BUMPS]; 4] = [
	[0.9, 0.2, 0.5, 0.7, 0.1, 0.4, 0.6],
	[0.1, 1.0, 0.3, 0.0, 0.8, 0.9, 0.2],
	[0.0, 0.0, 0.7, 0.0, 0.0, 0.5, 0.0],
	[0.0; BUMPS],
];

/// Adds `model` as `node`, at `x`.
fn spawn(renderer: &mut Renderer, node: u32, model: &Arc<Asset>, x: f32) {
	let (asset, node) = (AssetId(node), NodeId(node));
	let world = renderer.world_mut();
	world.apply([
		Op::LoadAsset {
			asset,
			path: format!("models/{}.glb", asset.0),
		},
		Op::Spawn {
			node,
			asset: Some(asset),
			parent: None,
		},
		Op::SetTransform {
			node,
			transform: Transform::from_translation(x, 0.5, 0.0),
		},
	]);
	world.take_loads();
	world.asset_loaded(asset, Ok(Arc::clone(model)));
}

/// The four heads on a floor, with a rig that has few targets. The heads take
/// their shapes from morph targets, or each is `made` in its shape.
fn heads(gpu: &Gpu, look: impl IntoIterator<Item = Op>, made: bool) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	renderer.world_mut().apply([
		Op::SetCamera {
			transform: Transform::from_translation(0.0, 1.0, 5.0),
			fov_y: 0.9,
			near: 0.1,
			far: 50.0,
		},
		// No soft shadow under a model: its size goes by the model's bounds,
		// which every target widens whether it is used or not.
		Op::SetLight(Light {
			direction: [-0.5, -1.0, -0.4],
			intensity: 3.0,
			ambient: 0.2,
			shadow: 0.0,
			..Light::default()
		}),
	]);
	renderer.world_mut().apply(look);
	let floor = Asset::plane(12.0, 12.0, 4, ProceduralMaterial::new());
	spawn(&mut renderer, FLOOR, &Arc::new(floor), 0.0);
	let shared = Arc::new(Asset::from_slice(&fixture::bumpy_sphere(BUMPS, None)).unwrap());

	for (index, face) in FACES.iter().enumerate() {
		let node = index as u32;
		let x = index as f32 * 1.2 - 1.8;

		if made {
			let model = Asset::from_slice(&fixture::bumpy_sphere(BUMPS, Some(face))).unwrap();
			spawn(&mut renderer, node, &Arc::new(model), x);
			renderer.world_mut().shape_model(NodeId(node), [(0, 1.0)]);
		} else {
			spawn(&mut renderer, node, &shared, x);
			renderer
				.world_mut()
				.shape_model(NodeId(node), face.iter().copied().enumerate());
		}
	}

	let rig = Arc::new(Asset::from_slice(&fixture::rig()).unwrap());
	spawn(&mut renderer, RIG, &rig, 0.0);
	renderer.world_mut().shape_model(NodeId(RIG), [(0, 0.8)]);
	renderer
}

fn draw(renderer: &mut Renderer) -> Vec<u8> {
	renderer.advance(0.0);
	renderer.render_to_rgba(SIZE, SIZE).unwrap()
}

fn ink() -> Ink {
	Ink {
		color: [1.0, 0.0, 0.0],
		width: 12.0,
		wobble: 0.0,
		..Ink::default()
	}
}

/// Draws the heads in one look both ways.
#[track_caller]
fn assert_alike(look: &[Op]) {
	let Some(gpu) = gpu() else { return };
	let mut shaped = heads(gpu, look.iter().cloned(), false);
	let picture = draw(&mut shaped);

	assert!(
		picture == draw(&mut heads(gpu, look.iter().cloned(), true)),
		"the heads look as if made in that shape"
	);

	for node in 0..FACES.len() as u32 {
		shaped.world_mut().release_shapes(NodeId(node));
	}

	assert!(picture != draw(&mut shaped), "their shapes show");
}

#[test]
fn a_face_of_many_shapes_looks_made_that_way() {
	assert_alike(&[]);
}

#[test]
fn its_outline_follows() {
	assert_alike(&[Op::SetStyle(Style {
		shading: Shading::Pbr,
		ink: Some(ink()),
	})]);
}

#[test]
fn its_print_and_the_paper_around_it_follow() {
	assert_alike(&[Op::SetStyle(Style {
		shading: Shading::Print(Print {
			knockout_width: 40.0,
			..Print::default()
		}),
		ink: Some(ink()),
	})]);
}

#[test]
fn its_shadow_follows() {
	assert_alike(&[Op::SetShadows(ShadowConfig {
		enabled: true,
		resolution: 1024,
		max_distance: 20.0,
		..ShadowConfig::default()
	})]);
}

/// The frame's texture grows for a crowd and is read by each face at its own
/// place, also when the crowd is gone again.
#[test]
fn faces_come_and_go() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = heads(gpu, [], false);
	let few = draw(&mut renderer);
	let shared = Arc::new(Asset::from_slice(&fixture::bumpy_sphere(BUMPS, None)).unwrap());

	for node in CROWD {
		spawn(&mut renderer, node, &shared, 0.0);
		renderer
			.world_mut()
			.shape_model(NodeId(node), FACES[0].iter().copied().enumerate());
	}

	assert!(few != draw(&mut renderer), "the crowd is in the way");

	for node in CROWD {
		renderer
			.world_mut()
			.apply([Op::Remove { node: NodeId(node) }]);
	}

	assert!(few == draw(&mut renderer), "all is as before");
}
