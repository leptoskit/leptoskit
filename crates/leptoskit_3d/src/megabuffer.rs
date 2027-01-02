//! Global GPU vertex/index mega-buffer sub-allocator ([`MegaBufferAllocator`],
//! [`MegaBufferPool`]) and bindless material descriptor table
//! ([`BindlessMaterialTable`]) for `RenderTier::Modern`.
//!
//! Consolidating static scene geometry into a single vertex buffer and single
//! index buffer eliminates per-mesh buffer rebinds, enabling GPU-driven
//! `multi_draw_indirect` and visibility-buffer passes.

use bytemuck::Pod;
use bytemuck::Zeroable;
use leptoskit_gpu::Capabilities;

/// A contiguous sub-range `[offset, offset + count)` inside a mega-buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MegaAllocation {
	/// Starting element index (vertices or indices).
	pub offset: u32,
	/// Number of elements allocated.
	pub count: u32,
}

/// First-fit free-list sub-allocator with automatic adjacent-block coalescing.
#[derive(Clone, Debug)]
pub struct MegaBufferAllocator {
	capacity: u32,
	free_blocks: Vec<MegaAllocation>,
	allocated: u32,
}

impl MegaBufferAllocator {
	/// Creates an empty allocator managing `capacity` element slots.
	#[must_use]
	pub fn new(capacity: u32) -> Self {
		let free_blocks = if capacity > 0 {
			vec![MegaAllocation {
				offset: 0,
				count: capacity,
			}]
		} else {
			Vec::new()
		};

		Self {
			capacity,
			free_blocks,
			allocated: 0,
		}
	}

	/// Total element capacity.
	#[inline]
	#[must_use]
	pub const fn capacity(&self) -> u32 {
		self.capacity
	}

	/// Currently allocated element count.
	#[inline]
	#[must_use]
	pub const fn allocated(&self) -> u32 {
		self.allocated
	}

	/// Number of disjoint free spans (1 = zero fragmentation).
	#[inline]
	#[must_use]
	pub const fn free_block_count(&self) -> usize {
		self.free_blocks.len()
	}

	/// Allocates `count` contiguous elements, returning `None` if no free span fits.
	pub fn allocate(&mut self, count: u32) -> Option<MegaAllocation> {
		if count == 0 {
			return Some(MegaAllocation {
				offset: 0,
				count: 0,
			});
		}

		for idx in 0..self.free_blocks.len() {
			let block = self.free_blocks[idx];

			if block.count >= count {
				let alloc = MegaAllocation {
					offset: block.offset,
					count,
				};

				if block.count == count {
					self.free_blocks.remove(idx);
				} else {
					self.free_blocks[idx] = MegaAllocation {
						offset: block.offset + count,
						count: block.count - count,
					};
				}

				self.allocated = self.allocated.saturating_add(count);

				return Some(alloc);
			}
		}

		None
	}

	/// Frees a previously returned [`MegaAllocation`], coalescing with any
	/// immediately adjacent free blocks in O(free blocks).
	pub fn free(&mut self, alloc: MegaAllocation) {
		if alloc.count == 0 {
			return;
		}

		self.allocated = self.allocated.saturating_sub(alloc.count);
		let pos = self
			.free_blocks
			.partition_point(|b| b.offset < alloc.offset);
		self.free_blocks.insert(pos, alloc);

		// Coalesce with next block if adjacent.
		if pos + 1 < self.free_blocks.len() {
			let cur_end = self.free_blocks[pos].offset + self.free_blocks[pos].count;

			if cur_end == self.free_blocks[pos + 1].offset {
				self.free_blocks[pos].count += self.free_blocks[pos + 1].count;
				self.free_blocks.remove(pos + 1);
			}
		}

		// Coalesce with previous block if adjacent.
		if pos > 0 {
			let prev_end = self.free_blocks[pos - 1].offset + self.free_blocks[pos - 1].count;

			if prev_end == self.free_blocks[pos].offset {
				self.free_blocks[pos - 1].count += self.free_blocks[pos].count;
				self.free_blocks.remove(pos);
			}
		}
	}
}

/// GPU-resident unified vertex + index mega-buffer pool for zero-rebind
/// GPU-driven rendering (`multi_draw_indirect` & visibility buffer).
pub struct MegaBufferPool {
	vertices: wgpu::Buffer,
	indices: wgpu::Buffer,
	vertex_alloc: MegaBufferAllocator,
	index_alloc: MegaBufferAllocator,
	vertex_stride: u64,
}

impl MegaBufferPool {
	/// Allocates unified GPU vertex and index buffers capable of holding
	/// `max_vertices` (`Vertex` stride = 48 B) and `max_indices` (`u32`).
	#[must_use]
	pub fn new(
		device: &wgpu::Device,
		caps: &Capabilities,
		max_vertices: u32,
		max_indices: u32,
	) -> Self {
		let max_v = max_vertices.max(64);
		let max_i = max_indices.max(192);
		let vertex_stride = size_of::<crate::asset::Vertex>() as u64;
		let v_usage = if caps.supports_compute {
			wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST
		} else {
			wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST
		};
		let i_usage = if caps.supports_compute {
			wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST
		} else {
			wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST
		};

		let vertices = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d mega vertex buffer"),
			size: u64::from(max_v) * vertex_stride,
			usage: v_usage,
			mapped_at_creation: false,
		});
		let indices = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("leptoskit_3d mega index buffer"),
			size: u64::from(max_i) * 4,
			usage: i_usage,
			mapped_at_creation: false,
		});
		Self {
			vertices,
			indices,
			vertex_alloc: MegaBufferAllocator::new(max_v),
			index_alloc: MegaBufferAllocator::new(max_i),
			vertex_stride,
		}
	}

	/// Sub-allocates and uploads an [`Asset`](crate::Asset)'s vertices and
	/// indices into the global mega-buffers.
	pub fn upload_asset(
		&mut self,
		queue: &wgpu::Queue,
		asset: &crate::Asset,
	) -> Option<(MegaAllocation, MegaAllocation)> {
		let asset = asset.whole();
		let v_count = u32::try_from(asset.vertices.len()).ok()?;
		let i_count = u32::try_from(asset.indices.len()).ok()?;
		let v_alloc = self.vertex_alloc.allocate(v_count)?;
		let Some(i_alloc) = self.index_alloc.allocate(i_count) else {
			self.vertex_alloc.free(v_alloc);

			return None;
		};

		if !asset.vertices.is_empty() {
			queue.write_buffer(
				&self.vertices,
				u64::from(v_alloc.offset) * self.vertex_stride,
				bytemuck::cast_slice(&asset.vertices),
			);
		}

		if !asset.indices.is_empty() {
			queue.write_buffer(
				&self.indices,
				u64::from(i_alloc.offset) * 4,
				bytemuck::cast_slice(&asset.indices),
			);
		}

		Some((v_alloc, i_alloc))
	}

	/// Releases a previously uploaded asset's mega-buffer sub-ranges.
	pub fn free_asset(&mut self, vertices: MegaAllocation, indices: MegaAllocation) {
		self.vertex_alloc.free(vertices);
		self.index_alloc.free(indices);
	}

	/// Underlying GPU vertex mega-buffer.
	#[must_use]
	pub const fn vertex_buffer(&self) -> &wgpu::Buffer {
		&self.vertices
	}

	/// Underlying GPU index mega-buffer.
	#[must_use]
	pub const fn index_buffer(&self) -> &wgpu::Buffer {
		&self.indices
	}

	/// Current `(allocated_vertices, allocated_indices)` counts.
	#[must_use]
	pub const fn usage(&self) -> (u32, u32) {
		(self.vertex_alloc.allocated(), self.index_alloc.allocated())
	}
}

/// GPU-side compact bindless material record referencing indices inside the
/// shared `TEXTURE_BINDING_ARRAY` descriptor table (`u32::MAX` = none).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct BindlessMaterialRecord {
	/// Linear RGBA base color factor.
	pub base_color: [f32; 4],
	/// Emissive linear RGB + strength.
	pub emissive: [f32; 4],
	/// `[metallic, roughness, normal_scale, occlusion_strength]`.
	pub surface: [f32; 4],
	/// `[base_tex_idx, surface_tex_idx, normal_tex_idx, emissive_tex_idx]` (`u32::MAX` = unbound).
	pub textures: [u32; 4],
	/// `[occlusion_tex_idx, alpha_mode, flags, alpha_cutoff_bits]`.
	pub extra: [u32; 4],
}

impl Default for BindlessMaterialRecord {
	fn default() -> Self {
		Self {
			base_color: [1.0; 4],
			emissive: [0.0, 0.0, 0.0, 1.0],
			surface: [0.0, 0.5, 1.0, 1.0],
			textures: [u32::MAX; 4],
			extra: [u32::MAX, 0, 0, 0],
		}
	}
}

/// Bindless material & texture index table. Automatically probes
/// `Capabilities::supports_texture_binding_array` so Compat/WebGL2 backends fall
/// back cleanly to traditional per-material bind groups without panicking.
#[derive(Debug, Default)]
pub struct BindlessMaterialTable {
	supported: bool,
	max_textures: u32,
	records: Vec<BindlessMaterialRecord>,
	texture_count: u32,
}

impl BindlessMaterialTable {
	/// Creates a bindless table probed against hardware `caps`.
	#[must_use]
	pub const fn new(caps: &Capabilities, max_textures: u32) -> Self {
		Self {
			supported: caps.supports_texture_binding_array,
			max_textures,
			records: Vec::new(),
			texture_count: 0,
		}
	}

	/// Returns `true` when the active GPU supports `TEXTURE_BINDING_ARRAY`.
	#[inline]
	#[must_use]
	pub const fn is_supported(&self) -> bool {
		self.supported
	}

	/// Registers a texture handle slot and returns its bindless table index, or
	/// `None` if capacity is reached.
	pub fn register_texture_slot(&mut self) -> Option<u32> {
		if self.texture_count >= self.max_textures {
			return None;
		}

		let idx = self.texture_count;
		self.texture_count += 1;
		Some(idx)
	}

	/// Appends a [`BindlessMaterialRecord`] and returns its material index.
	pub fn push_material(&mut self, record: BindlessMaterialRecord) -> u32 {
		let idx = self.records.len() as u32;
		self.records.push(record);
		idx
	}

	/// All registered material records ready for storage-buffer upload.
	#[must_use]
	pub fn records(&self) -> &[BindlessMaterialRecord] {
		&self.records
	}

	/// Uploads the material table into a GPU `STORAGE` buffer.
	#[must_use]
	pub fn upload_materials(&self, device: &wgpu::Device) -> wgpu::Buffer {
		use wgpu::util::DeviceExt;
		let fallback = BindlessMaterialRecord::default();
		let bytes: &[u8] = if self.records.is_empty() {
			bytemuck::bytes_of(&fallback)
		} else {
			bytemuck::cast_slice(&self.records)
		};

		device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d bindless materials"),
			contents: bytes,
			usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mega_allocator_suballocates_and_coalesces_adjacent_frees() {
		let mut alloc = MegaBufferAllocator::new(1000);
		let a = alloc.allocate(200).unwrap();
		let b = alloc.allocate(300).unwrap();
		let c = alloc.allocate(500).unwrap();
		assert_eq!(a.offset, 0);
		assert_eq!(b.offset, 200);
		assert_eq!(c.offset, 500);
		assert!(alloc.allocate(1).is_none());

		// Free outer blocks, then middle -> all 3 coalesce back into 1 full block!
		alloc.free(a);
		alloc.free(c);
		assert_eq!(alloc.free_block_count(), 2);
		alloc.free(b);
		assert_eq!(alloc.free_block_count(), 1);
		assert_eq!(alloc.allocated(), 0);
		assert_eq!(
			alloc.allocate(1000),
			Some(MegaAllocation {
				offset: 0,
				count: 1000
			})
		);
	}
}
