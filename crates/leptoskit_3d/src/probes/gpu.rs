//! A scene's probes on the GPU: a texture that says which brick a place is in,
//! and one with the bricks' light.
//!
//! The light of a probe is four numbers: how much comes from all around, and how
//! much more from which side. They say how much a surface gets that faces any
//! way, so a pixel reads one texel for its shade and for what it reflects.

use std::collections::HashMap;
use std::sync::Arc;

use glam::IVec3;
use glam::UVec3;
use glam::Vec4;
use half::f16;

use super::Brick;
use super::LightProbes;
use super::Share;
use super::directions;
use super::directions::SKY;
use super::grid::SIDE;
use super::grid::SIZES;
use super::grid::SMALLEST;
use super::grid::inside;
use super::work::Threads;
use crate::sky::LUMINANCE;
use crate::sky::SkyUniform;

/// Half floats have steps that are small enough for the little light there is
/// under a roof.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The edge of a cell of the index, in metres. Eight bricks of half the size
/// can share one.
const CELL: i32 = 2;
/// Bricks along x and y of the light's texture. 51 of them fit in 256 texels,
/// the most WebGL2 is sure to have.
const ACROSS: u32 = 51;
/// Pairs of bricks along x and y.
const PAIRS: u32 = ACROSS / 2;
/// The brick whose probes see all of the sky. It is where no other brick is.
const OPEN: UVec3 = UVec3::ZERO;

/// `Probes` in `shader/globals.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ProbesUniform {
	/// Where the bricks are measured from.
	origin: [f32; 4],
	/// The first cell of the index, counted from there.
	first: [f32; 4],
	/// The last cell of the index, counted from the first.
	last: [f32; 4],
	/// One over the size of the light's texture.
	texel: [f32; 4],
	/// The open sky's light, as a probe has it.
	open: [f32; 4],
}

/// What stands in for the textures where a scene has no probes.
pub(crate) struct NoProbes {
	pub index: wgpu::TextureView,
	pub light: wgpu::TextureView,
}

pub(crate) struct SceneProbes {
	pub source: Arc<LightProbes>,
	pub index: wgpu::TextureView,
	pub light: wgpu::TextureView,
	texture: wgpu::Texture,
	/// Where each brick is in the light's texture, in bricks.
	slots: Vec<UVec3>,
	pub uniform: ProbesUniform,
	/// The sky the light is of.
	lit: Option<SkyUniform>,
}

impl NoProbes {
	pub fn new(device: &wgpu::Device) -> Self {
		let view = |label, format| {
			texture(device, label, format, UVec3::ONE)
				.create_view(&wgpu::TextureViewDescriptor::default())
		};
		Self {
			index: view("leptoskit_3d no probes", wgpu::TextureFormat::Rgba8Uint),
			light: view("leptoskit_3d no probes", FORMAT),
		}
	}
}

fn texture(
	device: &wgpu::Device,
	label: &str,
	format: wgpu::TextureFormat,
	size: UVec3,
) -> wgpu::Texture {
	device.create_texture(&wgpu::TextureDescriptor {
		label: Some(label),
		size: wgpu::Extent3d {
			width: size.x,
			height: size.y,
			depth_or_array_layers: size.z,
		},
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D3,
		format,
		usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
		view_formats: &[],
	})
}

/// Writes all of `texture`.
fn write<T: bytemuck::NoUninit>(queue: &wgpu::Queue, texture: &wgpu::Texture, texels: &[T]) {
	let size = texture.size();
	queue.write_texture(
		texture.as_image_copy(),
		bytemuck::cast_slice(texels),
		wgpu::TexelCopyBufferLayout {
			offset: 0,
			bytes_per_row: Some(size.width * size_of::<T>() as u32),
			rows_per_image: Some(size.height),
		},
		size,
	);
}

/// Where a texel is in the data of a texture of `size`.
fn texel(at: UVec3, size: UVec3) -> usize {
	(at.x + size.x * (at.y + size.y * at.z)) as usize
}

/// Number `index` of places in rows and layers of `across`.
fn nth(index: u32, across: u32) -> UVec3 {
	UVec3::new(
		index % across,
		index / across % across,
		index / (across * across),
	)
}

/// Every cell of a cube of `across` cells.
fn cells(across: u32) -> impl Iterator<Item = UVec3> {
	(0..across * across * across).map(move |index| nth(index, across))
}

/// The cells of the index, and where the bricks are that they name.
struct Index {
	/// Where bricks are measured from. The edges of each are a multiple of its
	/// size away.
	origin: IVec3,
	/// The first cell, counted from there.
	first: UVec3,
	size: UVec3,
	/// Where a brick is in the light's texture, and its size in metres.
	texels: Vec<[u8; 4]>,
	slots: Vec<UVec3>,
}

impl Index {
	/// `corner` is where some brick could start.
	fn new(bricks: &[Brick], corner: IVec3) -> Self {
		let ends = bricks
			.iter()
			.map(|brick| (brick.place, brick.place + brick.size));
		let (low, high) = ends
			.reduce(|(low, high), (first, last)| (low.min(first), high.max(last)))
			.unwrap_or((corner, corner));

		// Around everything one more cell, for all that lies further out.
		let (low, high) = (low - CELL, high + CELL);
		let largest = IVec3::splat(SIZES[0]);
		let origin = corner + (low - corner).div_euclid(largest) * largest;
		let first = ((low - origin) / CELL).as_uvec3();
		let size = ((high - low) / CELL).as_uvec3();

		let slots = slots(bricks, corner);
		let nowhere = [OPEN.x as u8, OPEN.y as u8, OPEN.z as u8, CELL as u8];
		let mut texels = vec![nowhere; size.element_product() as usize];

		for (brick, slot) in bricks.iter().zip(&slots) {
			let cell = ((brick.place - low) / CELL).as_uvec3();
			// The eight that share a cell say the same: where the first one is.
			let first = slot - slot % (CELL / brick.size).max(1) as u32;
			let named = [first.x, first.y, first.z, brick.size as u32].map(|value| value as u8);

			for step in cells((brick.size / CELL).max(1) as u32) {
				texels[texel(cell + step, size)] = named;
			}
		}

		Self {
			origin,
			first,
			size,
			texels,
			slots,
		}
	}
}

/// A place in the light's texture for each brick. The eight that share a cell
/// lie in a cube, on even places.
fn slots(bricks: &[Brick], corner: IVec3) -> Vec<UVec3> {
	let small = |brick: &Brick| {
		let place = brick.place - corner;
		(brick.size < CELL).then(|| {
			let within = place.rem_euclid(IVec3::splat(CELL)) / brick.size;
			(place.div_euclid(IVec3::splat(CELL)), within.as_uvec3())
		})
	};
	let mut cubes: HashMap<IVec3, u32> = HashMap::new();

	for (cell, _) in bricks.iter().filter_map(small) {
		// The first cube has the open sky.
		let next = cubes.len() as u32 + 1;
		cubes.entry(cell).or_insert(next);
	}

	let taken = cubes.len() as u32;
	let is_free = |slot: &UVec3| {
		let cube = slot / 2;
		let in_cubes = cube.x < PAIRS && cube.y < PAIRS;
		let index = cube.x + PAIRS * (cube.y + PAIRS * cube.z);
		*slot != OPEN && !(in_cubes && (1..=taken).contains(&index))
	};
	let mut free = (0..).map(|index| nth(index, ACROSS)).filter(is_free);
	bricks
		.iter()
		.map(|brick| match small(brick) {
			Some((cell, within)) => nth(cubes[&cell], PAIRS) * 2 + within,
			None => free.next().unwrap_or(OPEN),
		})
		.collect()
}

impl SceneProbes {
	pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, source: &Arc<LightProbes>) -> Self {
		let index = Index::new(&source.bricks, source.corner);
		let cells = texture(
			device,
			"leptoskit_3d probe index",
			wgpu::TextureFormat::Rgba8Uint,
			index.size,
		);
		write(queue, &cells, &index.texels);

		let last = index.slots.iter().copied().fold(OPEN, UVec3::max);
		let size = (last + 1) * SIDE as u32;
		let light = texture(device, "leptoskit_3d probe light", FORMAT, size);
		let view =
			|texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());

		Self {
			source: Arc::clone(source),
			index: view(&cells),
			light: view(&light),
			texture: light,
			slots: index.slots,
			uniform: ProbesUniform {
				origin: index.origin.as_vec3().extend(0.0).to_array(),
				first: index.first.as_vec3().extend(0.0).to_array(),
				last: (index.size - 1).as_vec3().extend(0.0).to_array(),
				texel: size.as_vec3().recip().extend(0.0).to_array(),
				open: [1.0, 0.0, 0.0, 0.0],
			},
			lit: None,
		}
	}

	/// Lights the probes again when the sky's colours have changed.
	pub fn update(&mut self, queue: &wgpu::Queue, sky: &SkyUniform) {
		if self.lit.as_ref() == Some(sky) {
			return;
		}

		let light = Light::new(sky);
		let open = light.of(&[Share::OPEN; SKY]);
		self.uniform.open = open.to_array();
		let halves = |light: Vec4| light.to_array().map(|value| f16::from_f32(value).to_bits());
		let lit = Threads::new(None).map(&self.source.sky, |_, seen| halves(light.of(seen)));

		let size = self.texture.size();
		let size = UVec3::new(size.width, size.height, size.depth_or_array_layers);
		let mut texels = vec![[0_u16; 4]; size.element_product() as usize];

		for step in cells(SIDE as u32) {
			texels[texel(OPEN + step, size)] = halves(open);
		}

		for (slot, probes) in self.slots.iter().zip(&self.source.probes) {
			for (index, probe) in probes.iter().enumerate() {
				let at = slot * SIDE as u32 + inside(index).as_uvec3();
				texels[texel(at, size)] = lit[*probe as usize];
			}
		}

		write(queue, &self.texture, &texels);
		self.lit = Some(*sky);
	}
}

/// The light that each direction of the sky gives, as a share of all the open
/// sky's from all around.
struct Light([Vec4; SKY]);

impl Light {
	fn new(sky: &SkyUniform) -> Self {
		let from: [Vec4; SKY] = std::array::from_fn(|bin| {
			let within = |u, v| directions::look(bin, u, v);
			directions::mean(within, |direction| {
				directions::light_from(direction) * sky.all_around(direction).dot(LUMINANCE)
			})
		});
		let all = from.iter().map(|light| light.x).sum::<f32>().max(1.0e-9);
		Self(from.map(|light| light / all))
	}

	/// What a probe gets of it.
	fn of(&self, seen: &[u8; SKY]) -> Vec4 {
		let parts = seen.iter().zip(&self.0);
		parts
			.map(|(seen, light)| *light * Share::unpack(*seen))
			.sum()
	}
}

const _: () = assert!(ACROSS as usize * SIDE <= 256 && CELL == SMALLEST * 2);
