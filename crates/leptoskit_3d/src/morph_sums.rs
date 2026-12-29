//! Morph targets added up once a frame.
//!
//! The vertex shader adds a part's targets to every vertex it draws, one after
//! another, and again in every pass. For the 57 of a recorded face that is
//! most of what the face costs. A part with more than a few is added up here
//! instead, into one target which the shader reads like any other.

use std::collections::HashMap;
use std::ops::Range;

use crate::asset::Asset;
use crate::asset::MorphRange;
use crate::gpu::Gpu;
use crate::gpu::Shared;
use crate::upload::MORPH_WIDTH;
use crate::upload::pack_morph;

/// A part shaped by fewer targets than this reads its asset's own: adding them
/// up would take longer than it saves.
const FEWEST: usize = 4;

/// The most rows of [`MORPH_WIDTH`] vertices one frame adds up, which is two
/// million vertices in 32 MB. Parts past that read their asset's own targets.
const MOST_ROWS: u32 = 1024;

/// Spans of moved vertices closer than this are read as one.
const GAP: usize = 16;

/// The vertices each morph target of an asset moves. A target of a face moves
/// a small part of it, and the rest need not be read.
#[derive(Debug, Default)]
pub(crate) struct Moved {
	/// Spans of vertices for each target of a part, by [`MorphRange::base`].
	parts: HashMap<u32, Vec<Vec<Range<usize>>>>,
}

impl Moved {
	pub fn new(asset: &Asset) -> Self {
		let parts = asset
			.meshes
			.iter()
			.flat_map(|mesh| &mesh.primitives)
			.filter_map(|primitive| Some((primitive.morph?, primitive.vertex_count as usize)))
			.filter(|(range, _)| range.targets as usize >= FEWEST)
			.map(|(range, count)| {
				let targets = (0..range.targets as usize)
					.map(|target| spans(deltas(asset, range, count, target)))
					.collect();
				(range.base, targets)
			})
			.collect();
		Self { parts }
	}
}

/// What one target does to each of a part's `count` vertices: a position and a
/// normal.
pub(crate) fn deltas(
	asset: &Asset,
	range: MorphRange,
	count: usize,
	target: usize,
) -> &[[[f32; 4]; 2]] {
	let pairs = asset.morph_deltas[range.base as usize..].as_chunks::<2>().0;
	&pairs[target * count..(target + 1) * count]
}

/// The spans of vertices that `deltas` move.
fn spans(deltas: &[[[f32; 4]; 2]]) -> Vec<Range<usize>> {
	let mut spans: Vec<Range<usize>> = Vec::new();

	for (vertex, delta) in deltas.iter().enumerate() {
		if delta.as_flattened().iter().all(|value| *value == 0.0) {
			continue;
		}

		match spans.last_mut().filter(|last| vertex < last.end + GAP) {
			Some(last) => last.end = vertex + 1,
			None => spans.push(vertex..vertex + 1),
		}
	}

	spans
}

/// Where a draw reads its morph targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MorphSource {
	/// It has none at work.
	None,
	/// Its asset's own, one after another.
	Asset,
	/// The frame's [`MorphSums`].
	Sums,
}

/// The parts of a frame whose targets are added up, each a texel per vertex
/// like one target of an asset.
#[derive(Default)]
pub(crate) struct MorphSums {
	texels: Vec<[u32; 4]>,
	/// What they were in the last frame, if that is still wanted.
	last: Vec<[u32; 4]>,
	/// The part being added up.
	sum: Vec<[[f32; 4]; 2]>,
	uploaded: Option<Uploaded>,
}

/// The texture the shader reads, which grows as needed.
struct Uploaded {
	texture: wgpu::Texture,
	group: wgpu::BindGroup,
	rows: u32,
}

impl MorphSums {
	/// Starts a frame, and keeps the last one's sums if `keeps` for
	/// [`repeat`](Self::repeat).
	pub fn turn(&mut self, keeps: bool) {
		if keeps {
			std::mem::swap(&mut self.texels, &mut self.last);
		}

		self.texels.clear();
	}

	/// Has the sum of `count` vertices from the last frame's texel `first` among
	/// this frame's as well, and returns its first texel there.
	pub fn repeat(&mut self, first: u32, count: u32) -> Option<u32> {
		let start = self.texels.len();
		let first = first as usize;

		if start + count as usize > (MOST_ROWS * MORPH_WIDTH) as usize {
			return None;
		}

		self.texels
			.extend_from_slice(self.last.get(first..first + count as usize)?);
		Some(start as u32)
	}

	/// Adds up a part's targets by `weights`, and returns its first texel.
	/// `None` when the part should read its asset's own targets.
	pub fn add(
		&mut self,
		asset: &Asset,
		moved: &Moved,
		range: MorphRange,
		count: u32,
		weights: &[f32],
	) -> Option<u32> {
		let active = weights.iter().filter(|weight| **weight != 0.0).count();
		let first = self.texels.len();
		let count = count as usize;

		if active < FEWEST || first + count > (MOST_ROWS * MORPH_WIDTH) as usize {
			return None;
		}

		let targets = moved.parts.get(&range.base)?;

		self.sum.clear();
		self.sum.resize(count, [[0.0; 4]; 2]);

		for (target, (spans, weight)) in targets.iter().zip(weights).enumerate() {
			if *weight == 0.0 {
				continue;
			}

			let deltas = deltas(asset, range, count, target);

			for span in spans {
				add_scaled(&mut self.sum[span.clone()], &deltas[span.clone()], *weight);
			}
		}

		self.texels.extend(self.sum.iter().map(pack_morph));
		Some(first as u32)
	}

	/// Sends the frame's parts to the GPU, in a texture that grows as needed.
	pub fn upload(&mut self, gpu: &Gpu, shared: &Shared) {
		if self.texels.is_empty() {
			return;
		}

		let rows = (self.texels.len() as u32).div_ceil(MORPH_WIDTH);
		self.texels.resize((rows * MORPH_WIDTH) as usize, [0; 4]);

		let uploaded = match self.uploaded.take() {
			Some(uploaded) if uploaded.rows >= rows => uploaded,
			_ => Uploaded::new(gpu.device(), shared, rows.next_power_of_two()),
		};

		gpu.queue().write_texture(
			uploaded.texture.as_image_copy(),
			bytemuck::cast_slice(&self.texels),
			wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(MORPH_WIDTH * 16),
				rows_per_image: None,
			},
			wgpu::Extent3d {
				width: MORPH_WIDTH,
				height: rows,
				depth_or_array_layers: 1,
			},
		);
		self.uploaded = Some(uploaded);
	}

	/// What the frame's draws bind where they do not read their asset's own
	/// targets.
	pub fn group<'a>(&'a self, shared: &'a Shared) -> &'a wgpu::BindGroup {
		self.uploaded
			.as_ref()
			.map_or(&shared.no_morphs, |uploaded| &uploaded.group)
	}
}

impl Uploaded {
	fn new(device: &wgpu::Device, shared: &Shared, rows: u32) -> Self {
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("leptoskit_3d morph sums"),
			size: wgpu::Extent3d {
				width: MORPH_WIDTH,
				height: rows,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: wgpu::TextureFormat::Rgba32Uint,
			usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
			view_formats: &[],
		});
		let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
		let group = shared.morph_group(device, &view);
		Self {
			texture,
			group,
			rows,
		}
	}
}

/// Adds `deltas` times `weight` to `sums`.
fn add_scaled(sums: &mut [[[f32; 4]; 2]], deltas: &[[[f32; 4]; 2]], weight: f32) {
	let sums = sums.as_flattened_mut().as_flattened_mut();
	let deltas = deltas.as_flattened().as_flattened();

	for (sum, delta) in sums.iter_mut().zip(deltas) {
		*sum += delta * weight;
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use super::*;
	use crate::renderer::fixture;

	const BUMPS: usize = 6;

	/// A sphere with a part for each of its bumps, and where they are.
	fn bumpy(bumps: usize) -> (Asset, MorphRange, u32) {
		let asset = Asset::from_slice(&fixture::bumpy_sphere(bumps, None)).unwrap();
		let primitive = &asset.meshes[0].primitives[0];
		let (range, count) = (primitive.morph.unwrap(), primitive.vertex_count);
		(asset, range, count)
	}

	/// Every target times its weight, also where it moves nothing.
	fn slowly(asset: &Asset, range: MorphRange, count: u32, weights: &[f32]) -> Vec<[u32; 4]> {
		let mut sum = vec![[[0.0; 4]; 2]; count as usize];

		for (target, weight) in weights.iter().enumerate() {
			let deltas = deltas(asset, range, count as usize, target);
			add_scaled(&mut sum, deltas, *weight);
		}

		sum.iter().map(pack_morph).collect()
	}

	#[test]
	fn parts_are_added_up_one_after_another() {
		let (asset, range, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let faces = [
			[0.9, 0.2, 0.5, 0.7, 0.1, 0.4],
			[0.0, 1.5, 0.0, -0.4, 0.3, 0.6],
		];
		let mut expected = Vec::new();

		for (index, weights) in faces.iter().enumerate() {
			let first = sums.add(&asset, &moved, range, count, weights);
			assert_eq!(first, Some(index as u32 * count));
			expected.extend(slowly(&asset, range, count, weights));
		}

		assert_eq!(sums.texels, expected);
		sums.turn(false);
		assert_eq!(
			sums.add(&asset, &moved, range, count, &faces[1]),
			Some(0),
			"the next frame starts again"
		);
		assert_eq!(sums.texels, expected[count as usize..]);
	}

	#[test]
	fn the_last_frame_can_be_had_again() {
		let (asset, range, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let add =
			|sums: &mut MorphSums, weight| sums.add(&asset, &moved, range, count, &[weight; BUMPS]);
		add(&mut sums, 0.1);
		add(&mut sums, 0.5);
		let before = sums.texels.clone();

		sums.turn(true);
		add(&mut sums, 1.0);
		assert_eq!(sums.repeat(count, count), Some(count));
		assert_eq!(sums.texels.len(), before.len());
		assert_eq!(sums.texels[count as usize..], before[count as usize..]);
		assert_eq!(sums.repeat(2 * count, count), None, "it had no more");

		let full = (MOST_ROWS * MORPH_WIDTH) as usize;
		sums.texels.resize(full - count as usize + 1, [0; 4]);
		assert_eq!(sums.repeat(0, count), None, "there is no room");
		sums.texels.pop();
		assert!(sums.repeat(0, count).is_some());
	}

	#[test]
	fn a_part_with_few_shapes_reads_its_own() {
		let (asset, range, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();

		let mut weights = [0.5; BUMPS];
		weights[FEWEST - 1..].fill(0.0);
		assert_eq!(sums.add(&asset, &moved, range, count, &weights), None);
		weights[BUMPS - 1] = 0.5;
		assert_eq!(sums.add(&asset, &moved, range, count, &weights), Some(0));

		// A model that never has enough is not even looked through.
		let (asset, ..) = bumpy(FEWEST - 1);
		assert!(Moved::new(&asset).parts.is_empty());
	}

	#[test]
	fn a_full_frame_leaves_the_rest_to_the_gpu() {
		let (asset, range, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let room = (MOST_ROWS * MORPH_WIDTH) as usize - count as usize;
		sums.texels.resize(room + 1, [0; 4]);
		assert_eq!(sums.add(&asset, &moved, range, count, &[0.5; BUMPS]), None);
		assert_eq!(sums.texels.len(), room + 1);
		sums.texels.pop();
		assert_eq!(
			sums.add(&asset, &moved, range, count, &[0.5; BUMPS]),
			Some(room as u32)
		);
	}

	#[test]
	fn spans_hold_what_moves_and_little_else() {
		let still = [[0.0; 4]; 2];
		let turned = [[0.0; 4], [0.0, 0.1, 0.0, 0.0]];
		let mut deltas = vec![still; 100];
		assert_eq!(spans(&deltas), []);
		// Two that are close, one further on, and the very last.
		let far = 10 + GAP;

		for vertex in [2, 10, far + 1, 99] {
			deltas[vertex] = turned;
		}

		assert_eq!(spans(&deltas), [2..11, far + 1..far + 2, 99..100]);
		deltas[far] = turned;
		assert_eq!(spans(&deltas), [2..far + 2, 99..100]);
	}
}
