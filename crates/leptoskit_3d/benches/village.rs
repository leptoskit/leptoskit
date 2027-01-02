//! Heavy outdoor water-village GPU benchmark (~1.7M main-view triangles, ~180
//! draw calls, 4-cascade 2048 CSM shadows, planar water reflection, cutout
//! foliage, submerged riverbed geometry, animated skinned villagers,
//! HDR+Bloom+TAA, and optional contact shadows) at 1280x720 and 1707x960.
//!
//! ```sh
//! mbx bench --locked -p leptoskit_3d --bench village
//! ```

#[cfg(target_arch = "wasm32")]
fn main() {}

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

	/// Measures heap allocation count and bytes incurred while running `work`.
	pub fn measure<T>(work: impl FnOnce() -> T) -> (T, usize, usize) {
		STATS.set(Some((0, 0)));
		let output = work();
		let (count, bytes) = STATS.take().unwrap_or_default();
		(output, count, bytes)
	}
}

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::glam::Vec2;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::glam::Vec3;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::water::Optics;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::water::Quality;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::water::Reflection;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::water::Water;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::wgpu;
#[cfg(not(target_arch = "wasm32"))]
use leptoskit_3d::*;

#[cfg(not(target_arch = "wasm32"))]
mod params {
	pub const FRAME_DT: f32 = 1.0 / 60.0;
	pub const WARMUP_FRAMES: usize = 8;
	pub const CLOCK_WARM_FRAMES: usize = 16;
	pub const CPU_SAMPLES: usize = 15;
	pub const TIMED_SAMPLES: usize = 16;
	pub const TIMED_BATCH: usize = 3;
	pub const MAX_TIMED_BATCHES: usize = 120;
	pub const SUSTAINED_FRAMES: usize = 30;
	pub const SUSTAINED_RUNS: usize = 5;
	pub const RESOLUTIONS: [(u32, u32); 2] = [(1280, 720), (1707, 960)];

	pub const US_PER_SEC: f64 = 1_000_000.0;
	pub const MS_PER_SEC: f64 = 1_000.0;
	pub const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
	pub const FNV_PRIME: u64 = 0x0100_0000_01B3;

	pub const CHAR_SEGMENTS: usize = 40;
	pub const WATER_INTERACTION_SPAN: f32 = 48.0;
	pub const MAX_NODES: usize = 8192;
	pub const MAX_ASSETS: usize = 512;
	pub const INITIAL_ASSET_CAP: usize = 220;
	pub const INITIAL_OP_CAP: usize = 4096;

	pub const RIVER_FREQ: f32 = 0.045;
	pub const RIVER_AMP: f32 = 5.0;
	pub const CHANNEL_HALF_WIDTH: f32 = 8.5;
	pub const CHANNEL_SLOPE: f32 = 0.24;
	pub const CHANNEL_MIN_Y: f32 = -2.2;
	pub const CHANNEL_MAX_Y: f32 = 4.2;
	pub const RIPPLE_A_AMP: f32 = 0.22;
	pub const RIPPLE_A_X: f32 = 0.19;
	pub const RIPPLE_A_Z: f32 = 0.13;
	pub const RIPPLE_B_AMP: f32 = 0.12;
	pub const RIPPLE_B_X: f32 = 0.41;
	pub const RIPPLE_B_Z: f32 = 0.37;
	pub const TERRAIN_UV_REPEAT: f32 = 4.0;
	pub const TERRAIN_EPS: f32 = 0.05;
	pub const INDICES_PER_QUAD: usize = 6;

	pub const CAM_BASE_ANGLE: f32 = 0.18;
	pub const CAM_PAN_STEP: f32 = 0.008;
	pub const CAM_ORBIT_X: f32 = 18.0;
	pub const CAM_EYE_Y: f32 = 9.5;
	pub const CAM_BASE_Z: f32 = 42.0;
	pub const CAM_ORBIT_Z: f32 = 4.0;
	pub const CAM_TARGET_X: f32 = 3.0;
	pub const CAM_TARGET_Y: f32 = 0.6;
	pub const CAM_TARGET_Z: f32 = -12.0;
	pub const CAM_FOV_Y: f32 = 0.85;
	pub const CAM_NEAR: f32 = 0.15;
	pub const CAM_FAR: f32 = 240.0;

	pub const SHADOW_CASCADES: u8 = 4;
	pub const SHADOW_RES: u32 = 2048;
	pub const SHADOW_MAX_DIST: f32 = 110.0;

	pub const TERRAIN_ROWS: u32 = 3;
	pub const TERRAIN_COLS: u32 = 4;
	pub const TERRAIN_START_X: f32 = -56.0;
	pub const TERRAIN_START_Z: f32 = -54.0;
	pub const TERRAIN_TILE_W: f32 = 28.0;
	pub const TERRAIN_TILE_D: f32 = 32.0;
	pub const TERRAIN_SEGS: u32 = 128;
	pub const TERRAIN_TINT_STEP: f32 = 0.04;
	pub const TERRAIN_BASE_R: f32 = 0.36;
	pub const TERRAIN_BASE_G: f32 = 0.29;
	pub const TERRAIN_BASE_B: f32 = 0.21;
	pub const TERRAIN_ROUGHNESS: f32 = 0.88;

	pub const BOULDER_ASSETS: u32 = 32;
	pub const BOULDER_COPIES: u32 = 6;
	pub const BOULDER_COLS: u32 = 24;
	pub const BOULDER_COL_MID: f32 = 11.5;
	pub const BOULDER_ROW_MID: f32 = 3.5;
	pub const BOULDER_SPACING: f32 = 2.1;
	pub const BOULDER_MEANDER_AMP: f32 = 4.0;
	pub const BOULDER_MAX_Y: f32 = -0.65;
	pub const BOULDER_SINK_Y: f32 = 0.15;
	pub const BOULDER_SHADE_BASE: f32 = 0.22;
	pub const BOULDER_SHADE_MOD: u32 = 7;
	pub const BOULDER_SHADE_STEP: f32 = 0.03;
	pub const BOULDER_G_SCALE: f32 = 0.9;
	pub const BOULDER_B_SCALE: f32 = 0.72;
	pub const BOULDER_ROUGHNESS: f32 = 0.85;
	pub const BOULDER_SPHERE_R: f32 = 0.32;
	pub const BOULDER_SPHERE_MOD: u32 = 5;
	pub const BOULDER_SPHERE_STEP: f32 = 0.04;
	pub const BOULDER_SEGS: u32 = 36;
	pub const BOULDER_RINGS: u32 = 24;
	pub const PILING_TOP_R: f32 = 0.18;
	pub const PILING_BOT_R: f32 = 0.22;
	pub const PILING_HEIGHT: f32 = 0.7;

	pub const HUT_ASSETS: u32 = 70;
	pub const HUT_COPIES: u32 = 4;
	pub const HUT_COLS: u32 = 20;
	pub const HUT_COL_MID: f32 = 9.5;
	pub const HUT_SPACING: f32 = 2.6;
	pub const HUT_BANK_Z: f32 = 9.5;
	pub const HUT_Z_SHIFT: f32 = 6.0;
	pub const HUT_MEANDER_AMP: f32 = 3.0;
	pub const HUT_MIN_GROUND: f32 = 0.2;
	pub const HUT_LIFT_Y: f32 = 1.2;
	pub const HUT_YAW_STEP: f32 = 0.37;
	pub const HUT_HUE_STEP: f32 = 0.17;
	pub const HUT_R_BASE: f32 = 0.32;
	pub const HUT_R_AMP: f32 = 0.18;
	pub const HUT_G_BASE: f32 = 0.24;
	pub const HUT_G_AMP: f32 = 0.14;
	pub const HUT_G_PHASE: f32 = 1.2;
	pub const HUT_B_BASE: f32 = 0.16;
	pub const HUT_B_AMP: f32 = 0.10;
	pub const HUT_B_FREQ: f32 = 0.7;
	pub const HUT_ROUGH_BASE: f32 = 0.65;
	pub const HUT_ROUGH_STEP: f32 = 0.08;
	pub const HUT_METAL_PERIOD: u32 = 11;
	pub const HUT_METAL_VAL: f32 = 0.45;
	pub const HUT_KINDS: u32 = 4;
	pub const TORUS_MAJOR: f32 = 1.3;
	pub const TORUS_MINOR: f32 = 0.38;
	pub const TORUS_SEGS: u32 = 40;
	pub const TORUS_RINGS: u32 = 28;
	pub const DOME_RADIUS: f32 = 1.15;
	pub const DOME_SEGS: u32 = 36;
	pub const DOME_RINGS: u32 = 26;
	pub const SILO_TOP_R: f32 = 0.8;
	pub const SILO_BOT_R: f32 = 1.0;
	pub const SILO_HEIGHT: f32 = 2.8;
	pub const SILO_SEGS: u32 = 40;
	pub const HULL_RADIUS: f32 = 0.6;
	pub const HULL_LENGTH: f32 = 2.0;
	pub const HULL_SEGS: u32 = 36;
	pub const HULL_RINGS: u32 = 20;

	pub const TREE_ASSETS: u32 = 24;
	pub const TREE_COPIES: u32 = 4;
	pub const TREE_COLS: u32 = 20;
	pub const TREE_COL_MID: f32 = 9.5;
	pub const TREE_X_STEP: f32 = 3.2;
	pub const TREE_BANK_Z: f32 = 12.0;
	pub const TREE_Z_STEP: f32 = 4.5;
	pub const TREE_Z_SHIFT: f32 = 8.0;
	pub const TREE_MEANDER_AMP: f32 = 3.0;
	pub const TREE_MIN_GROUND: f32 = 0.5;
	pub const TRUNK_LIFT_Y: f32 = 2.2;
	pub const CANOPY_LIFT_Y: f32 = 4.8;
	pub const BARK_R_BASE: f32 = 0.28;
	pub const BARK_R_MOD: u32 = 5;
	pub const BARK_R_STEP: f32 = 0.02;
	pub const BARK_G: f32 = 0.19;
	pub const BARK_B: f32 = 0.11;
	pub const BARK_ROUGHNESS: f32 = 0.92;
	pub const LEAF_R_BASE: f32 = 0.16;
	pub const LEAF_R_MOD: u32 = 4;
	pub const LEAF_R_STEP: f32 = 0.04;
	pub const LEAF_G_BASE: f32 = 0.36;
	pub const LEAF_G_MOD: u32 = 5;
	pub const LEAF_G_STEP: f32 = 0.05;
	pub const LEAF_B_BASE: f32 = 0.14;
	pub const LEAF_B_MOD: u32 = 3;
	pub const LEAF_B_STEP: f32 = 0.03;
	pub const LEAF_ALPHA: f32 = 0.85;
	pub const LEAF_ROUGHNESS: f32 = 0.78;
	pub const LEAF_CUTOFF: f32 = 0.5;
	pub const TRUNK_TOP_R: f32 = 0.22;
	pub const TRUNK_BOT_R: f32 = 0.34;
	pub const TRUNK_HEIGHT: f32 = 4.4;
	pub const TRUNK_SEGS: u32 = 24;
	pub const CANOPY_RADIUS: f32 = 1.8;
	pub const CANOPY_SEGS: u32 = 32;
	pub const CANOPY_RINGS: u32 = 22;

	pub const PROP_ASSETS: u32 = 25;
	pub const PROP_COPIES: u32 = 16;
	pub const PROP_COLS: u32 = 32;
	pub const PROP_COL_MID: f32 = 15.5;
	pub const PROP_X_STEP: f32 = 2.0;
	pub const PROP_BANK_Z: f32 = 8.5;
	pub const PROP_Z_STEP: f32 = 3.2;
	pub const PROP_Z_SHIFT: f32 = 6.0;
	pub const PROP_MIN_GROUND: f32 = 0.1;
	pub const PROP_R_BASE: f32 = 0.55;
	pub const PROP_R_MOD: u32 = 5;
	pub const PROP_R_STEP: f32 = 0.06;
	pub const PROP_G: f32 = 0.44;
	pub const PROP_B: f32 = 0.32;
	pub const PROP_ROUGHNESS: f32 = 0.7;
	pub const PROP_RAD_BASE: f32 = 0.025;
	pub const PROP_RAD_STEP: f32 = 0.012;
	pub const PROP_SEGS: u32 = 20;
	pub const PROP_RINGS: u32 = 14;

	pub const VILLAGER_COUNT: u32 = 16;
	pub const VILLAGER_ROW_LEN: u32 = 8;
	pub const VILLAGER_COL_MID: f32 = 3.5;
	pub const VILLAGER_X_STEP: f32 = 3.0;
	pub const VILLAGER_NEAR_Z: f32 = 8.5;
	pub const VILLAGER_FAR_Z: f32 = -11.5;
	pub const VILLAGER_MEANDER_AMP: f32 = 2.5;
	pub const VILLAGER_MIN_GROUND: f32 = 0.15;
}

#[cfg(not(target_arch = "wasm32"))]
use params::*;

/// Deterministic river-channel heightfield: river channel runs along X near Z = 0,
/// submerged to y = -2.2m, rising into village banks at |Z| > 10m.
#[cfg(not(target_arch = "wasm32"))]
fn terrain_height(pos_x: f32, pos_z: f32) -> f32 {
	let river_center = (pos_x * RIVER_FREQ).sin() * RIVER_AMP;
	let dist = (pos_z - river_center).abs();
	let channel = ((dist - CHANNEL_HALF_WIDTH) * CHANNEL_SLOPE).clamp(CHANNEL_MIN_Y, CHANNEL_MAX_Y);
	let ripple = RIPPLE_A_AMP * (pos_x * RIPPLE_A_X + pos_z * RIPPLE_A_Z).sin()
		+ RIPPLE_B_AMP * (pos_x * RIPPLE_B_X - pos_z * RIPPLE_B_Z).cos();
	channel + ripple
}

#[cfg(not(target_arch = "wasm32"))]
fn terrain_tile(
	start_x: f32,
	end_x: f32,
	start_z: f32,
	end_z: f32,
	segs: u32,
	mat: ProceduralMaterial,
) -> Asset {
	let vert_count = ((segs + 1) * (segs + 1)) as usize;
	let mut pos = Vec::with_capacity(vert_count);
	let mut normals = Vec::with_capacity(vert_count);
	let mut uvs = Vec::with_capacity(vert_count);
	let mut indices = Vec::with_capacity((segs * segs) as usize * INDICES_PER_QUAD);

	for row in 0..=segs {
		let row_frac = row as f32 / segs as f32;
		let pos_z = start_z + (end_z - start_z) * row_frac;

		for col in 0..=segs {
			let col_frac = col as f32 / segs as f32;
			let pos_x = start_x + (end_x - start_x) * col_frac;
			let pos_y = terrain_height(pos_x, pos_z);
			let grad_x = terrain_height(pos_x + TERRAIN_EPS, pos_z) - pos_y;
			let grad_z = terrain_height(pos_x, pos_z + TERRAIN_EPS) - pos_y;
			let normal = Vec3::new(-grad_x, TERRAIN_EPS, -grad_z).normalize_or_zero();

			pos.push(Vec3::new(pos_x, pos_y, pos_z));
			normals.push(normal);
			uvs.push(Vec2::new(
				col_frac * TERRAIN_UV_REPEAT,
				row_frac * TERRAIN_UV_REPEAT,
			));
		}
	}

	for row in 0..segs {
		for col in 0..segs {
			let first = row * (segs + 1) + col;
			let next = first + segs + 1;
			indices.extend([first, next, first + 1, first + 1, next, next + 1]);
		}
	}

	Asset::from_mesh_data("terrain_tile", &pos, &normals, &uvs, &indices, mat)
}

#[cfg(not(target_arch = "wasm32"))]
fn camera_op(frame: usize, panning: bool) -> Op {
	let angle = if panning {
		CAM_BASE_ANGLE + (frame as f32) * CAM_PAN_STEP
	} else {
		CAM_BASE_ANGLE
	};

	let eye = Vec3::new(
		angle.sin() * CAM_ORBIT_X,
		CAM_EYE_Y,
		CAM_BASE_Z + angle.cos() * CAM_ORBIT_Z,
	);
	let target = Vec3::new(angle.sin() * CAM_TARGET_X, CAM_TARGET_Y, CAM_TARGET_Z);
	let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y);
	let rot = glam::Quat::from_mat3(&glam::Mat3::from_mat4(view).transpose());

	Op::SetCamera {
		transform: Transform::from_translation(eye.x, eye.y, eye.z).with_rotation(rot.to_array()),
		fov_y: CAM_FOV_Y,
		near: CAM_NEAR,
		far: CAM_FAR,
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn build_water() -> Water {
	Water::default()
		.quality(Quality::Full)
		.reflection(Reflection::Planar)
		.optics(Optics::TIDAL_CREEK)
		.interactions(Vec2::ZERO, WATER_INTERACTION_SPAN, |point| {
			terrain_height(point.x, point.y)
		})
}

#[cfg(not(target_arch = "wasm32"))]
struct SceneBuilder {
	assets: Vec<Arc<Asset>>,
	ops: Vec<Op>,
	next_node: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl SceneBuilder {
	fn new() -> Self {
		Self {
			assets: Vec::with_capacity(INITIAL_ASSET_CAP),
			ops: Vec::with_capacity(INITIAL_OP_CAP),
			next_node: 0,
		}
	}

	fn push_asset(&mut self, asset: Arc<Asset>) -> AssetId {
		let id = AssetId(self.assets.len() as u32);
		self.assets.push(asset);
		self.ops.push(Op::LoadAsset {
			asset: id,
			path: format!("village_{}.glb", id.0),
		});
		id
	}

	fn spawn(&mut self, asset: AssetId, transform: Transform) -> NodeId {
		let node = NodeId(self.next_node);
		self.next_node += 1;
		self.ops.push(Op::Spawn {
			node,
			asset: Some(asset),
			parent: None,
		});
		self.ops.push(Op::SetTransform { node, transform });
		node
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn add_terrain(builder: &mut SceneBuilder) {
	for tile_z in 0..TERRAIN_ROWS {
		for tile_x in 0..TERRAIN_COLS {
			let start_x = TERRAIN_START_X + (tile_x as f32) * TERRAIN_TILE_W;
			let start_z = TERRAIN_START_Z + (tile_z as f32) * TERRAIN_TILE_D;
			let tint = TERRAIN_TINT_STEP * ((tile_x + tile_z) as f32);
			let mat = ProceduralMaterial::new()
				.base_color([
					TERRAIN_BASE_R + tint,
					TERRAIN_BASE_G + tint * 0.5,
					TERRAIN_BASE_B,
					1.0,
				])
				.roughness(TERRAIN_ROUGHNESS)
				.tidal(true);
			let tile = Arc::new(terrain_tile(
				start_x,
				start_x + TERRAIN_TILE_W,
				start_z,
				start_z + TERRAIN_TILE_D,
				TERRAIN_SEGS,
				mat,
			));
			let aid = builder.push_asset(tile);
			builder.spawn(aid, Transform::IDENTITY);
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn add_boulders(builder: &mut SceneBuilder) {
	for idx_asset in 0..BOULDER_ASSETS {
		let shade =
			BOULDER_SHADE_BASE + (idx_asset % BOULDER_SHADE_MOD) as f32 * BOULDER_SHADE_STEP;
		let mat = ProceduralMaterial::new()
			.base_color([shade, shade * BOULDER_G_SCALE, shade * BOULDER_B_SCALE, 1.0])
			.roughness(BOULDER_ROUGHNESS);
		let mesh = boulder_mesh(idx_asset, mat);
		let aid = builder.push_asset(mesh);

		for copy in 0..BOULDER_COPIES {
			let idx = idx_asset * BOULDER_COPIES + copy;
			let pos_x = ((idx % BOULDER_COLS) as f32 - BOULDER_COL_MID) * BOULDER_SPACING;
			let pos_z = ((idx / BOULDER_COLS) as f32 - BOULDER_ROW_MID) * BOULDER_SPACING
				+ (pos_x * RIVER_FREQ).sin() * BOULDER_MEANDER_AMP;
			let pos_y = terrain_height(pos_x, pos_z).min(BOULDER_MAX_Y) - BOULDER_SINK_Y;
			builder.spawn(aid, Transform::from_translation(pos_x, pos_y, pos_z));
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn boulder_mesh(idx_asset: u32, mat: ProceduralMaterial) -> Arc<Asset> {
	if idx_asset.is_multiple_of(2) {
		let radius =
			BOULDER_SPHERE_R + (idx_asset % BOULDER_SPHERE_MOD) as f32 * BOULDER_SPHERE_STEP;
		return Arc::new(Asset::sphere(radius, BOULDER_SEGS, BOULDER_RINGS, mat));
	}

	Arc::new(Asset::cylinder(
		PILING_TOP_R,
		PILING_BOT_R,
		PILING_HEIGHT,
		BOULDER_SEGS,
		mat,
	))
}

#[cfg(not(target_arch = "wasm32"))]
fn add_structures(builder: &mut SceneBuilder) {
	for idx_asset in 0..HUT_ASSETS {
		let hue = (idx_asset as f32) * HUT_HUE_STEP;
		let metallic = if idx_asset.is_multiple_of(HUT_METAL_PERIOD) {
			HUT_METAL_VAL
		} else {
			0.0
		};

		let mat = ProceduralMaterial::new()
			.base_color([
				HUT_R_BASE + HUT_R_AMP * hue.sin().abs(),
				HUT_G_BASE + HUT_G_AMP * (hue + HUT_G_PHASE).cos().abs(),
				HUT_B_BASE + HUT_B_AMP * (hue * HUT_B_FREQ).sin().abs(),
				1.0,
			])
			.roughness(HUT_ROUGH_BASE + (idx_asset % HUT_KINDS) as f32 * HUT_ROUGH_STEP)
			.metallic(metallic);
		let aid = builder.push_asset(hut_mesh(idx_asset, mat));
		let side_sign = if idx_asset.is_multiple_of(2) {
			-1.0
		} else {
			1.0
		};

		for copy in 0..HUT_COPIES {
			let idx = idx_asset * HUT_COPIES + copy;
			let pos_x = ((idx % HUT_COLS) as f32 - HUT_COL_MID) * HUT_SPACING;
			let row = (idx / HUT_COLS) as f32;
			let pos_z = side_sign * (HUT_BANK_Z + row * HUT_SPACING) - HUT_Z_SHIFT
				+ (pos_x * RIVER_FREQ).sin() * HUT_MEANDER_AMP;
			let ground = terrain_height(pos_x, pos_z).max(HUT_MIN_GROUND);
			let transform = Transform::from_translation(pos_x, ground + HUT_LIFT_Y, pos_z)
				.with_yaw((idx as f32) * HUT_YAW_STEP);
			builder.spawn(aid, transform);
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn hut_mesh(idx_asset: u32, mat: ProceduralMaterial) -> Arc<Asset> {
	match idx_asset % HUT_KINDS {
		0 => Arc::new(Asset::torus(
			TORUS_MAJOR,
			TORUS_MINOR,
			TORUS_SEGS,
			TORUS_RINGS,
			mat,
		)),
		1 => Arc::new(Asset::sphere(DOME_RADIUS, DOME_SEGS, DOME_RINGS, mat)),
		2 => Arc::new(Asset::cylinder(
			SILO_TOP_R,
			SILO_BOT_R,
			SILO_HEIGHT,
			SILO_SEGS,
			mat,
		)),
		_ => Arc::new(Asset::capsule(
			HULL_RADIUS,
			HULL_LENGTH,
			HULL_SEGS,
			HULL_RINGS,
			mat,
		)),
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn add_foliage(builder: &mut SceneBuilder) {
	for idx_asset in 0..TREE_ASSETS {
		let bark = ProceduralMaterial::new()
			.base_color([
				BARK_R_BASE + (idx_asset % BARK_R_MOD) as f32 * BARK_R_STEP,
				BARK_G,
				BARK_B,
				1.0,
			])
			.roughness(BARK_ROUGHNESS);
		let leaf = ProceduralMaterial::new()
			.base_color([
				LEAF_R_BASE + (idx_asset % LEAF_R_MOD) as f32 * LEAF_R_STEP,
				LEAF_G_BASE + (idx_asset % LEAF_G_MOD) as f32 * LEAF_G_STEP,
				LEAF_B_BASE + (idx_asset % LEAF_B_MOD) as f32 * LEAF_B_STEP,
				LEAF_ALPHA,
			])
			.roughness(LEAF_ROUGHNESS)
			.double_sided(true)
			.alpha_mask(LEAF_CUTOFF);

		let trunk = Arc::new(Asset::cylinder(
			TRUNK_TOP_R,
			TRUNK_BOT_R,
			TRUNK_HEIGHT,
			TRUNK_SEGS,
			bark,
		));
		let canopy = Arc::new(Asset::sphere(
			CANOPY_RADIUS,
			CANOPY_SEGS,
			CANOPY_RINGS,
			leaf,
		));
		let trunk_aid = builder.push_asset(trunk);
		let canopy_aid = builder.push_asset(canopy);

		for copy in 0..TREE_COPIES {
			let idx = idx_asset * TREE_COPIES + copy;
			let side_sign = if idx.is_multiple_of(2) { -1.0 } else { 1.0 };
			let pos_x = ((idx % TREE_COLS) as f32 - TREE_COL_MID) * TREE_X_STEP;
			let pos_z = side_sign * (TREE_BANK_Z + (idx / TREE_COLS) as f32 * TREE_Z_STEP)
				- TREE_Z_SHIFT
				+ (pos_x * RIVER_FREQ).sin() * TREE_MEANDER_AMP;
			let pos_y = terrain_height(pos_x, pos_z).max(TREE_MIN_GROUND);
			builder.spawn(
				trunk_aid,
				Transform::from_translation(pos_x, pos_y + TRUNK_LIFT_Y, pos_z),
			);
			builder.spawn(
				canopy_aid,
				Transform::from_translation(pos_x, pos_y + CANOPY_LIFT_Y, pos_z),
			);
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn add_props_and_villagers(builder: &mut SceneBuilder, character: &Arc<Asset>) {
	for idx_asset in 0..PROP_ASSETS {
		let mat = ProceduralMaterial::new()
			.base_color([
				PROP_R_BASE - (idx_asset % PROP_R_MOD) as f32 * PROP_R_STEP,
				PROP_G,
				PROP_B,
				1.0,
			])
			.roughness(PROP_ROUGHNESS);
		let radius = PROP_RAD_BASE + (idx_asset % PROP_R_MOD) as f32 * PROP_RAD_STEP;
		let aid = builder.push_asset(Arc::new(Asset::sphere(radius, PROP_SEGS, PROP_RINGS, mat)));

		for copy in 0..PROP_COPIES {
			let idx = idx_asset * PROP_COPIES + copy;
			let side_sign = if idx.is_multiple_of(2) { -1.0 } else { 1.0 };
			let pos_x = ((idx % PROP_COLS) as f32 - PROP_COL_MID) * PROP_X_STEP;
			let pos_z =
				side_sign * (PROP_BANK_Z + (idx / PROP_COLS) as f32 * PROP_Z_STEP) - PROP_Z_SHIFT;
			let pos_y = terrain_height(pos_x, pos_z).max(PROP_MIN_GROUND) + radius;
			builder.spawn(aid, Transform::from_translation(pos_x, pos_y, pos_z));
		}
	}

	let char_aid = builder.push_asset(Arc::clone(character));

	for idx in 0..VILLAGER_COUNT {
		let pos_x = ((idx % VILLAGER_ROW_LEN) as f32 - VILLAGER_COL_MID) * VILLAGER_X_STEP;
		let base_z = if idx < VILLAGER_ROW_LEN {
			VILLAGER_NEAR_Z
		} else {
			VILLAGER_FAR_Z
		};

		let pos_z = base_z + (pos_x * RIVER_FREQ).sin() * VILLAGER_MEANDER_AMP;
		let pos_y = terrain_height(pos_x, pos_z).max(VILLAGER_MIN_GROUND);
		let node = builder.spawn(char_aid, Transform::from_translation(pos_x, pos_y, pos_z));
		builder.ops.push(Op::Play {
			node,
			play: Play::new("sway").phase((idx as f32) / (VILLAGER_COUNT as f32)),
		});
	}
}

/// Builds a realistic heavy outdoor water village (~1.7M main-view triangles,
/// ~180 draw calls, ~3M+ shadow triangles across 4 CSM cascades).
#[cfg(not(target_arch = "wasm32"))]
fn build_village_world(character: &Arc<Asset>, contact_shadows: bool) -> World {
	let mut builder = SceneBuilder::new();
	add_terrain(&mut builder);
	add_boulders(&mut builder);
	add_structures(&mut builder);
	add_foliage(&mut builder);
	add_props_and_villagers(&mut builder, character);

	let mut post = PostProcessConfig {
		hdr: true,
		tonemap: ToneMapper::AcesFitted,
		anti_aliasing: AntiAliasing::OverTime,
		contact_shadows: contact_shadows.then(ContactShadows::natural),
		..PostProcessConfig::default()
	};
	post.bloom.enabled = true;

	builder.ops.extend([
		camera_op(0, false),
		Op::SetSky(Some(Sky::default())),
		Op::SetBackdrop(Backdrop::Sky),
		Op::SetShadows(ShadowConfig {
			enabled: true,
			cascades: SHADOW_CASCADES,
			resolution: SHADOW_RES,
			max_distance: SHADOW_MAX_DIST,
			..ShadowConfig::default()
		}),
		Op::SetPostProcess(post),
	]);

	let mut world = World::with_limits(SceneLimits {
		nodes: params::MAX_NODES,
		assets: params::MAX_ASSETS,
	});
	world.apply(builder.ops);
	world.take_loads();

	for (idx, asset) in builder.assets.into_iter().enumerate() {
		world.asset_loaded(AssetId(idx as u32), Ok(asset));
	}

	world.take_events();
	world.advance(0.0);
	world
}

#[cfg(not(target_arch = "wasm32"))]
fn fnv1a(bytes: &[u8]) -> u64 {
	bytes.iter().fold(FNV_OFFSET_BASIS, |hash, byte| {
		(hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
	})
}

#[cfg(not(target_arch = "wasm32"))]
fn median(values: &mut [f64]) -> f64 {
	if values.is_empty() {
		return 0.0;
	}

	values.sort_by(f64::total_cmp);
	values[values.len() / 2]
}

#[cfg(not(target_arch = "wasm32"))]
fn step_frame(
	renderer: &mut Renderer,
	water: &mut Water,
	target: &RenderTarget<'_>,
	frame: usize,
	panning: bool,
) -> FrameStats {
	if panning {
		renderer.world_mut().apply([camera_op(frame, true)]);
	}

	water.advance(FRAME_DT);
	renderer.advance(FRAME_DT);
	renderer.render_with_water(target, water).unwrap()
}

#[cfg(not(target_arch = "wasm32"))]
struct TimingSamples {
	gpu_frame_ms: Vec<f64>,
	pass_samples: BTreeMap<String, Vec<f64>>,
	pass_order: Vec<String>,
}

/// Collects warm-clock deferred GPU frame and per-pass timestamp samples.
#[cfg(not(target_arch = "wasm32"))]
fn collect_gpu_timings(
	gpu: &Gpu,
	renderer: &mut Renderer,
	water: &mut Water,
	target: &RenderTarget<'_>,
	frame: &mut usize,
	panning: bool,
	stats: &mut FrameStats,
) -> TimingSamples {
	let mut samples = TimingSamples {
		gpu_frame_ms: Vec::with_capacity(TIMED_SAMPLES),
		pass_samples: BTreeMap::new(),
		pass_order: Vec::new(),
	};

	if !renderer.set_gpu_timing(true) {
		return samples;
	}

	let mut last_frame = 0_u64;

	for _ in 0..MAX_TIMED_BATCHES {
		if samples.gpu_frame_ms.len() >= TIMED_SAMPLES {
			break;
		}

		for _ in 0..TIMED_BATCH {
			*stats = step_frame(renderer, water, target, *frame, panning);
			*frame += 1;
		}

		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

		let Some(time) = renderer.gpu_time().filter(|time| time.frame != last_frame) else {
			continue;
		};

		last_frame = time.frame;
		samples
			.gpu_frame_ms
			.push(time.duration.as_secs_f64() * MS_PER_SEC);
		record_pass_timings(&mut samples, &renderer.last_frame_profile().gpu_timings);
	}

	renderer.set_gpu_timing(false);
	samples
}

#[cfg(not(target_arch = "wasm32"))]
fn record_pass_timings(samples: &mut TimingSamples, gpu_timings: &[PassTiming]) {
	for timing in gpu_timings {
		if !samples.pass_samples.contains_key(&timing.name) {
			samples.pass_order.push(timing.name.clone());
		}

		samples
			.pass_samples
			.entry(timing.name.clone())
			.or_default()
			.push(timing.duration_ms);
	}
}

/// Measures steady-state CPU prep time and heap allocations per frame.
#[cfg(not(target_arch = "wasm32"))]
fn measure_cpu(
	gpu: &Gpu,
	renderer: &mut Renderer,
	water: &mut Water,
	target: &RenderTarget<'_>,
	frame: &mut usize,
	panning: bool,
	stats: &mut FrameStats,
) -> (f64, usize, usize) {
	let mut cpu_us = Vec::with_capacity(CPU_SAMPLES);
	let mut allocs_list = Vec::with_capacity(CPU_SAMPLES);
	let mut bytes_list = Vec::with_capacity(CPU_SAMPLES);

	for _ in 0..CPU_SAMPLES {
		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		let start = Instant::now();
		let (frame_stats, allocs, bytes) =
			counted::measure(|| step_frame(renderer, water, target, *frame, panning));
		*stats = frame_stats;
		*frame += 1;
		cpu_us.push(start.elapsed().as_secs_f64() * US_PER_SEC);
		allocs_list.push(allocs as f64);
		bytes_list.push(bytes as f64);
	}

	(
		median(&mut cpu_us),
		median(&mut allocs_list) as usize,
		median(&mut bytes_list) as usize,
	)
}

/// Measures sustained back-to-back GPU frame time across warm-clock bursts.
#[cfg(not(target_arch = "wasm32"))]
fn measure_sustained(
	gpu: &Gpu,
	renderer: &mut Renderer,
	water: &mut Water,
	target: &RenderTarget<'_>,
	frame: &mut usize,
	panning: bool,
	stats: &mut FrameStats,
) -> f64 {
	let mut sust_runs = Vec::with_capacity(SUSTAINED_RUNS);

	for _ in 0..SUSTAINED_RUNS {
		for _ in 0..CLOCK_WARM_FRAMES {
			step_frame(renderer, water, target, *frame, panning);
			*frame += 1;
		}

		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		let start = Instant::now();

		for _ in 0..SUSTAINED_FRAMES {
			*stats = step_frame(renderer, water, target, *frame, panning);
			*frame += 1;
		}

		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
		sust_runs.push(start.elapsed().as_secs_f64() * MS_PER_SEC / SUSTAINED_FRAMES as f64);
	}

	median(&mut sust_runs)
}

#[cfg(not(target_arch = "wasm32"))]
fn print_pass_breakdown(timings: &mut TimingSamples, gpu_med: f64) {
	let mut pass_sum_ms = 0.0;

	for name in &timings.pass_order {
		if let Some(samples) = timings.pass_samples.get_mut(name) {
			let med = median(samples);
			pass_sum_ms += med;
			println!(
				"    {name:<26} {:7.3} ms ({:7.1} us)",
				med,
				med * MS_PER_SEC
			);
		}
	}

	println!(
		"    {:<26} {:7.3} ms (sum of passes; TBDR overlapped frame={gpu_med:.3} ms)",
		"PASS_SUM", pass_sum_ms
	);
}

#[cfg(not(target_arch = "wasm32"))]
struct CaseSpec<'a> {
	label: &'a str,
	width: u32,
	height: u32,
	panning: bool,
	contact_shadows: bool,
}

/// Runs warmup, pixel hash capture, CPU/GPU/sustained profiling, and prints results.
#[cfg(not(target_arch = "wasm32"))]
fn measure_case(gpu: &Gpu, spec: &CaseSpec<'_>, character: &Arc<Asset>) {
	let world = build_village_world(character, spec.contact_shadows);
	let mut renderer = Renderer::with_world(gpu, world);
	let mut water = build_water();
	let texture = renderer.offscreen(spec.width, spec.height).unwrap();
	let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let target = RenderTarget::new(
		&view,
		wgpu::TextureFormat::Rgba8Unorm,
		spec.width,
		spec.height,
	);

	let mut frame = 0_usize;
	let mut stats = FrameStats::default();

	for _ in 0..WARMUP_FRAMES {
		stats = step_frame(&mut renderer, &mut water, &target, frame, spec.panning);
		frame += 1;
		let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
	}

	let pixels = renderer.read_back(&texture).unwrap();
	let hash = fnv1a(&pixels);

	if let Ok(dir) = std::env::var("LEPTOSKIT_3D_DUMP_DIR") {
		let _ = std::fs::create_dir_all(&dir);
		let path = format!("{dir}/{}_{}x{}.rgba", spec.label, spec.width, spec.height);
		let _ = std::fs::write(&path, &pixels);
	}

	let (cpu_med, alloc_med, bytes_med) = measure_cpu(
		gpu,
		&mut renderer,
		&mut water,
		&target,
		&mut frame,
		spec.panning,
		&mut stats,
	);

	for _ in 0..CLOCK_WARM_FRAMES {
		step_frame(&mut renderer, &mut water, &target, frame, spec.panning);
		frame += 1;
	}

	let mut timings = collect_gpu_timings(
		gpu,
		&mut renderer,
		&mut water,
		&target,
		&mut frame,
		spec.panning,
		&mut stats,
	);
	let gpu_med = median(&mut timings.gpu_frame_ms);
	let sust_med = measure_sustained(
		gpu,
		&mut renderer,
		&mut water,
		&target,
		&mut frame,
		spec.panning,
		&mut stats,
	);

	println!(
		"{:<28} {}x{}  sust={sust_med:6.2}ms  gpu={gpu_med:6.2}ms  cpu={cpu_med:6.1}us  allocs={alloc_med:4} ({bytes_med:7} B)  draws={:3} inst={:4} tri={:7} sh_draws={:3} sh_tri={:7} sh_maps={} hash={hash:016x}",
		spec.label,
		spec.width,
		spec.height,
		stats.draws,
		stats.instances,
		stats.triangles,
		stats.shadow_draws,
		stats.shadow_triangles,
		stats.shadow_maps,
	);
	print_pass_breakdown(&mut timings, gpu_med);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
	let filter = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));

	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(error) => {
			eprintln!("skipping: {error}");
			return;
		}
	};

	println!("village bench on {}", gpu.adapter().get_info().name);
	let character = Arc::new(Asset::from_slice(&fixture::character(CHAR_SEGMENTS)).unwrap());
	let cases = [
		("pan_water_csm", true, false),
		("still_anim_water_csm", false, false),
		("pan_water_contact", true, true),
	];

	for (width, height) in RESOLUTIONS {
		for (label, panning, contact_shadows) in cases {
			let full = format!("{label}_{width}x{height}");
			let skipped = filter
				.as_deref()
				.is_some_and(|wanted| !full.contains(wanted));

			if skipped {
				continue;
			}

			let spec = CaseSpec {
				label,
				width,
				height,
				panning,
				contact_shadows,
			};
			measure_case(&gpu, &spec, &character);
		}
	}
}
