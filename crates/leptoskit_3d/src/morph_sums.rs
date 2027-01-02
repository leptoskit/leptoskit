//! Morph targets added up once a frame.
//!
//! The vertex shader adds a part's targets to every vertex it draws, one after
//! another, and again in every pass. For the 57 of a recorded face that is
//! most of what the face costs. A part with more than a few is added up here
//! instead, into one target which the shader reads like any other.

use std::ops::Range;

use half::f16;
use half::slice::HalfFloatSliceExt as _;
use xxhash_rust::xxh3::xxh3_128;

use crate::asset::Asset;
use crate::asset::Primitive;
use crate::gpu::Gpu;
use crate::gpu::Shared;
use crate::morphs::Targets;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
	sum: Vec<[f32; 6]>,
	/// The same for a part whose normals follow its surface, and that as halves.
	surface: Vec<[f32; 9]>,
	halves: Vec<f16>,
	uploaded: Option<Uploaded>,
	upload_gen: u64,
}

/// The texture the shader reads, which grows as needed.
struct Uploaded {
	texture: wgpu::Texture,
	view: wgpu::TextureView,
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
	pub fn add(&mut self, asset: &Asset, primitive: &Primitive, weights: &[f32]) -> Option<u32> {
		let range = primitive.morph?;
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

		if let Some(slopes) = &primitive.slopes {
			self.add_surface(slopes, weights);
			return Some(first as u32);
		}

		add_up(
			&mut self.sum,
			count,
			&asset.morphs,
			range.targets(),
			weights,
		);
		self.texels.resize(first + count, [0; 4]);
		pack_morphs(&self.sum, &mut self.texels[first..]);
		Some(first as u32)
	}

	/// Adds up the targets of a part whose normals follow its surface.
	fn add_surface(&mut self, slopes: &Slopes, weights: &[f32]) {
		let count = slopes.weights.len();
		let targets = &slopes.targets;
		add_up(&mut self.surface, count, targets, 0..targets.len(), weights);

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

	/// Tells this frame's sums from any others.
	pub fn hash(&self) -> u128 {
		xxh3_128(bytemuck::cast_slice(&self.texels))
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
			_ => {
				self.upload_gen = self.upload_gen.wrapping_add(1);
				Uploaded::new(gpu.device(), shared, rows.next_power_of_two())
			}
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

	/// Raw texture view and reallocation generation for GPU compute skinning.
	pub fn view_with_gen<'a>(&'a self, shared: &'a Shared) -> (&'a wgpu::TextureView, u64) {
		self.uploaded
			.as_ref()
			.map_or((&shared.no_morphs_view, 0), |uploaded| {
				(&uploaded.view, self.upload_gen)
			})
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
			view,
			group,
			rows,
		}
	}
}

/// Makes `sums` what those of `targets` in `range` do to each of `count` vertices by
/// these `weights`.
fn add_up<const N: usize>(
	sums: &mut Vec<[f32; N]>,
	count: usize,
	targets: &Targets<N>,
	range: Range<usize>,
	weights: &[f32],
) {
	sums.clear();
	sums.resize(count, [0.0; N]);

	for (block, sums) in sums.chunks_mut(BLOCK).enumerate() {
		let among = block * BLOCK..block * BLOCK + sums.len();

		for (target, weight) in range.clone().zip(weights) {
			if *weight == 0.0 {
				continue;
			}

			targets.visit(target, among.clone(), |first, deltas| {
				add_scaled(&mut sums[first - among.start..], deltas, *weight);
			});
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

	fn add(sums: &mut MorphSums, asset: &Asset, weights: &[f32]) -> Option<u32> {
		sums.add(asset, &asset.meshes[0].primitives[0], weights)
	}

	/// Every target of `range` times its weight, also where it moves nothing.
	fn slowly(asset: &Asset, count: u32, weights: &[f32]) -> Vec<[u32; 4]> {
		let mut packed = vec![[0; 4]; count as usize];
		let mut sum = vec![[0.0; 6]; count as usize];

		for (target, weight) in weights.iter().enumerate() {
			add_scaled(
				&mut sum,
				&asset.morphs.whole(target, count as usize),
				*weight,
			);
		}

		pack_morphs(&sum, &mut packed);
		packed
	}

	#[test]
	fn parts_are_added_up_one_after_another() {
		let (asset, count) = bumpy(BUMPS);
		let mut sums = MorphSums::default();
		let faces = [
			[0.9, 0.2, 0.5, 0.7, 0.1, 0.4],
			[0.0, 1.5, 0.0, -0.4, 0.3, 0.6],
		];
		let mut expected = Vec::new();

		for (index, weights) in faces.iter().enumerate() {
			let first = add(&mut sums, &asset, weights);
			assert_eq!(first, Some(index as u32 * count));
			expected.extend(slowly(&asset, count, weights));
		}

		assert_eq!(sums.texels, expected);
		sums.turn(false);
		assert_eq!(
			add(&mut sums, &asset, &faces[1]),
			Some(0),
			"the next frame starts again"
		);
		assert_eq!(sums.texels, expected[count as usize..]);
	}

	#[test]
	fn the_last_frame_can_be_had_again() {
		let (asset, count) = bumpy(BUMPS);
		let mut sums = MorphSums::default();
		let add = |sums: &mut MorphSums, weight| add(sums, &asset, &[weight; BUMPS]);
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
		let mut sums = MorphSums::default();

		let mut weights = [0.5; BUMPS];
		weights[FEWEST - 1..].fill(0.0);
		assert_eq!(add(&mut sums, &asset, &weights), None);
		weights[BUMPS - 1] = 0.5;
		assert_eq!(add(&mut sums, &asset, &weights), Some(0));
	}

	#[test]
	fn a_full_frame_leaves_the_rest_to_the_gpu() {
		let (asset, count) = bumpy(BUMPS);
		let mut sums = MorphSums::default();
		let room = (MOST_ROWS * MORPH_WIDTH) as usize - count as usize;
		sums.texels.resize(room + 1, [0; 4]);
		assert_eq!(add(&mut sums, &asset, &[0.5; BUMPS]), None);
		assert_eq!(sums.texels.len(), room + 1);
		sums.texels.pop();
		assert_eq!(add(&mut sums, &asset, &[0.5; BUMPS]), Some(room as u32));
	}
}
