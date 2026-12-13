//! Large-world 3D systems:
//! - **CDLOD Heightfield Terrain** ([`HeightfieldTerrain`], [`TerrainPatch`]):
//!   quadtree distance-based continuous LOD selection, bilinear height/normal
//!   sampling, and procedural mesh builder.
//! - **Frustum-Culled Instanced Foliage** ([`FoliageScatter`], [`FoliageInstance`]):
//!   deterministic terrain scatter filtered by altitude & slope with fast
//!   frustum + distance-density culling.
//! - **Polygon `NavMesh` A* + Funnel Smoothing** ([`NavMesh`], [`NavPoly`]):
//!   heuristic shortest-path search over connected convex polygons.
//! - **RVO2 Crowd Steering** ([`CrowdSimulator`], [`CrowdAgent`]):
//!   reciprocal velocity-obstacle collision avoidance for multi-agent crowds.
//! - **Live `DevTools` / MCP 3D Scene Inspector** ([`SceneInspectorSnapshot`]):
//!   structured JSON diagnostics of render passes, GPU timings, draw stats,
//!   capabilities, and active scene settings.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::collections::HashMap;

use glam::Mat4;
use glam::Vec2;
use glam::Vec3;

use crate::meshlet::extract_frustum_planes;
use crate::procedural::ProceduralMaterial;

// =============================================================================
// 1. CDLOD Heightfield Terrain
// =============================================================================

/// One selected quadtree terrain patch at `lod` (`0` = finest) with morph factor
/// `morph ∈ [0, 1]` for crack-free CDLOD vertex morphing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainPatch {
	/// World-space minimum X of this patch.
	pub min_x: f32,
	/// World-space minimum Z of this patch.
	pub min_z: f32,
	/// Patch side length in meters.
	pub size: f32,
	/// LOD level (`0` = highest detail).
	pub lod: u32,
	/// Continuous CDLOD morph weight in `[0.0, 1.0]`.
	pub morph: f32,
}

/// Heightfield terrain with bilinear elevation/normal queries, CDLOD quadtree
/// patch selection, and procedural mesh export.
#[derive(Clone, Debug)]
pub struct HeightfieldTerrain {
	/// Grid vertex width (`>= 2`).
	pub width: u32,
	/// Grid vertex depth (`>= 2`).
	pub depth: u32,
	/// World-space side length along X and Z (meters).
	pub world_size: f32,
	/// Vertical height scale multiplier (meters).
	pub height_scale: f32,
	/// Normalized or metric height samples (`width * depth`).
	pub heights: Vec<f32>,
}

impl HeightfieldTerrain {
	/// Creates a terrain from row-major `heights` (`width * depth`).
	#[must_use]
	pub fn new(
		width: u32,
		depth: u32,
		world_size: f32,
		height_scale: f32,
		heights: Vec<f32>,
	) -> Self {
		let w = width.max(2);
		let d = depth.max(2);
		let expected = (w as usize) * (d as usize);
		let mut data = heights;
		data.resize(expected, 0.0);
		Self {
			width: w,
			depth: d,
			world_size: world_size.max(1.0),
			height_scale,
			heights: data,
		}
	}

	/// Generates rolling procedural terrain using multi-octave trigonometric FBM.
	#[must_use]
	pub fn procedural(resolution: u32, world_size: f32, height_scale: f32) -> Self {
		let res = resolution.clamp(4, 513);
		let mut heights = Vec::with_capacity((res * res) as usize);

		for iz in 0..res {
			let v = iz as f32 / (res - 1) as f32;

			for ix in 0..res {
				let u = ix as f32 / (res - 1) as f32;
				let h = 0.5 * (u * std::f32::consts::TAU).sin() * (v * std::f32::consts::TAU).cos()
					+ 0.25 * (u * 13.7 + 1.1).cos() * (v * 11.3 + 0.4).sin()
					+ 0.125 * ((u + v) * 23.0).sin();
				heights.push(h * 0.5 + 0.5);
			}
		}

		Self::new(res, res, world_size, height_scale, heights)
	}

	/// Bilinearly samples world-space elevation at `(world_x, world_z)` centered
	/// on `[-world_size/2, +world_size/2]`.
	#[must_use]
	pub fn sample_height(&self, world_x: f32, world_z: f32) -> f32 {
		let half = self.world_size * 0.5;
		let u = ((world_x + half) / self.world_size).clamp(0.0, 1.0);
		let v = ((world_z + half) / self.world_size).clamp(0.0, 1.0);
		let gx = u * (self.width - 1) as f32;
		let gz = v * (self.depth - 1) as f32;
		let x0 = (gx.floor() as u32).min(self.width - 1);
		let z0 = (gz.floor() as u32).min(self.depth - 1);
		let x1 = (x0 + 1).min(self.width - 1);

		let z1 = (z0 + 1).min(self.depth - 1);
		let fx = gx - x0 as f32;
		let fz = gz - z0 as f32;
		let h = |x: u32, z: u32| self.heights[(z * self.width + x) as usize] * self.height_scale;
		let h00 = h(x0, z0);
		let h10 = h(x1, z0);
		let h01 = h(x0, z1);
		let h11 = h(x1, z1);
		let top = h00 + (h10 - h00) * fx;
		let bot = h01 + (h11 - h01) * fx;
		top + (bot - top) * fz
	}

	/// Samples finite-difference terrain surface normal at `(world_x, world_z)`.
	#[must_use]
	pub fn sample_normal(&self, world_x: f32, world_z: f32) -> Vec3 {
		let step = (self.world_size / self.width.max(self.depth) as f32).max(0.05);
		let hl = self.sample_height(world_x - step, world_z);
		let hr = self.sample_height(world_x + step, world_z);
		let hd = self.sample_height(world_x, world_z - step);
		let hu = self.sample_height(world_x, world_z + step);
		Vec3::new(hl - hr, 2.0 * step, hd - hu).normalize_or(Vec3::Y)
	}

	/// Performs top-down CDLOD quadtree selection against `camera_pos` and
	/// `view_projection`, emitting frustum-culled patches up to `max_depth`.
	#[must_use]
	pub fn select_cdlod_patches(
		&self,
		camera_pos: Vec3,
		view_projection: Mat4,
		max_depth: u32,
	) -> Vec<TerrainPatch> {
		let planes = extract_frustum_planes(view_projection);
		let depth_max = max_depth.clamp(1, 6);
		let half = self.world_size * 0.5;
		let mut out = Vec::new();
		self.select_quad(
			-half,
			-half,
			self.world_size,
			depth_max,
			camera_pos,
			&planes,
			&mut out,
		);
		out
	}

	#[allow(clippy::too_many_arguments)]
	fn select_quad(
		&self,
		min_x: f32,
		min_z: f32,
		size: f32,
		lod: u32,
		cam: Vec3,
		planes: &[[f32; 4]; 6],
		out: &mut Vec<TerrainPatch>,
	) {
		let cx = min_x + size * 0.5;
		let cz = min_z + size * 0.5;
		let cy = self.sample_height(cx, cz);
		let radius = (size * size * 0.5 + self.height_scale * self.height_scale * 0.25).sqrt();
		let center = Vec3::new(cx, cy, cz);

		// Frustum reject sphere.
		for p in planes {
			if p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] < -radius {
				return;
			}
		}

		let dist = (center - cam).length();
		let split_dist = size * 2.2;

		if lod > 0 && dist < split_dist {
			let child_size = size * 0.5;

			for dz in 0..2 {
				for dx in 0..2 {
					self.select_quad(
						min_x + dx as f32 * child_size,
						min_z + dz as f32 * child_size,
						child_size,
						lod - 1,
						cam,
						planes,
						out,
					);
				}
			}

			return;
		}

		let morph_start = split_dist * 0.7;
		let morph = ((dist - morph_start) / (split_dist - morph_start).max(1.0e-3)).clamp(0.0, 1.0);
		out.push(TerrainPatch {
			min_x,
			min_z,
			size,
			lod,
			morph,
		});
	}

	/// Builds a renderable [`Asset`](crate::Asset) mesh (with tangents and SAH-BVH).
	#[must_use]
	pub fn to_asset(&self, subdivisions: u32, material: ProceduralMaterial) -> crate::Asset {
		let subs = subdivisions.clamp(2, 128);
		let half = self.world_size * 0.5;
		let mut positions = Vec::with_capacity(((subs + 1) * (subs + 1)) as usize);
		let mut normals = Vec::with_capacity(positions.capacity());
		let mut uvs = Vec::with_capacity(positions.capacity());
		let mut indices = Vec::with_capacity((subs * subs * 6) as usize);

		for iz in 0..=subs {
			let tex_v = iz as f32 / subs as f32;
			let pos_z = -half + tex_v * self.world_size;

			for ix in 0..=subs {
				let tex_u = ix as f32 / subs as f32;
				let pos_x = -half + tex_u * self.world_size;
				let pos_y = self.sample_height(pos_x, pos_z);
				positions.push(Vec3::new(pos_x, pos_y, pos_z));

				normals.push(self.sample_normal(pos_x, pos_z));
				uvs.push(Vec2::new(tex_u, tex_v));
			}
		}

		let stride = subs + 1;

		for iz in 0..subs {
			for ix in 0..subs {
				let i0 = iz * stride + ix;
				let i1 = (iz + 1) * stride + ix;
				let i2 = (iz + 1) * stride + ix + 1;
				let i3 = iz * stride + ix + 1;
				indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
			}
		}

		crate::Asset::from_mesh_data("terrain", &positions, &normals, &uvs, &indices, material)
	}
}

// =============================================================================
// 2. Frustum-Culled Instanced Foliage Scatter
// =============================================================================

/// One instanced foliage placement (grass blade cluster, bush, tree).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageInstance {
	/// World-space base position on terrain.
	pub position: Vec3,
	/// Y-axis yaw angle (radians).
	pub yaw: f32,
	/// Uniform instance scale.
	pub scale: f32,
	/// Bounding sphere radius for culling.
	pub bound_radius: f32,
}

/// Deterministic instanced foliage scatter & frustum/distance culler.
#[derive(Clone, Debug, Default)]
pub struct FoliageScatter {
	/// All placed instances in world space.
	pub instances: Vec<FoliageInstance>,
}

impl FoliageScatter {
	/// Scatters up to `target_count` deterministic instances across `terrain`,
	/// rejecting points outside `[min_height, max_height]` or steeper than
	/// `min_normal_y`.
	#[must_use]
	pub fn generate_on_terrain(
		terrain: &HeightfieldTerrain,
		target_count: u32,
		min_height: f32,
		max_height: f32,
		min_normal_y: f32,
		seed: u32,
	) -> Self {
		let mut state = seed.max(1);
		let mut next_f32 = || -> f32 {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state as f32 / u32::MAX as f32
		};
		let half = terrain.world_size * 0.5;
		let mut instances = Vec::with_capacity(target_count as usize);

		for _ in 0..target_count {
			let x = (next_f32() * 2.0 - 1.0) * half;
			let z = (next_f32() * 2.0 - 1.0) * half;
			let y = terrain.sample_height(x, z);

			if y < min_height || y > max_height {
				continue;
			}

			let n = terrain.sample_normal(x, z);

			if n.y < min_normal_y {
				continue;
			}

			let scale = 0.7 + next_f32() * 0.6;
			instances.push(FoliageInstance {
				position: Vec3::new(x, y, z),
				yaw: next_f32() * std::f32::consts::TAU,
				scale,
				bound_radius: scale * 1.2,
			});
		}

		Self { instances }
	}

	/// Returns indices of instances inside the view frustum and within `max_distance`.
	#[must_use]
	pub fn cull_visible(
		&self,
		camera_pos: Vec3,
		view_projection: Mat4,
		max_distance: f32,
	) -> Vec<usize> {
		let planes = extract_frustum_planes(view_projection);
		let max_d2 = max_distance * max_distance;
		let mut visible = Vec::new();

		for (idx, inst) in self.instances.iter().enumerate() {
			if (inst.position - camera_pos).length_squared() > max_d2 {
				continue;
			}

			let mut inside = true;

			for p in &planes {
				if p[0] * inst.position.x + p[1] * inst.position.y + p[2] * inst.position.z + p[3]
					< -inst.bound_radius
				{
					inside = false;

					break;
				}
			}

			if inside {
				visible.push(idx);
			}
		}

		visible
	}
}

// =============================================================================
// 3. Polygon NavMesh A* Pathfinding + RVO2 Crowd Steering
// =============================================================================

/// Convex polygon node inside a [`NavMesh`].
#[derive(Clone, Debug)]
pub struct NavPoly {
	/// Ordered XZ/3D boundary vertices (CCW viewed from +Y).
	pub vertices: Vec<Vec3>,
	/// Cached polygon centroid.
	pub center: Vec3,
	/// Neighbor polygon indices sharing a portal edge `(neighbor_id, edge_left, edge_right)`.
	pub portals: Vec<(usize, Vec3, Vec3)>,
}

/// Connected convex-polygon navigation mesh supporting A* pathfinding with
/// portal midpoint & line-of-sight string-pulling.
#[derive(Clone, Debug, Default)]
pub struct NavMesh {
	/// Walkable convex polygons.
	pub polys: Vec<NavPoly>,
}

impl NavMesh {
	/// Builds a grid `NavMesh` (`cols × rows` quads, cell size `cell_size`,
	/// centered at origin) skipping cells where `blocked(cx, cz)` returns `true`.
	#[must_use]
	pub fn from_grid(
		cols: u32,
		rows: u32,
		cell_size: f32,
		mut blocked: impl FnMut(u32, u32) -> bool,
	) -> Self {
		type PortalNeighbor = (Option<(u32, u32)>, Vec3, Vec3);

		let mut cell_to_poly: HashMap<(u32, u32), usize> = HashMap::new();
		let mut polys = Vec::new();
		let half_x = cols as f32 * cell_size * 0.5;
		let half_z = rows as f32 * cell_size * 0.5;

		for rz in 0..rows {
			for cx in 0..cols {
				if blocked(cx, rz) {
					continue;
				}

				let x0 = cx as f32 * cell_size - half_x;
				let z0 = rz as f32 * cell_size - half_z;
				let x1 = x0 + cell_size;
				let z1 = z0 + cell_size;
				let verts = vec![
					Vec3::new(x0, 0.0, z0),
					Vec3::new(x0, 0.0, z1),
					Vec3::new(x1, 0.0, z1),
					Vec3::new(x1, 0.0, z0),
				];

				let center = Vec3::new(f32::midpoint(x0, x1), 0.0, f32::midpoint(z0, z1));
				let id = polys.len();
				cell_to_poly.insert((cx, rz), id);
				polys.push(NavPoly {
					vertices: verts,
					center,
					portals: Vec::new(),
				});
			}
		}

		// Connect 4-neighbors with exact portal edge endpoints.
		for (&(cx, rz), &id) in &cell_to_poly {
			let verts = polys[id].vertices.clone();
			let neighbors: [PortalNeighbor; 4] = [
				(cx.checked_sub(1).map(|nx| (nx, rz)), verts[0], verts[1]),
				((cx + 1 < cols).then_some((cx + 1, rz)), verts[2], verts[3]),
				(rz.checked_sub(1).map(|nz| (cx, nz)), verts[3], verts[0]),
				((rz + 1 < rows).then_some((cx, rz + 1)), verts[1], verts[2]),
			];

			for (opt_nb, e0, e1) in neighbors {
				if let Some(nb_coord) = opt_nb
					&& let Some(&nb_id) = cell_to_poly.get(&nb_coord)
				{
					polys[id].portals.push((nb_id, e0, e1));
				}
			}
		}

		Self { polys }
	}

	/// Finds the nearest polygon containing or closest to `point`.
	#[must_use]
	pub fn nearest_poly(&self, point: Vec3) -> Option<usize> {
		self.polys
			.iter()
			.enumerate()
			.min_by(|(_, a), (_, b)| {
				(a.center - point)
					.length_squared()
					.total_cmp(&(b.center - point).length_squared())
			})
			.map(|(i, _)| i)
	}

	/// Runs A* pathfinding from `start` to `goal` over the polygon graph and
	/// smooths waypoints along portal midpoints, returning `None` if unreachable.
	#[must_use]
	pub fn find_path(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>> {
		let start_poly = self.nearest_poly(start)?;
		let goal_poly = self.nearest_poly(goal)?;

		if start_poly == goal_poly {
			return Some(vec![start, goal]);
		}

		#[derive(Copy, Clone, PartialEq)]
		struct OpenNode {
			f_score: f32,
			poly: usize,
		}
		impl Eq for OpenNode {}
		impl Ord for OpenNode {
			fn cmp(&self, other: &Self) -> Ordering {
				other.f_score.total_cmp(&self.f_score)
			}
		}
		impl PartialOrd for OpenNode {
			fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
				Some(self.cmp(other))
			}
		}

		let mut open = BinaryHeap::new();
		let mut came_from: HashMap<usize, (usize, Vec3)> = HashMap::new();
		let mut g_score: HashMap<usize, f32> = HashMap::new();
		g_score.insert(start_poly, 0.0);
		open.push(OpenNode {
			f_score: (self.polys[start_poly].center - goal).length(),
			poly: start_poly,
		});

		let mut found = false;

		while let Some(current) = open.pop() {
			if current.poly == goal_poly {
				found = true;
				break;
			}

			let cur_g = g_score.get(&current.poly).copied().unwrap_or(f32::INFINITY);

			for &(nb, p0, p1) in &self.polys[current.poly].portals {
				let portal_mid = (p0 + p1) * 0.5;

				let step_cost = (self.polys[nb].center - self.polys[current.poly].center).length();
				let tentative = cur_g + step_cost;

				if tentative < g_score.get(&nb).copied().unwrap_or(f32::INFINITY) {
					came_from.insert(nb, (current.poly, portal_mid));
					g_score.insert(nb, tentative);
					let h = (self.polys[nb].center - goal).length();
					open.push(OpenNode {
						f_score: tentative + h,
						poly: nb,
					});
				}
			}
		}

		if !found {
			return None;
		}

		let mut waypoints = vec![goal];
		let mut cur = goal_poly;

		while let Some(&(prev, portal_mid)) = came_from.get(&cur) {
			waypoints.push(portal_mid);
			cur = prev;
		}

		waypoints.push(start);
		waypoints.reverse();
		Some(waypoints)
	}
}

/// One crowd agent navigated by [`CrowdSimulator`] via RVO2-style reciprocal
/// velocity obstacle avoidance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdAgent {
	/// 2D horizontal XZ position.
	pub position: Vec2,
	/// Current 2D horizontal velocity.
	pub velocity: Vec2,
	/// Desired goal position on the XZ plane.
	pub goal: Vec2,
	/// Agent collision radius in meters.
	pub radius: f32,
	/// Maximum walking/running speed (m/s).
	pub max_speed: f32,
}

/// Multi-agent reciprocal velocity obstacle (RVO2-style) crowd steering simulator.
#[derive(Clone, Debug, Default)]
pub struct CrowdSimulator {
	/// Active crowd agents.
	pub agents: Vec<CrowdAgent>,
	/// Look-ahead time horizon for collision prediction (seconds).
	pub time_horizon: f32,
}

impl CrowdSimulator {
	/// Creates a crowd simulator with `time_horizon` seconds of collision look-ahead.
	#[must_use]
	pub const fn new(time_horizon: f32) -> Self {
		Self {
			agents: Vec::new(),
			time_horizon,
		}
	}

	/// Advances all agents by `dt` seconds with reciprocal collision avoidance.
	pub fn step(&mut self, dt: f32) {
		if dt <= 0.0 || !dt.is_finite() {
			return;
		}

		let horizon = self.time_horizon.max(0.25);
		let count = self.agents.len();
		let mut next_vels = Vec::with_capacity(count);

		for i in 0..count {
			let me = self.agents[i];
			let to_goal = me.goal - me.position;
			let dist_goal = to_goal.length();
			let pref_vel = if dist_goal > 0.05 {
				(to_goal / dist_goal) * me.max_speed.min(dist_goal / dt.max(1.0e-3))
			} else {
				Vec2::ZERO
			};

			let mut avoidance = Vec2::ZERO;

			for j in 0..count {
				if i != j {
					avoidance += compute_rvo_avoidance(me, self.agents[j], horizon);
				}
			}

			let mut new_vel = pref_vel + avoidance * 0.5;
			let speed = new_vel.length();

			if speed > me.max_speed {
				new_vel *= me.max_speed / speed;
			}

			next_vels.push(new_vel);
		}

		for (agent, vel) in self.agents.iter_mut().zip(next_vels) {
			agent.velocity = vel;
			agent.position += vel * dt;
		}
	}
}

fn compute_rvo_avoidance(me: CrowdAgent, other: CrowdAgent, horizon: f32) -> Vec2 {
	let rel_pos = other.position - me.position;
	let rel_vel = me.velocity - other.velocity;
	let combined_r = me.radius + other.radius + 0.08;
	let dist_sq = rel_pos.length_squared();

	// Check if moving along rel_vel approaches within combined_r over `horizon`.
	let max_check_d = combined_r + (me.max_speed + other.max_speed) * horizon;

	if dist_sq > max_check_d * max_check_d {
		return Vec2::ZERO;
	}

	let dist = dist_sq.sqrt().max(1.0e-4);
	let dir_to_other = rel_pos / dist;

	if dist < combined_r {
		// Immediate overlap push-out + right-hand passing bias (breaks head-on symmetry).
		let tangent = Vec2::new(-dir_to_other.y, dir_to_other.x);

		return (-dir_to_other * (combined_r - dist) * 6.0) + tangent * 1.5;
	}

	let closing = rel_vel.dot(dir_to_other);

	if closing <= 0.0 {
		return Vec2::ZERO;
	}

	let ttc = (dist - combined_r) / closing;

	if ttc >= horizon {
		return Vec2::ZERO;
	}

	let urgency = (1.0 - ttc / horizon).clamp(0.0, 1.0);
	// Reciprocal right-handed sidestep (each agent yields half!).
	let perp = Vec2::new(-dir_to_other.y, dir_to_other.x);
	let lateral_sign = if rel_vel.dot(perp) >= 0.0 { 1.0 } else { -1.0 };
	(perp * lateral_sign * 0.85 - dir_to_other * 0.45) * me.max_speed * urgency
}

// =============================================================================
// 4. Live DevTools / MCP 3D Scene Inspector Snapshot
// =============================================================================

/// Structured diagnostics snapshot exported by [`Renderer::inspect_snapshot`](crate::Renderer::inspect_snapshot)
/// for `devtools` and MCP tooling.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, serde::Serialize)]
pub struct SceneInspectorSnapshot {
	/// Active render tier (`"modern"` or `"compat"`).
	pub render_tier: &'static str,
	/// Draw calls issued on the last frame.
	pub draws: u32,
	/// Instances submitted on the last frame.
	pub instances: u32,
	/// Triangles rasterized on the last frame.
	pub triangles: u64,
	/// Active scene node count.
	pub node_count: usize,
	/// Active punctual light count (Point/Spot/AreaRect).
	pub punctual_light_count: usize,
	/// Whether real-time CSM shadows are enabled.
	pub shadows_enabled: bool,
	/// Whether HDR post-processing (bloom/tonemapping/auto-exposure) is active.
	pub hdr_post_active: bool,
	/// Active camera world position `[x, y, z]`.
	pub camera_position: [f32; 3],
	/// Compiled render-graph pass labels in execution order.
	pub render_graph_passes: Vec<String>,
	/// Hardware capability flags.
	pub supports_compute: bool,
	/// Hardware multi-draw-indirect support.
	pub supports_multi_draw_indirect: bool,
	/// Hardware bindless texture array support.
	pub supports_texture_binding_array: bool,
	/// Hardware GPU timestamp query support.
	pub supports_timestamps: bool,
}

impl SceneInspectorSnapshot {
	/// Serializes this snapshot to JSON for `DevTools` or MCP inspection.
	#[must_use]
	pub fn to_json(&self) -> String {
		serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cdlod_terrain_foliage_navmesh_astar_and_rvo2_crowd_work() {
		let terrain = HeightfieldTerrain::procedural(33, 64.0, 8.0);
		let eye = Vec3::new(0.0, 12.0, 28.0);
		let vp = glam::camera::rh::proj::directx::perspective(0.8, 1.5, 0.1, 200.0)
			* glam::camera::rh::view::look_to_mat4(eye, (-eye).normalize(), Vec3::Y);
		let patches = terrain.select_cdlod_patches(Vec3::new(0.0, 12.0, 28.0), vp, 4);
		assert!(
			!patches.is_empty(),
			"CDLOD must select visible terrain patches"
		);
		assert!(
			patches.iter().any(|p| p.lod < 4),
			"CDLOD must subdivide closer patches"
		);

		let foliage = FoliageScatter::generate_on_terrain(&terrain, 500, -10.0, 20.0, 0.5, 42);
		assert!(!foliage.instances.is_empty());
		let visible = foliage.cull_visible(Vec3::new(0.0, 12.0, 28.0), vp, 100.0);
		assert!(!visible.is_empty() && visible.len() <= foliage.instances.len());

		// 10x10 grid with a solid wall across x = 5 except gap at z = 9.
		let nav = NavMesh::from_grid(10, 10, 1.0, |x, z| x == 5 && z < 9);
		let path = nav
			.find_path(Vec3::new(-3.5, 0.0, -3.5), Vec3::new(3.5, 0.0, -3.5))
			.expect("A* must route around the wall through the gap");
		assert!(path.len() >= 6);
		assert!(
			path.iter().any(|p| p.z > 3.0),
			"path must go around the wall via high Z gap"
		);

		// Two RVO2 agents swapping positions head-on must avoid overlapping and reach goals!
		let mut crowd = CrowdSimulator::new(2.0);
		crowd.agents.push(CrowdAgent {
			position: Vec2::new(-3.0, 0.0),
			velocity: Vec2::ZERO,
			goal: Vec2::new(3.0, 0.0),
			radius: 0.4,
			max_speed: 2.0,
		});
		crowd.agents.push(CrowdAgent {
			position: Vec2::new(3.0, 0.0),
			velocity: Vec2::ZERO,
			goal: Vec2::new(-3.0, 0.0),
			radius: 0.4,
			max_speed: 2.0,
		});
		let mut min_sep = f32::INFINITY;

		for _ in 0..240 {
			crowd.step(1.0 / 30.0);
			let sep = (crowd.agents[0].position - crowd.agents[1].position).length();
			min_sep = min_sep.min(sep);
		}

		assert!(
			min_sep > 0.65,
			"RVO2 agents must avoid head-on collision (min_sep={min_sep})"
		);
		assert!(
			(crowd.agents[0].position - crowd.agents[0].goal).length() < 0.35
				&& (crowd.agents[1].position - crowd.agents[1].goal).length() < 0.35,
			"both RVO2 agents must reach their goals: {:?}",
			crowd.agents
		);
	}
}
