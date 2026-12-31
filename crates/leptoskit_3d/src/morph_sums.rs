//! Morph targets added up once a frame.
//!
//! The vertex shader adds a part's targets to every vertex it draws, one after
//! another, and again in every pass. For the 57 of a recorded face that is
//! most of what the face costs. A part with more than a few is added up here
//! instead, into one target which the shader reads like any other.

use std::collections::HashMap;
use std::ops::Range;

use half::f16;
use half::slice::HalfFloatSliceExt as _;

use crate::asset::Asset;
use crate::asset::MorphRange;
use crate::asset::Primitive;
use crate::gpu::Gpu;
use crate::gpu::Shared;
use crate::surface::Slopes;
use crate::upload::MORPH_WIDTH;
use crate::upload::pack_morphs;

/// A part shaped by fewer targets than this reads its asset's own: adding them
/// up would take longer than it saves.
const FEWEST: usize = 4;

/// The same for a part whose normals follow its surface, whose sum is twice the
/// size.
const FEWEST_FOLLOWED: usize = 5;

/// The most rows of [`MORPH_WIDTH`] vertices one frame adds up, which is two
/// million vertices in 32 MB. Parts past that read their asset's own targets.
const MOST_ROWS: u32 = 1024;

/// How many vertices are added up at a time. Their sums stay in the fastest part of
/// the cache while one target after another is added.
const BLOCK: usize = 512;

/// Spans of moved vertices closer than this are read as one.
const GAP: usize = 16;

/// The vertices each morph target of an asset moves. A target of a face moves
/// a small part of it, and the rest need not be read.
#[derive(Debug, Default)]
pub(crate) struct Moved {
	/// Spans of vertices for each target of a part, by [`MorphRange::base`].
	parts: HashMap<u32, Vec<Spans>>,
}

type Spans = Vec<Range<usize>>;

impl Moved {
	pub fn new(asset: &Asset) -> Self {
		let parts = asset
			.meshes
			.iter()
			.flat_map(|mesh| &mesh.primitives)
			.filter_map(|primitive| Some((primitive, primitive.morph?)))
			.filter(|(_, range)| range.targets as usize >= FEWEST)
			.map(|(primitive, range)| {
				let count = primitive.vertex_count as usize;
				let targets = 0..range.targets as usize;
				let targets = targets.map(|target| match &primitive.slopes {
					Some(slopes) => spans(slopes.target(target)),
					None => spans(deltas(asset, range, count, target)),
				});
				let targets = targets.collect();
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
fn spans<T: bytemuck::Pod>(deltas: &[T]) -> Spans {
	let mut spans = Spans::new();

	for (vertex, delta) in deltas.iter().enumerate() {
		let values: &[f32] = bytemuck::cast_slice(std::slice::from_ref(delta));

		if values.iter().all(|value| *value == 0.0) {
			continue;
		}

		match spans.last_mut().filter(|last| vertex < last.end + GAP) {
			Some(last) => last.end = vertex + 1,
			None => spans.push(vertex..vertex + 1),
		}
	}

	spans
}

/// Where the shader finds the slopes of a part, whose normals follow its surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlopesAt {
	/// It has none.
	None,
	/// From this texel of its asset on.
	Asset(u32),
	/// With the sum of its targets.
	Sum,
}

impl SlopesAt {
	/// What the shader reads in the `w` of the part's morph header.
	pub fn word(self) -> f32 {
		match self {
			Self::None => 0.0,
			Self::Asset(first) => first as f32 + 1.0,
			Self::Sum => -1.0,
		}
	}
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
	sum: Vec<[f32; 8]>,
	/// The same for a part whose normals follow its surface, and that as halves.
	surface: Vec<[f32; 9]>,
	halves: Vec<f16>,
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

	/// Adds up a part's targets by `weights`, and returns its first texel. `None`
	/// when the part should read its asset's own targets.
	///
	/// One whose normals follow its surface has two texels a vertex: all the first
	/// ones, and then all the second. See `moved_directions` in `vertex.wgsl`.
	pub fn add(
		&mut self,
		asset: &Asset,
		moved: &Moved,
		primitive: &Primitive,
		weights: &[f32],
	) -> Option<u32> {
		let active = weights.iter().filter(|weight| **weight != 0.0).count();
		let first = self.texels.len();
		let count = primitive.vertex_count as usize;
		let (fewest, texels) = match &primitive.slopes {
			Some(_) => (FEWEST_FOLLOWED, 2),
			None => (FEWEST, 1),
		};

		if active < fewest || first + texels * count > (MOST_ROWS * MORPH_WIDTH) as usize {
			return None;
		}

		let range = primitive.morph?;
		let targets = moved.parts.get(&range.base)?;

		if let Some(slopes) = &primitive.slopes {
			self.add_surface(slopes, targets, weights);
			return Some(first as u32);
		}

		let deltas = |target| bytemuck::cast_slice(deltas(asset, range, count, target));
		add_up(&mut self.sum, count, targets, weights, deltas);
		pack_morphs(bytemuck::cast_slice(&self.sum), &mut self.texels);
		Some(first as u32)
	}

	/// Adds up the targets of a part whose normals follow its surface.
	fn add_surface(&mut self, slopes: &Slopes, targets: &[Spans], weights: &[f32]) {
		let count = slopes.weights.len();
		let deltas = |target| slopes.target(target);
		add_up(&mut self.surface, count, targets, weights, deltas);

		// Eight of the nine numbers fill the first texel. The last goes where that
		// of the weights has room.
		self.halves.resize(count * 9, f16::ZERO);
		self.halves
			.convert_from_f32_slice(self.surface.as_flattened());
		let sums = self.halves.as_chunks::<9>().0;
		self.texels.extend(sums.iter().map(|sum| {
			let halves: [u16; 8] = std::array::from_fn(|index| sum[index].to_bits());
			bytemuck::cast::<_, [u32; 4]>(halves)
		}));
		let weights = slopes.weights.iter().zip(sums);
		self.texels.extend(weights.map(|([x, y, z, w], sum)| {
			let last = u32::from(sum[8].to_bits()) << 16;
			[*x, *y | last, *z, *w]
		}));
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

/// Makes `sums` what the `targets` at work do to each of `count` vertices, which
/// is `N` numbers.
fn add_up<'a, const N: usize>(
	sums: &mut Vec<[f32; N]>,
	count: usize,
	targets: &[Spans],
	weights: &[f32],
	deltas: impl Fn(usize) -> &'a [[f32; N]],
) {
	sums.clear();
	sums.resize(count, [0.0; N]);

	for (block, sums) in sums.chunks_mut(BLOCK).enumerate() {
		let first = block * BLOCK;

		for (target, (spans, weight)) in targets.iter().zip(weights).enumerate() {
			if *weight == 0.0 {
				continue;
			}

			let deltas = deltas(target);

			for span in spans {
				let start = span.start.max(first);
				let end = span.end.min(first + sums.len());

				if start < end {
					let sums = &mut sums[start - first..end - first];
					add_scaled(sums, &deltas[start..end], *weight);
				}
			}
		}
	}
}

/// Adds `deltas` times `weight` to `sums`.
fn add_scaled<const N: usize>(sums: &mut [[f32; N]], deltas: &[[f32; N]], weight: f32) {
	let deltas = deltas.as_flattened();

	for (sum, delta) in sums.as_flattened_mut().iter_mut().zip(deltas) {
		*sum += delta * weight;
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use super::*;
	use crate::renderer::fixture;

	const BUMPS: usize = 6;

	/// A sphere with a target for each of its bumps, and how many vertices it has.
	fn bumpy(bumps: usize) -> (Asset, u32) {
		let asset = Asset::from_slice(&fixture::bumpy_sphere(bumps, None)).unwrap();
		let count = asset.meshes[0].primitives[0].vertex_count;
		(asset, count)
	}

	fn add(sums: &mut MorphSums, asset: &Asset, moved: &Moved, weights: &[f32]) -> Option<u32> {
		sums.add(asset, moved, &asset.meshes[0].primitives[0], weights)
	}

	/// Every target of `range` times its weight, also where it moves nothing.
	fn slowly(asset: &Asset, range: MorphRange, count: u32, weights: &[f32]) -> Vec<[u32; 4]> {
		let mut packed = Vec::new();
		let mut sum = vec![[0.0; 8]; count as usize];

		for (target, weight) in weights.iter().enumerate() {
			let deltas = deltas(asset, range, count as usize, target);
			let deltas = bytemuck::cast_slice(deltas);
			add_scaled(&mut sum, deltas, *weight);
		}

		pack_morphs(bytemuck::cast_slice(&sum), &mut packed);
		packed
	}

	#[test]
	fn parts_are_added_up_one_after_another() {
		let (asset, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let faces = [
			[0.9, 0.2, 0.5, 0.7, 0.1, 0.4],
			[0.0, 1.5, 0.0, -0.4, 0.3, 0.6],
		];
		let mut expected = Vec::new();

		for (index, weights) in faces.iter().enumerate() {
			let first = add(&mut sums, &asset, &moved, weights);
			assert_eq!(first, Some(index as u32 * count));
			let range = asset.meshes[0].primitives[0].morph.unwrap();
			expected.extend(slowly(&asset, range, count, weights));
		}

		assert_eq!(sums.texels, expected);
		sums.turn(false);
		assert_eq!(
			add(&mut sums, &asset, &moved, &faces[1]),
			Some(0),
			"the next frame starts again"
		);
		assert_eq!(sums.texels, expected[count as usize..]);
	}

	#[test]
	fn the_last_frame_can_be_had_again() {
		let (asset, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let add = |sums: &mut MorphSums, weight| add(sums, &asset, &moved, &[weight; BUMPS]);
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
		let (asset, _) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();

		let mut weights = [0.5; BUMPS];
		weights[FEWEST - 1..].fill(0.0);
		assert_eq!(add(&mut sums, &asset, &moved, &weights), None);
		weights[BUMPS - 1] = 0.5;
		assert_eq!(add(&mut sums, &asset, &moved, &weights), Some(0));

		// A model that never has enough is not even looked through.
		let (asset, ..) = bumpy(FEWEST - 1);
		assert!(Moved::new(&asset).parts.is_empty());
	}

	#[test]
	fn a_full_frame_leaves_the_rest_to_the_gpu() {
		let (asset, count) = bumpy(BUMPS);
		let moved = Moved::new(&asset);
		let mut sums = MorphSums::default();
		let room = (MOST_ROWS * MORPH_WIDTH) as usize - count as usize;
		sums.texels.resize(room + 1, [0; 4]);
		assert_eq!(add(&mut sums, &asset, &moved, &[0.5; BUMPS]), None);
		assert_eq!(sums.texels.len(), room + 1);
		sums.texels.pop();
		assert_eq!(
			add(&mut sums, &asset, &moved, &[0.5; BUMPS]),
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
