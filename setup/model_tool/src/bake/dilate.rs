//! Exact synchronous frontier edge dilatation (UV island gutter padding) for baked normal
//! and ambient-occlusion maps.
//!
//! Each pass dilates strictly from the previous filled frontier in fixed 8-neighbor order,
//! so the output is bit-for-bit deterministic and eliminates mipmap gutter seam bleeding.
use glam::Vec3;

const NEIGHBORS: [(isize, isize); 8] = [
	(-1, -1),
	(0, -1),
	(1, -1),
	(-1, 0),
	(1, 0),
	(-1, 1),
	(0, 1),
	(1, 1),
];

const EMPTY: u8 = 0;
const FILLED: u8 = 1;
const QUEUED: u8 = 2;
const FLAT_NORMAL: [u8; 3] = [128, 128, 255];

fn decode_normal(rgb: [u8; 3]) -> Vec3 {
	Vec3::from_array(rgb.map(|byte| 2. * (f32::from(byte) / 255.) - 1.))
}

fn encode_normal(normal: Vec3) -> [u8; 3] {
	let unit = normal.normalize_or_zero();

	if unit.length_squared() == 0. {
		return FLAT_NORMAL;
	}

	unit.to_array()
		.map(|channel| ((0.5 * channel + 0.5).clamp(0., 1.) * 255.).round_ties_even() as u8)
}

fn neighbor_indices(idx: usize, width: usize, height: usize) -> impl Iterator<Item = usize> {
	let base_x = (idx % width) as isize;
	let base_y = (idx / width) as isize;
	let (limit_x, limit_y) = (width as isize, height as isize);

	NEIGHBORS.into_iter().filter_map(move |(step_x, step_y)| {
		let col = base_x + step_x;
		let row = base_y + step_y;
		let inside = col >= 0 && col < limit_x && row >= 0 && row < limit_y;
		inside.then_some((row * limit_x + col) as usize)
	})
}

fn average_neighbors(
	idx: usize,
	size: [usize; 2],
	state: &[u8],
	normals: &[[u8; 3]],
	occlusion: &[u8],
) -> ([u8; 3], u8) {
	let [width, height] = size;
	let mut normal_sum = Vec3::ZERO;
	let mut occlusion_sum = 0_u32;
	let mut count = 0_u32;

	for neighbor in neighbor_indices(idx, width, height) {
		if state[neighbor] == FILLED {
			normal_sum += decode_normal(normals[neighbor]);
			occlusion_sum += u32::from(occlusion[neighbor]);
			count += 1;
		}
	}

	let occlusion_avg = if count > 0 {
		(f64::from(occlusion_sum) / f64::from(count)).round_ties_even() as u8
	} else {
		0
	};

	(encode_normal(normal_sum), occlusion_avg)
}

fn initial_frontier(state: &mut [u8], [width, height]: [usize; 2]) -> Vec<usize> {
	let mut frontier = Vec::new();

	for idx in 0..width * height {
		if state[idx] != EMPTY {
			continue;
		}

		if neighbor_indices(idx, width, height).any(|neighbor| state[neighbor] == FILLED) {
			state[idx] = QUEUED;
			frontier.push(idx);
		}
	}

	frontier
}

fn enqueue_next_frontier(
	written: &[(usize, [u8; 3], u8)],
	size: [usize; 2],
	state: &mut [u8],
	next_frontier: &mut Vec<usize>,
) {
	next_frontier.clear();

	for &(idx, ..) in written {
		for neighbor in neighbor_indices(idx, size[0], size[1]) {
			if state[neighbor] == EMPTY {
				state[neighbor] = QUEUED;
				next_frontier.push(neighbor);
			}
		}
	}
}

/// Dilates covered UV islands outward into uncovered gutter texels by `padding_px` layers
/// (Chebyshev distance) for both normal (`RGB8`) and AO (`L8`) maps.
///
/// Returns the total count of gutter texels filled.
pub fn dilate(
	normals: &mut [[u8; 3]],
	occlusion: &mut [u8],
	covered: &[bool],
	size: [usize; 2],
	padding_px: usize,
) -> usize {
	let total = size[0] * size[1];
	assert_eq!(normals.len(), total);
	assert_eq!(occlusion.len(), total);
	assert_eq!(covered.len(), total);

	if padding_px == 0 || total == 0 {
		return 0;
	}

	let mut state: Vec<u8> = covered
		.iter()
		.map(|&is_covered| if is_covered { FILLED } else { EMPTY })
		.collect();
	let mut frontier = initial_frontier(&mut state, size);
	let mut next_frontier = Vec::new();
	let mut layer_writes: Vec<(usize, [u8; 3], u8)> = Vec::new();
	let mut padded = 0_usize;

	for step in 0..padding_px {
		if frontier.is_empty() {
			break;
		}

		layer_writes.clear();
		layer_writes.extend(frontier.iter().map(|&idx| {
			let (normal, value) = average_neighbors(idx, size, &state, normals, occlusion);
			(idx, normal, value)
		}));

		for &(idx, normal, value) in &layer_writes {
			normals[idx] = normal;
			occlusion[idx] = value;
			state[idx] = FILLED;
		}

		padded += layer_writes.len();

		if step + 1 == padding_px {
			break;
		}

		enqueue_next_frontier(&layer_writes, size, &mut state, &mut next_frontier);
		std::mem::swap(&mut frontier, &mut next_frontier);
	}

	padded
}
