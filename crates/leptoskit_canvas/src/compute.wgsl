// Tier-1 RenderTier::Modern GPU Compute Vector Path Rasterizer.
//
// Two-stage tile-based analytic area-coverage rasterizer (zero CPU Lyon
// tessellation):
//   1. `cs_bin_tiles`: bins flattened directed path segments into 16×16 screen
//      tiles and accumulates exact full-height backdrop winding per tile.
//   2. `cs_raster_tiles`: evaluates exact analytic trapezoid area coverage
//      (256-level AA, NonZero and EvenOdd fill rules) per pixel in parallel
//      and composites directly into the output storage texture.

const TILE_SIZE: u32 = 16u;
const MAX_SEGS_PER_TILE: u32 = 256u;

struct ComputeParams {
	width: u32,
	height: u32,
	tiles_x: u32,
	tiles_y: u32,
	segment_count: u32,
	fill_rule: u32, // 0 = NonZero, 1 = EvenOdd
	clear_target: u32,
	_pad: u32,
	// Premultiplied RGBA fill colour.
	color: vec4<f32>,
};

struct Segment {
	p0: vec2<f32>,
	p1: vec2<f32>,
};

@group(0) @binding(0) var<uniform> params: ComputeParams;
@group(0) @binding(1) var<storage, read> segments: array<Segment>;
@group(0) @binding(2) var<storage, read_write> tile_counts: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> tile_backdrop: array<atomic<i32>>;
@group(0) @binding(4) var<storage, read_write> tile_segs: array<u32>;
@group(0) @binding(5) var output_tex: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(6) var prev_tex: texture_2d<f32>;

@compute @workgroup_size(64, 1, 1)
fn cs_bin_tiles(@builtin(global_invocation_id) gid: vec3<u32>) {
	let seg_idx = gid.x;
	if (seg_idx >= params.segment_count) {
		return;
	}
	let seg = segments[seg_idx];
	if (abs(seg.p1.y - seg.p0.y) < 1e-5) {
		return;
	}

	let dir = select(-1, 1, seg.p1.y > seg.p0.y);
	let ya = min(seg.p0.y, seg.p1.y);
	let yb = max(seg.p0.y, seg.p1.y);
	let x_lo = min(seg.p0.x, seg.p1.x);
	let x_hi = max(seg.p0.x, seg.p1.x);

	let max_h = f32(params.height);
	let max_w = f32(params.width);
	if (yb <= 0.0 || ya >= max_h || x_lo >= max_w) {
		return;
	}

	let ty0 = u32(clamp(floor(ya / f32(TILE_SIZE)), 0.0, f32(params.tiles_y - 1u)));
	let ty1 = u32(clamp(floor((yb - 1e-4) / f32(TILE_SIZE)), 0.0, f32(params.tiles_y - 1u)));
	let tx0 = u32(clamp(floor(max(x_lo, 0.0) / f32(TILE_SIZE)), 0.0, f32(params.tiles_x - 1u)));

	for (var ty = ty0; ty <= ty1; ty = ty + 1u) {
		let tile_y0 = f32(ty * TILE_SIZE);
		let tile_y1 = tile_y0 + f32(TILE_SIZE);
		let spans_full_row = ya <= tile_y0 && yb >= tile_y1;

		for (var tx = tx0; tx < params.tiles_x; tx = tx + 1u) {
			let tile_x0 = f32(tx * TILE_SIZE);
			let tile_idx = ty * params.tiles_x + tx;
			if (x_hi <= tile_x0 && spans_full_row) {
				atomicAdd(&tile_backdrop[tile_idx], dir);
			} else {
				let slot = atomicAdd(&tile_counts[tile_idx], 1u);
				if (slot < MAX_SEGS_PER_TILE) {
					tile_segs[tile_idx * MAX_SEGS_PER_TILE + slot] = seg_idx;
				}
			}
		}
	}
}

fn segment_pixel_winding(seg: Segment, px: f32, py: f32) -> f32 {
	let dy_full = seg.p1.y - seg.p0.y;
	if (abs(dy_full) < 1e-5) {
		return 0.0;
	}
	var dir: f32 = 1.0;
	var xa = seg.p0.x;
	var ya = seg.p0.y;
	var xb = seg.p1.x;
	var yb = seg.p1.y;
	if (dy_full < 0.0) {
		dir = -1.0;
		xa = seg.p1.x;
		ya = seg.p1.y;
		xb = seg.p0.x;
		yb = seg.p0.y;
	}

	let cy0 = clamp(ya, py, py + 1.0);
	let cy1 = clamp(yb, py, py + 1.0);
	let dy = cy1 - cy0;
	if (dy <= 0.0) {
		return 0.0;
	}

	let inv_slope = (xb - xa) / (yb - ya);
	let x_at_0 = xa + (cy0 - ya) * inv_slope;
	let x_at_1 = xa + (cy1 - ya) * inv_slope;
	let x_lo = min(x_at_0, x_at_1);
	let x_hi = max(x_at_0, x_at_1);

	var area: f32 = 0.0;
	if (x_hi <= px) {
		area = dy;
	} else if (x_lo >= px + 1.0) {
		area = 0.0;
	} else if (x_hi - x_lo < 1e-5) {
		area = dy * clamp(px + 1.0 - x_lo, 0.0, 1.0);
	} else {
		let span = x_hi - x_lo;
		let dy_per_dx = dy / span;
		let left_dx = max(px - x_lo, 0.0);
		let in_lo = max(x_lo, px);
		let in_hi = min(x_hi, px + 1.0);
		let in_dx = max(in_hi - in_lo, 0.0);
		let avg_h = (px + 1.0) - 0.5 * (in_lo + in_hi);
		area = (left_dx + in_dx * avg_h) * dy_per_dx;
	}
	return dir * area;
}

@compute @workgroup_size(16, 16, 1)
fn cs_raster_tiles(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
	if (gid.x >= params.width || gid.y >= params.height) {
		return;
	}

	let tile_idx = wid.y * params.tiles_x + wid.x;
	let seg_count = min(atomicLoad(&tile_counts[tile_idx]), MAX_SEGS_PER_TILE);
	var winding = f32(atomicLoad(&tile_backdrop[tile_idx]));

	let px = f32(gid.x);
	let py = f32(gid.y);
	let base = tile_idx * MAX_SEGS_PER_TILE;

	for (var i = 0u; i < seg_count; i = i + 1u) {
		let seg_idx = tile_segs[base + i];
		winding = winding + segment_pixel_winding(segments[seg_idx], px, py);
	}

	var cov: f32 = 0.0;
	if (params.fill_rule == 0u) {
		cov = clamp(abs(winding), 0.0, 1.0);
	} else {
		let aw = abs(winding);
		let m = aw - 2.0 * floor(aw * 0.5);
		cov = clamp(select(2.0 - m, m, m <= 1.0), 0.0, 1.0);
	}

	let src = params.color * cov;
	var dst = vec4<f32>(0.0);
	if (params.clear_target == 0u) {
		dst = textureLoad(prev_tex, vec2<i32>(i32(gid.x), i32(gid.y)), 0);
	}
	let out_col = src + dst * (1.0 - src.a);
	textureStore(output_tex, vec2<i32>(i32(gid.x), i32(gid.y)), clamp(out_col, vec4<f32>(0.0), vec4<f32>(1.0)));
}
