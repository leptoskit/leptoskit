//! Exact 4×4 block deduplication across mip levels for UASTC compression.
//!
//! Because UASTC without RDO compresses each 4×4 pixel block independently,
//! repeated blocks (clamped pole bands, vertically constant visibility ramps)
//! can be packed once, compressed and transcoded once, and scattered back into
//! their mip-level slots with bit-identical output.

const BLOCK_DIM: usize = 4;
const RGBA_BYTES: usize = 4;
const BLOCK_ROW_BYTES: usize = BLOCK_DIM * RGBA_BYTES;
const BLOCK_BYTES: usize = BLOCK_DIM * BLOCK_ROW_BYTES;
const EMPTY_SLOT: u32 = u32::MAX;
const MIN_TABLE_BLOCKS: usize = 16;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

pub enum MipPixels<'a> {
	/// Full `width * height * 4` RGBA8 image bytes.
	Full {
		width: usize,
		height: usize,
		rgba: &'a [u8],
	},
	/// Vertically constant image: one `width * 4` row repeated `height` times.
	RowConstant {
		width: usize,
		height: usize,
		row_rgba: &'a [u8],
	},
}

pub enum LevelBlockMap {
	Full(Vec<u32>),
	RepeatRow { row: Vec<u32>, block_rows: usize },
}

pub struct DedupBlocks {
	pub unique: Vec<[u8; BLOCK_BYTES]>,
	pub level_maps: Vec<LevelBlockMap>,
}

struct BlockTable {
	unique: Vec<[u8; BLOCK_BYTES]>,
	slots: Vec<u32>,
	mask: usize,
}

impl BlockTable {
	fn with_capacity(total_blocks: usize) -> Self {
		let capacity = (total_blocks.max(MIN_TABLE_BLOCKS) * 2).next_power_of_two();

		Self {
			unique: Vec::with_capacity(total_blocks),
			slots: vec![EMPTY_SLOT; capacity],
			mask: capacity - 1,
		}
	}

	fn insert(&mut self, block: [u8; BLOCK_BYTES]) -> u32 {
		let mut slot = (fnv1a_64(&block) as usize) & self.mask;

		loop {
			let entry = self.slots[slot];

			if entry == EMPTY_SLOT {
				let id = self.unique.len() as u32;
				self.unique.push(block);
				self.slots[slot] = id;

				return id;
			}

			if self.unique[entry as usize] == block {
				return entry;
			}

			slot = (slot + 1) & self.mask;
		}
	}
}

#[inline]
fn fnv1a_64(bytes: &[u8; BLOCK_BYTES]) -> u64 {
	let mut hash = FNV_OFFSET_BASIS;

	for chunk in bytes.as_chunks::<8>().0 {
		hash ^= u64::from_ne_bytes(*chunk);
		hash = hash.wrapping_mul(FNV_PRIME);
	}

	hash
}

fn extract_block_full(
	rgba: &[u8],
	width: usize,
	height: usize,
	block_x: usize,
	block_y: usize,
) -> [u8; BLOCK_BYTES] {
	let mut block = [0_u8; BLOCK_BYTES];
	let base_x = block_x * BLOCK_DIM;
	let base_y = block_y * BLOCK_DIM;

	if base_x + BLOCK_DIM <= width && base_y + BLOCK_DIM <= height {
		for row in 0..BLOCK_DIM {
			let src = ((base_y + row) * width + base_x) * RGBA_BYTES;
			let dst = row * BLOCK_ROW_BYTES;
			block[dst..dst + BLOCK_ROW_BYTES].copy_from_slice(&rgba[src..src + BLOCK_ROW_BYTES]);
		}

		return block;
	}

	for row in 0..BLOCK_DIM {
		let sample_y = (base_y + row).min(height - 1);

		for col in 0..BLOCK_DIM {
			let sample_x = (base_x + col).min(width - 1);
			let src = (sample_y * width + sample_x) * RGBA_BYTES;
			let dst = (row * BLOCK_DIM + col) * RGBA_BYTES;
			block[dst..dst + RGBA_BYTES].copy_from_slice(&rgba[src..src + RGBA_BYTES]);
		}
	}

	block
}

fn extract_block_row_constant(row_rgba: &[u8], width: usize, block_x: usize) -> [u8; BLOCK_BYTES] {
	let mut row_bytes = [0_u8; BLOCK_ROW_BYTES];
	let base_x = block_x * BLOCK_DIM;

	if base_x + BLOCK_DIM <= width {
		let src = block_x * BLOCK_ROW_BYTES;
		row_bytes.copy_from_slice(&row_rgba[src..src + BLOCK_ROW_BYTES]);
	} else {
		for col in 0..BLOCK_DIM {
			let sample_x = (base_x + col).min(width - 1);
			let src = sample_x * RGBA_BYTES;
			let dst = col * RGBA_BYTES;
			row_bytes[dst..dst + RGBA_BYTES].copy_from_slice(&row_rgba[src..src + RGBA_BYTES]);
		}
	}

	let mut block = [0_u8; BLOCK_BYTES];

	for row in 0..BLOCK_DIM {
		let dst = row * BLOCK_ROW_BYTES;
		block[dst..dst + BLOCK_ROW_BYTES].copy_from_slice(&row_bytes);
	}

	block
}

fn deduplicate_full_level(
	table: &mut BlockTable,
	width: usize,
	height: usize,
	rgba: &[u8],
) -> LevelBlockMap {
	let width_blocks = width.div_ceil(BLOCK_DIM);
	let height_blocks = height.div_ceil(BLOCK_DIM);
	let mut indices = Vec::with_capacity(width_blocks * height_blocks);

	for block_y in 0..height_blocks {
		for block_x in 0..width_blocks {
			let block = extract_block_full(rgba, width, height, block_x, block_y);
			indices.push(table.insert(block));
		}
	}

	LevelBlockMap::Full(indices)
}

fn deduplicate_row_level(
	table: &mut BlockTable,
	width: usize,
	height: usize,
	row_rgba: &[u8],
) -> LevelBlockMap {
	let width_blocks = width.div_ceil(BLOCK_DIM);
	let block_rows = height.div_ceil(BLOCK_DIM);
	let mut row = Vec::with_capacity(width_blocks);

	for block_x in 0..width_blocks {
		let block = extract_block_row_constant(row_rgba, width, block_x);
		row.push(table.insert(block));
	}

	LevelBlockMap::RepeatRow { row, block_rows }
}

/// Deduplicates all 4×4 blocks across every mip level into one unique list.
pub fn deduplicate_blocks(mips: &[MipPixels<'_>]) -> DedupBlocks {
	let total_blocks: usize = mips
		.iter()
		.map(|mip| match *mip {
			MipPixels::Full { width, height, .. } => {
				width.div_ceil(BLOCK_DIM) * height.div_ceil(BLOCK_DIM)
			}
			MipPixels::RowConstant { width, .. } => width.div_ceil(BLOCK_DIM),
		})
		.sum();

	let mut table = BlockTable::with_capacity(total_blocks);
	let mut level_maps = Vec::with_capacity(mips.len());

	for mip in mips {
		let map = match *mip {
			MipPixels::Full {
				width,
				height,
				rgba,
			} => deduplicate_full_level(&mut table, width, height, rgba),
			MipPixels::RowConstant {
				width,
				height,
				row_rgba,
			} => deduplicate_row_level(&mut table, width, height, row_rgba),
		};
		level_maps.push(map);
	}

	DedupBlocks {
		unique: table.unique,
		level_maps,
	}
}
