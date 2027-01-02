//! Shared fixtures and scene/raycast helpers for E2 parts-as-bodies tests.

use std::sync::Arc;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_game::Collider;
use leptoskit_game::GameApp;
use leptoskit_game::Interpolation;
use leptoskit_game::PartBodyPlugin;
use leptoskit_game::PhysicsPlugin;
use leptoskit_game::SceneSync;
use leptoskit_game::Transform3d;
use leptoskit_game::TransformHierarchyPlugin;
use leptoskit_game::World;
use leptoskit_game::propagate_transforms;

use crate::fixture;

pub const FIXED_DT: f32 = 1.0 / 60.0;
pub const FIXED_HZ: u32 = 60;
pub const TEN_PARTS: usize = 10;
pub const TEN_COPIES: usize = 10;
pub const MAX_BREAK_JUMP_M: f32 = 1.0e-5;
pub const MAX_VEL_ERR: f32 = 1.0e-4;
pub const MAX_SETTLE_STEPS: usize = 480;

const COLS_PER_ROW: usize = 5;
const COL_CENTER: f32 = 2.0;
const COL_STEP_M: f32 = 0.26;
const ROW_STEP_M: f32 = 0.28;
const BASE_Y_M: f32 = 0.14;
const BASE_HALF_XZ: f32 = 0.08;
const BASE_HALF_Y: f32 = 0.09;
const HALF_X_VAR: f32 = 0.015;
const HALF_Y_VAR: f32 = 0.02;
const HALF_Z_VAR: f32 = 0.012;
const SHADE_BASE: f32 = 0.25;
const SHADE_STEP: f32 = 0.06;
const SHADE_GREEN: f32 = 0.55;
const SHADE_BLUE_BASE: f32 = 0.9;
const SHADE_BLUE_SCALE: f32 = 0.5;
const PIECE_ROUGHNESS: f32 = 0.5;
const RAY_DIST: f32 = 5.0;
const RAY_MAX_LEN: f32 = 10.0;
const TOP_RAY_HEIGHT: f32 = 4.0;
const TOP_RAY_MAX_LEN: f32 = 8.0;
const RAY_XZ_TOL: f32 = 0.05;
const DOUBLE: f32 = 2.0;

/// Rest specification for one part of the canonical 10-part test model.
#[derive(Clone, Copy)]
pub struct TenPartSpec {
	pub name: &'static str,
	pub offset: Vec3,
	pub half: Vec3,
}

/// Canonical 10-part model: 2 rows × 5 distinct boxes with varied dimensions
/// so proportional mass distribution and distinct-primitive draw counts are
/// both verified rigorously.
pub fn ten_part_specs() -> [TenPartSpec; TEN_PARTS] {
	let names = [
		"part_0", "part_1", "part_2", "part_3", "part_4", "part_5", "part_6", "part_7", "part_8",
		"part_9",
	];

	std::array::from_fn(|idx| {
		let col = (idx % COLS_PER_ROW) as f32;
		let row = (idx / COLS_PER_ROW) as f32;
		let half_x = BASE_HALF_XZ + (idx % 3) as f32 * HALF_X_VAR;
		let half_y = BASE_HALF_Y + (idx % 2) as f32 * HALF_Y_VAR;
		let half_z = BASE_HALF_XZ + ((idx + 1) % 3) as f32 * HALF_Z_VAR;
		let offset = Vec3::new(
			(col - COL_CENTER) * COL_STEP_M,
			row * ROW_STEP_M + BASE_Y_M,
			0.0,
		);

		TenPartSpec {
			name: names[idx],
			offset,
			half: Vec3::new(half_x, half_y, half_z),
		}
	})
}

/// Builds a real 10-part GLB [`Asset`] with 10 named mesh nodes `"part_0".."part_9"`.
pub fn build_ten_part_asset() -> Arc<Asset> {
	let specs = ten_part_specs();
	let mut file = fixture::Builder::default();
	let mut nodes = Vec::with_capacity(TEN_PARTS);
	let mut meshes = Vec::with_capacity(TEN_PARTS);
	let roots: Vec<usize> = (0..TEN_PARTS).collect();

	for (idx, spec) in specs.iter().enumerate() {
		let (positions, normals, indices) =
			fixture::cuboid((-spec.half).to_array(), spec.half.to_array());
		meshes.push(format!(
			r#"{{"primitives":[{{"attributes":{{"POSITION":{},"NORMAL":{}}},"indices":{}}}]}}"#,
			file.floats(&positions, 3, true),
			file.floats(&normals, 3, false),
			file.u16s(&indices, 1),
		));
		nodes.push(format!(
			r#"{{"name":"{}","translation":{:?},"mesh":{idx}}}"#,
			spec.name,
			spec.offset.to_array(),
		));
	}

	let glb = file.glb(&format!(
		r#""asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":{roots:?}}}],"nodes":[{}],"meshes":[{}]"#,
		nodes.join(","),
		meshes.join(","),
	));

	Arc::new(Asset::from_slice(&glb).expect("10-part GLB must load"))
}

/// Builds 10 shared standalone piece `Arc<Asset>` handles reused across copies.
pub fn build_ten_standalone_piece_assets() -> Vec<Arc<Asset>> {
	ten_part_specs()
		.iter()
		.enumerate()
		.map(|(idx, spec)| {
			let shade = SHADE_BASE + idx as f32 * SHADE_STEP;
			let mat = ProceduralMaterial::new()
				.named(spec.name)
				.base_color([
					shade,
					SHADE_GREEN,
					SHADE_BLUE_BASE - shade * SHADE_BLUE_SCALE,
					1.0,
				])
				.roughness(PIECE_ROUGHNESS);
			Arc::new(Asset::box_mesh((spec.half * DOUBLE).to_array(), mat))
		})
		.collect()
}

/// Builds a 0-part GLB containing one empty node with no meshes.
pub fn build_empty_node_asset() -> Arc<Asset> {
	let file = fixture::Builder::default();
	let glb = file.glb(
		r#""asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"name":"empty"}]"#,
	);

	Arc::new(Asset::from_slice(&glb).expect("empty node GLB must load"))
}

/// Creates a [`GameApp`] with physics, transform hierarchy, parts-bodies,
/// interpolation, and a ground plane at `y = 0`.
pub fn new_e2_app() -> GameApp {
	let mut app = GameApp::new().with_fixed_hz(FIXED_HZ);
	app.add_plugin(PhysicsPlugin)
		.add_plugin(TransformHierarchyPlugin)
		.add_plugin(PartBodyPlugin);
	app.world_mut().insert(Interpolation::default());
	app.world_mut()
		.spawn((Transform3d::IDENTITY, Collider::plane(Vec3::Y, 0.0)));

	app
}

/// Propagates transforms, syncs to `scene`, and advances the scene one fixed step.
pub fn sync_and_advance(world: &mut World, sync: &mut SceneSync, scene: &mut leptoskit_3d::World) {
	propagate_transforms(world);
	sync.sync_world(world, scene)
		.expect("scene sync must succeed");
	scene.advance(FIXED_DT);
}

/// Casts a downward ray over `center` checking for an intersection within tolerance.
pub fn raycast_hits_center(
	scene: &leptoskit_3d::World,
	center: Vec3,
	expected_part: Option<&str>,
	max_y_err: f32,
) -> bool {
	let origin = [center.x, center.y + TOP_RAY_HEIGHT, center.z];
	let hits = scene.raycast(origin, [0.0, -1.0, 0.0], TOP_RAY_MAX_LEN);

	hits.iter().any(|hit| {
		let name_ok = expected_part.is_none_or(|name| hit.part == name);
		let pt = Vec3::from_array(hit.point);
		name_ok
			&& (pt.x - center.x).abs() < RAY_XZ_TOL
			&& (pt.z - center.z).abs() < RAY_XZ_TOL
			&& (pt.y - center.y).abs() <= max_y_err
	})
}

/// Probes `center` from front, top, and back rays to verify continuous visibility.
pub fn raycast_sees_point(
	scene: &leptoskit_3d::World,
	center: Vec3,
	expected_part: Option<&str>,
	radius: f32,
) -> bool {
	let probes = [
		(center + Vec3::Z * RAY_DIST, Vec3::NEG_Z),
		(center + Vec3::Y * RAY_DIST, Vec3::NEG_Y),
		(center + Vec3::NEG_Z * RAY_DIST, Vec3::Z),
	];

	probes.iter().any(|&(origin, dir)| {
		let hits = scene.raycast(origin.to_array(), dir.to_array(), RAY_MAX_LEN);
		hits.iter().any(|hit| {
			let name_ok = expected_part.is_none_or(|name| hit.part == name);
			name_ok && Vec3::from_array(hit.point).distance(center) <= radius
		})
	})
}
