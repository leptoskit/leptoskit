//! Exact UV-space tiled triangle rasterizer and OpenGL tangent-space normal codec.
//!
//! Low-poly triangles are binned into cache-sized `32 × 32` tiles in ascending face index
//! order, ensuring deterministic tie-breaking and zero full-frame float G-buffer memory.
use crate::kernel::Mesh;
use glam::{Vec2, Vec3};

/// Side length of one rasterization and baking tile in texels.
pub const TILE_SIDE: usize = 32;
/// Flat OpenGL tangent-space normal `(0, 0, 1)` encoded as `RGB8`.
pub const FLAT_NORMAL: [u8; 3] = [128, 128, 255];
/// Tiny barycentric epsilon guaranteeing shared UV edges never crack between triangles.
const EDGE_EPS: f64 = 1e-7;
/// Minimum UV double-area magnitude for a non-degenerate UV triangle.
const MIN_UV_AREA2: f64 = 1e-18;

/// Interpolated low-poly surface frame at a covered texel centre.
#[derive(Clone, Copy)]
pub struct TexelFrame {
	pub pos: Vec3,
	pub normal: Vec3,
	pub tangent: Vec3,
	pub bitangent: Vec3,
	/// Positive when strictly inside a triangle, zero when covered via shared-edge epsilon.
	pub strict: bool,
}

/// CSR tile binning of low-poly UV triangles.
pub struct TileGrid {
	pub size: [usize; 2],
	pub tiles_x: usize,
	pub tiles_y: usize,
	pub offsets: Vec<usize>,
	pub faces: Vec<u32>,
	pub degenerate_uv_faces: usize,
	pub out_of_bounds_uv_faces: usize,
}

struct FaceBounds {
	left: usize,
	right: usize,
	top: usize,
	bottom: usize,
}

fn face_tile_bounds(uvs: [[f32; 2]; 3], [width, height]: [usize; 2]) -> Option<FaceBounds> {
	let u_min = uvs[0][0].min(uvs[1][0]).min(uvs[2][0]);
	let u_max = uvs[0][0].max(uvs[1][0]).max(uvs[2][0]);
	let v_min = uvs[0][1].min(uvs[1][1]).min(uvs[2][1]);
	let v_max = uvs[0][1].max(uvs[1][1]).max(uvs[2][1]);

	if u_max < 0. || u_min > 1. || v_max < 0. || v_min > 1. {
		return None;
	}

	let max_col = width as isize - 1;
	let max_row = height as isize - 1;
	let col_min = ((u_min.max(0.) * width as f32).floor() as isize).clamp(0, max_col);
	let col_max = ((u_max.min(1.) * width as f32).ceil() as isize - 1).clamp(0, max_col);
	let row_min = ((v_min.max(0.) * height as f32).floor() as isize).clamp(0, max_row);
	let row_max = ((v_max.min(1.) * height as f32).ceil() as isize - 1).clamp(0, max_row);

	Some(FaceBounds {
		left: (col_min as usize) / TILE_SIDE,
		right: (col_max as usize) / TILE_SIDE,
		top: (row_min as usize) / TILE_SIDE,
		bottom: (row_max as usize) / TILE_SIDE,
	})
}

fn uv_double_area(uvs: [[f32; 2]; 3]) -> f64 {
	let [first, second, third] = uvs.map(|[tex_u, tex_v]| [f64::from(tex_u), f64::from(tex_v)]);
	(second[0] - first[0]) * (third[1] - first[1]) - (second[1] - first[1]) * (third[0] - first[0])
}

fn count_face_tiles(bounds: &FaceBounds, tiles_x: usize, counts: &mut [usize]) {
	for tile_y in bounds.top..=bounds.bottom {
		for tile_x in bounds.left..=bounds.right {
			counts[tile_y * tiles_x + tile_x] += 1;
		}
	}
}

fn scatter_face_tiles(
	face_idx: u32,
	bounds: &FaceBounds,
	tiles_x: usize,
	cursors: &mut [usize],
	faces: &mut [u32],
) {
	for tile_y in bounds.top..=bounds.bottom {
		for tile_x in bounds.left..=bounds.right {
			let tile = tile_y * tiles_x + tile_x;
			faces[cursors[tile]] = face_idx;
			cursors[tile] += 1;
		}
	}
}

impl TileGrid {
	/// Bins all valid low-poly UV faces into `TILE_SIDE × TILE_SIDE` tiles in face order.
	pub fn build(mesh: &Mesh, size: [usize; 2]) -> Self {
		let tiles_x = size[0].div_ceil(TILE_SIDE);
		let tiles_y = size[1].div_ceil(TILE_SIDE);
		let tile_count = tiles_x * tiles_y;
		let mut counts = vec![0_usize; tile_count];
		let mut valid_bounds: Vec<(u32, FaceBounds)> = Vec::with_capacity(mesh.faces.len());
		let mut degenerate_uv_faces = 0;
		let mut out_of_bounds_uv_faces = 0;

		for (face_idx, face) in mesh.faces.iter().enumerate() {
			let uvs = face.map(|corner| corner.uv);

			if uv_double_area(uvs).abs() <= MIN_UV_AREA2 {
				degenerate_uv_faces += 1;
				continue;
			}

			let Some(bounds) = face_tile_bounds(uvs, size) else {
				out_of_bounds_uv_faces += 1;
				continue;
			};

			count_face_tiles(&bounds, tiles_x, &mut counts);
			valid_bounds.push((face_idx as u32, bounds));
		}

		let mut offsets = vec![0_usize; tile_count + 1];

		for tile in 0..tile_count {
			offsets[tile + 1] = offsets[tile] + counts[tile];
		}

		let mut faces = vec![0_u32; offsets[tile_count]];
		let mut cursors = offsets[..tile_count].to_vec();

		for (face_idx, bounds) in &valid_bounds {
			scatter_face_tiles(*face_idx, bounds, tiles_x, &mut cursors, &mut faces);
		}

		Self {
			size,
			tiles_x,
			tiles_y,
			offsets,
			faces,
			degenerate_uv_faces,
			out_of_bounds_uv_faces,
		}
	}

	pub const fn tile_count(&self) -> usize {
		self.tiles_x * self.tiles_y
	}

	pub fn tile_rect(&self, tile: usize) -> [usize; 4] {
		let tile_x = tile % self.tiles_x;
		let tile_y = tile / self.tiles_x;
		let left = tile_x * TILE_SIDE;
		let top = tile_y * TILE_SIDE;
		let right = (left + TILE_SIDE).min(self.size[0]);
		let bottom = (top + TILE_SIDE).min(self.size[1]);
		[left, top, right, bottom]
	}

	pub fn tile_faces(&self, tile: usize) -> &[u32] {
		&self.faces[self.offsets[tile]..self.offsets[tile + 1]]
	}
}

/// Interpolates position and orthonormal OpenGL tangent frame `(T, B, N)` at barycentric weights.
fn interpolate_frame(mesh: &Mesh, face_idx: usize, weights: [f32; 3], strict: bool) -> TexelFrame {
	let face = &mesh.faces[face_idx];
	let [weight_a, weight_b, weight_c] = weights;
	let pos = mesh.points[face[0].point] * weight_a
		+ mesh.points[face[1].point] * weight_b
		+ mesh.points[face[2].point] * weight_c;
	let raw_normal = mesh.normals[face[0].point] * weight_a
		+ mesh.normals[face[1].point] * weight_b
		+ mesh.normals[face[2].point] * weight_c;
	let normal = raw_normal.normalize_or_zero();

	let corner_t = |slot: usize| Vec3::from_slice(&face[slot].tangent[..3]);
	let corner_b =
		|slot: usize| mesh.normals[face[slot].point].cross(corner_t(slot)) * face[slot].tangent[3];
	let raw_tangent = corner_t(0) * weight_a + corner_t(1) * weight_b + corner_t(2) * weight_c;
	let raw_bitangent = corner_b(0) * weight_a + corner_b(1) * weight_b + corner_b(2) * weight_c;

	let ortho_t = (raw_tangent - normal * normal.dot(raw_tangent)).normalize_or_zero();
	let tangent = if ortho_t.length_squared() > 0. {
		ortho_t
	} else {
		normal.any_orthonormal_vector()
	};

	let sign = if normal.cross(tangent).dot(raw_bitangent) < 0. {
		-1.
	} else {
		1.
	};
	let bitangent = normal.cross(tangent) * sign;

	TexelFrame {
		pos,
		normal,
		tangent,
		bitangent,
		strict,
	}
}

struct FaceRaster<'a> {
	mesh: &'a Mesh,
	face_idx: usize,
	rect: [usize; 4],
	size: [usize; 2],
}

fn rasterize_face(ctx: &FaceRaster<'_>, slots: &mut [Option<TexelFrame>]) {
	let face = &ctx.mesh.faces[ctx.face_idx];
	let uvs = face.map(|corner| corner.uv);
	let area2 = uv_double_area(uvs);

	if area2.abs() <= MIN_UV_AREA2 {
		return;
	}

	let [left, top, right, bottom] = ctx.rect;
	let tile_width = right - left;
	let inv_area2 = 1. / area2;
	let [tri_a, tri_b, tri_c] = uvs.map(|[tex_u, tex_v]| [f64::from(tex_u), f64::from(tex_v)]);
	let u_min = tri_a[0].min(tri_b[0]).min(tri_c[0]);
	let u_max = tri_a[0].max(tri_b[0]).max(tri_c[0]);
	let v_min = tri_a[1].min(tri_b[1]).min(tri_c[1]);
	let v_max = tri_a[1].max(tri_b[1]).max(tri_c[1]);

	let col_start = ((u_min * ctx.size[0] as f64).floor() as isize)
		.clamp(left as isize, right as isize) as usize;
	let col_end = ((u_max * ctx.size[0] as f64).ceil() as isize)
		.clamp(left as isize, right as isize) as usize;
	let row_start = ((v_min * ctx.size[1] as f64).floor() as isize)
		.clamp(top as isize, bottom as isize) as usize;
	let row_end = ((v_max * ctx.size[1] as f64).ceil() as isize)
		.clamp(top as isize, bottom as isize) as usize;
	let inv_w = 1. / ctx.size[0] as f64;
	let inv_h = 1. / ctx.size[1] as f64;

	for row in row_start..row_end {
		let tex_v = (row as f64 + 0.5) * inv_h;

		for col in col_start..col_end {
			let tex_u = (col as f64 + 0.5) * inv_w;
			let bary_a = ((tri_b[0] - tex_u) * (tri_c[1] - tex_v)
				- (tri_b[1] - tex_v) * (tri_c[0] - tex_u))
				* inv_area2;
			let bary_b = ((tri_c[0] - tex_u) * (tri_a[1] - tex_v)
				- (tri_c[1] - tex_v) * (tri_a[0] - tex_u))
				* inv_area2;
			let bary_c = 1. - bary_a - bary_b;
			let slot = &mut slots[(row - top) * tile_width + (col - left)];

			write_texel_slot(ctx.mesh, ctx.face_idx, [bary_a, bary_b, bary_c], slot);
		}
	}
}

fn write_texel_slot(mesh: &Mesh, face_idx: usize, bary: [f64; 3], slot: &mut Option<TexelFrame>) {
	let min_weight = bary[0].min(bary[1]).min(bary[2]);

	if min_weight < -EDGE_EPS {
		return;
	}

	let strict = min_weight >= 0.;

	if slot.is_some_and(|prev| prev.strict || !strict) {
		return;
	}

	let clamped = bary.map(|weight| weight.max(0.));
	let sum = clamped[0] + clamped[1] + clamped[2];
	let weights = clamped.map(|weight| (weight / sum) as f32);
	*slot = Some(interpolate_frame(mesh, face_idx, weights, strict));
}

/// Rasterizes one tile's UV triangles into `slots` (`(right - left) * (bottom - top)`).
pub fn rasterize_tile(mesh: &Mesh, grid: &TileGrid, tile: usize, slots: &mut [Option<TexelFrame>]) {
	slots.fill(None);
	let rect = grid.tile_rect(tile);

	for &face_idx in grid.tile_faces(tile) {
		let ctx = FaceRaster {
			mesh,
			face_idx: face_idx as usize,
			rect,
			size: grid.size,
		};
		rasterize_face(&ctx, slots);
	}
}

/// Encodes a world-space unit normal into OpenGL tangent-space `RGB8`.
pub fn encode_tangent_normal(world_normal: Vec3, frame: &TexelFrame) -> [u8; 3] {
	let tangent_space = Vec3::new(
		world_normal.dot(frame.tangent),
		world_normal.dot(frame.bitangent),
		world_normal.dot(frame.normal),
	)
	.normalize_or_zero();

	if tangent_space.length_squared() == 0. {
		return FLAT_NORMAL;
	}

	tangent_space
		.to_array()
		.map(|channel| ((0.5 * channel + 0.5).clamp(0., 1.) * 255.).round_ties_even() as u8)
}

/// Decodes an OpenGL tangent-space `RGB8` texel back to a unit tangent-space vector.
pub fn decode_tangent_normal(rgb: [u8; 3]) -> Vec3 {
	Vec3::from_array(rgb.map(|byte| 2. * (f32::from(byte) / 255.) - 1.)).normalize_or_zero()
}

/// Reconstructs the world-space normal from an encoded `RGB8` tangent-space texel.
pub fn reconstruct_world_normal(rgb: [u8; 3], frame: &TexelFrame) -> Vec3 {
	let tangent_space = decode_tangent_normal(rgb);
	(frame.tangent * tangent_space.x
		+ frame.bitangent * tangent_space.y
		+ frame.normal * tangent_space.z)
		.normalize_or_zero()
}

/// Angle in degrees between two unit vectors, computed deterministically with `libm`.
pub fn angle_deg(first: Vec3, second: Vec3) -> f64 {
	let cos_angle =
		f64::from(first.normalize_or_zero().dot(second.normalize_or_zero())).clamp(-1., 1.);
	libm::acos(cos_angle).to_degrees()
}

/// Checks whether a UV coordinate lies in `[0, 1]^2`.
pub fn uv_in_unit_square(uv: Vec2) -> bool {
	(0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y)
}
