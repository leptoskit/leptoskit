//! A scene's probes on the GPU: a texture that says which brick a place is in,
//! and one with the bricks' light.
//!
//! The sky's light at a probe is four numbers: how much comes from all around,
//! and how much more from which side. They say how much a surface gets that faces
//! any way, so a pixel reads one texel for its shade and for what it reflects.
//! What other things send on is the same with a colour, in two more texels.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Arc;

use glam::IVec3;
use glam::UVec3;
use glam::Vec3;
use glam::Vec3A;
use glam::Vec4;
use half::f16;

use super::Brick;
use super::LightProbes;
use super::Share;
use super::directions;
use super::directions::LIGHTS;
use super::directions::SKY;
use super::file::Basis;
use super::file::PART_STEP;
use super::file::PARTS;
use super::grid::PROBES;
use super::grid::SIDE;
use super::grid::SIZES;
use super::grid::SMALLEST;
use super::grid::inside;
use super::modes::MODES;
use super::modes::add;
use super::patches::FIRST_SUN;
use super::patches::GROUND;
use super::patches::SOURCES;
use super::work::Threads;
use crate::protocol::Sky;
use crate::sky::LUMINANCE;
use crate::sky::SkyLight;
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

/// Texels for each probe: the sky's light, and two for what bounces. The second
/// of each lies a third of the texture deeper than the first, and so on.
const TEXELS: usize = 3;
/// A change of the light that is lit all at once. A smaller one goes through the
/// place row by row, as when the sun moves on: about one degree is this much.
const SUDDEN: f32 = 0.05;
/// A change that no one sees.
const NOTHING: f32 = 1.0e-4;

type Texel = [u16; 4];

/// `Probes` in `shader/globals.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ProbesUniform {
	/// What a place gets added to count from where the bricks do. In widths of the
	/// largest brick.
	origin: [f32; 4],
	/// Where the cell there is in the index, as shares of its size.
	first: [f32; 4],
	/// The size of a cell, as those.
	cell: [f32; 4],
	/// One over the size of the light's texture, and how many times brighter the
	/// bounced light is than in there.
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
	/// The brick at each place of each row of the light's texture. Where there is
	/// none, all of the sky is open.
	rows: Vec<Vec<Option<u32>>>,
	pub uniform: ProbesUniform,
	/// The scene's sky, and what comes from it.
	sky: Option<(Sky, Sources)>,
	/// What the rows before `next` are lit by.
	lamp: Option<Lamp>,
	next: usize,
}

impl NoProbes {
	pub fn new(device: &wgpu::Device) -> Self {
		let view = |label, format| {
			texture(device, label, format, UVec3::ONE)
				.create_view(&wgpu::TextureViewDescriptor::default())
		};
		Self {
			index: view("leptoskit_3d no probes", wgpu::TextureFormat::Rgba8Unorm),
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

/// Writes the part of `texture` that starts at `origin`.
fn write<T: bytemuck::NoUninit>(
	queue: &wgpu::Queue,
	texture: &wgpu::Texture,
	origin: wgpu::Origin3d,
	size: wgpu::Extent3d,
	texels: &[T],
) {
	queue.write_texture(
		wgpu::TexelCopyTextureInfo {
			origin,
			..texture.as_image_copy()
		},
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
	/// Where a brick is in the light's texture, and how often it goes into the
	/// largest.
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
		let named = |slot: UVec3, size: i32| {
			slot.extend((SIZES[0] / size) as u32)
				.to_array()
				.map(|value| value as u8)
		};
		let nowhere = named(OPEN, CELL);
		let mut texels = vec![nowhere; size.element_product() as usize];

		for (brick, slot) in bricks.iter().zip(&slots) {
			let cell = ((brick.place - low) / CELL).as_uvec3();
			// The eight that share a cell say the same: where the first one is.
			let first = slot - slot % (CELL / brick.size).max(1) as u32;

			for step in cells((brick.size / CELL).max(1) as u32) {
				texels[texel(cell + step, size)] = named(first, brick.size);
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

/// Which of the eight a brick is that share a cell: 0 or 1 on each axis, and 0 for
/// larger ones.
fn part(brick: &Brick, corner: IVec3) -> UVec3 {
	let within = (brick.place - corner).rem_euclid(IVec3::splat(CELL));
	(within / brick.size.min(CELL)).as_uvec3()
}

/// Which probe of a brick, which is `part` of its cell, is at `place` of its texels.
///
/// Where two of the eight meet, they have the same probes. The second leaves them
/// out, so that the shader can take the eight as one brick.
fn probe_at(place: UVec3, part: UVec3) -> usize {
	let side = UVec3::splat(SIDE as u32);
	texel((place + part).min(side - 1), side)
}

/// A place in the light's texture for each brick. The eight that share a cell
/// lie in a cube, on even places.
fn slots(bricks: &[Brick], corner: IVec3) -> Vec<UVec3> {
	let small = |brick: &Brick| {
		let cell = (brick.place - corner).div_euclid(IVec3::splat(CELL));
		(brick.size < CELL).then(|| (cell, part(brick, corner)))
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
			wgpu::TextureFormat::Rgba8Unorm,
			index.size,
		);
		write(
			queue,
			&cells,
			wgpu::Origin3d::ZERO,
			cells.size(),
			&index.texels,
		);

		let across = index.slots.iter().copied().fold(OPEN, UVec3::max) + 1;
		let size = across * SIDE as u32 * UVec3::new(1, 1, TEXELS as u32);
		let light = texture(device, "leptoskit_3d probe light", FORMAT, size);
		let view =
			|texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
		let mut rows = vec![vec![None; across.x as usize]; (across.y * across.z) as usize];

		for (slot, brick) in index.slots.iter().zip(0..) {
			rows[(slot.y + across.y * slot.z) as usize][slot.x as usize] = Some(brick);
		}

		let cell = index.size.as_vec3().recip();
		Self {
			source: Arc::clone(source),
			index: view(&cells),
			light: view(&light),
			texture: light,
			next: rows.len(),
			rows,
			uniform: ProbesUniform {
				origin: (-index.origin.as_vec3() / SIZES[0] as f32)
					.extend(0.0)
					.to_array(),
				first: ((0.5 - index.first.as_vec3()) * cell)
					.extend(0.0)
					.to_array(),
				cell: cell.extend(0.0).to_array(),
				texel: size.as_vec3().recip().extend(1.0).to_array(),
				open: [1.0, 0.0, 0.0, 0.0],
			},
			sky: None,
			lamp: None,
		}
	}

	/// Keeps the probes' light in step with the sky's. A sudden change is there at
	/// once. While the light changes little by little, one row of bricks follows in
	/// each frame, so that a day costs next to nothing.
	pub fn update(&mut self, queue: &wgpu::Queue, sky: &Sky) {
		if self.change_sky(sky) > SUDDEN {
			self.change_lamp();
			self.next = self.rows.len();
			let Some(lamp) = &self.lamp else {
				return;
			};
			// The threads don't see the textures, which stay on one in a browser.
			let source = &*self.source;
			let lit = Threads::new(None).map(&self.rows, |_, bricks| lamp.row(source, bricks));

			for (row, texels) in lit.iter().enumerate() {
				self.write(queue, row, texels);
			}

			return;
		}

		if self.next == self.rows.len() && self.is_behind() {
			self.change_lamp();
			self.next = 0;
		}

		if let (Some(bricks), Some(lamp)) = (self.rows.get(self.next), &self.lamp) {
			self.write(queue, self.next, &lamp.row(&self.source, bricks));
			self.next += 1;
		}
	}

	/// Takes `sky` as the scene's, and says how much its light has changed.
	fn change_sky(&mut self, sky: &Sky) -> f32 {
		if self
			.sky
			.as_ref()
			.is_some_and(|(last, _)| is_close(last, sky))
		{
			return 0.0;
		}

		let sources = Sources::new(&SkyLight::new(sky), &self.source.basis.suns);
		let last = self.sky.as_ref();
		let change = last.map_or(f32::INFINITY, |(_, last)| last.difference(&sources));
		self.sky = Some((*sky, sources));
		change
	}

	/// Whether the scene's light is no longer the one of the lamp.
	fn is_behind(&self) -> bool {
		let (Some((_, wanted)), Some(lamp)) = (&self.sky, &self.lamp) else {
			return false;
		};
		lamp.sources.difference(wanted) > NOTHING
	}

	/// Gets the lamp for the scene's sky as it is now.
	fn change_lamp(&mut self) {
		if let Some((_, sources)) = &self.sky {
			let lamp = Lamp::new(sources.clone(), &self.source.basis);
			self.uniform.open = lamp.light.of(&[Share::OPEN; SKY]).0.to_array();
			self.uniform.texel[3] = sources.scale();
			self.lamp = Some(lamp);
		}
	}

	/// Puts the texels of a row where they belong.
	fn write(&self, queue: &wgpu::Queue, row: usize, texels: &[Texel]) {
		let whole = self.texture.size();
		let row = row as u32;
		let side = SIDE as u32;
		let (y, z) = (row % (whole.height / side), row / (whole.height / side));
		let third = whole.depth_or_array_layers / TEXELS as u32;

		for (texels, level) in texels.chunks_exact(texels.len() / TEXELS).zip(0..) {
			let origin = wgpu::Origin3d {
				x: 0,
				y: y * side,
				z: z * side + level * third,
			};
			let part = wgpu::Extent3d {
				width: whole.width,
				height: side,
				depth_or_array_layers: side,
			};
			write(queue, &self.texture, origin, part, texels);
		}
	}
}

/// What probes are lit by.
struct Lamp {
	sources: Sources,
	light: Light,
	bounce: Bounce,
	/// The texels of a probe that nothing stands around.
	open: [Texel; TEXELS],
}

impl Lamp {
	fn new(sources: Sources, basis: &Basis) -> Self {
		let mut lamp = Self {
			light: Light::new(&sources.sky),
			bounce: Bounce::new(basis, &sources),
			sources,
			open: [[0; 4]; TEXELS],
		};
		lamp.open = lamp.of(&[Share::OPEN; SKY], &[0; PARTS]);
		lamp
	}

	/// The texels of a probe that sees so much of the sky, and gets so many steps
	/// of each part of the light that bounces.
	fn of(&self, sky: &[u8; SKY], parts: &[i16; PARTS]) -> [Texel; TEXELS] {
		let (light, [red, blue]) = self.light.of(sky);
		let [around, side] = self.bounce.of(parts);
		let texel = |light: Vec4| light.to_array().map(|value| f16::from_f32(value).to_bits());
		[light, around.extend(red), side.extend(blue)].map(texel)
	}

	/// The texels of a row of bricks: the first one of each probe, then the second,
	/// and the third. Where there is no brick, all of the sky is open.
	fn row(&self, source: &LightProbes, bricks: &[Option<u32>]) -> Vec<Texel> {
		let size = UVec3::new(bricks.len() as u32, 1, TEXELS as u32) * SIDE as u32;
		let mut texels = vec![[0; 4]; size.element_product() as usize];

		for (brick, across) in bricks.iter().zip(0..) {
			let probes = brick.map(|brick| {
				let brick = brick as usize;
				let part = part(&source.bricks[brick], source.corner);
				(source.probes[brick], part)
			});

			for index in 0..PROBES {
				let place = inside(index).as_uvec3();
				let at = UVec3::X * across * SIDE as u32 + place;
				let probe = probes.map(|(probes, part)| probes[probe_at(place, part)] as usize);
				let lit = probe.map_or(self.open, |probe| {
					self.of(&source.sky[probe], &source.parts[probe])
				});

				for (lit, deeper) in lit.into_iter().zip((0..).step_by(SIDE)) {
					texels[texel(at + UVec3::Z * deeper, size)] = lit;
				}
			}
		}

		texels
	}
}

/// Whether no one could tell the light of `one` sky from the `other`'s. Working it
/// out takes as long as lighting a row, and the sun moves on by less than this in a
/// frame.
fn is_close(one: &Sky, other: &Sky) -> bool {
	/// In radians, and as a share of each number.
	const STEP: f32 = 5.0e-4;

	let numbers = |sky: &Sky| {
		[
			sky.sun_illuminance,
			sky.zenith,
			sky.horizon,
			sky.cloud,
			sky.glow,
			sky.ground,
			[sky.sky_illuminance, sky.zenith_height, sky.blend],
		]
	};
	let moved = Vec3::from(one.toward_sun).distance(other.toward_sun.into());
	let (one, other) = (numbers(one), numbers(other));
	let mut pairs = one.as_flattened().iter().zip(other.as_flattened());
	moved < STEP
		&& pairs.all(|(one, other)| (one - other).abs() <= STEP * one.abs().max(other.abs()))
}

/// What lights a place: the sky, and for red, green, and blue, how bright each
/// source of the probes is.
#[derive(Clone)]
struct Sources {
	sky: SkyUniform,
	each: [[f32; SOURCES]; 3],
}

impl Sources {
	/// All of it as the environment map has it, before the strength of that.
	/// The sun is one of `suns`, or between two of them, if it is not too far off.
	fn new(light: &SkyLight, suns: &[Vec3]) -> Self {
		let sky = *light.as_mapped();
		let mut each = [[0.0; SOURCES]; 3];
		let mut add = |source: usize, light: Vec3| {
			each.iter_mut()
				.zip(light.to_array())
				.for_each(|(each, light)| each[source] += light);
		};

		for bin in 0..LIGHTS {
			let within = |u, v| directions::light(bin, u, v);
			let mean = directions::mean(within, |direction| sky.all_around(direction));
			add(bin, mean * (TAU / LIGHTS as f32));
		}

		let bright = light.sun / light.strength;
		let (near, rest) = directions::suns_around(light.toward_sun, suns);

		for (sun, part) in near {
			add(FIRST_SUN + sun, bright * part);
		}

		for (bin, part) in directions::lights_around(light.toward_sun) {
			add(bin, bright * part * rest);
		}

		add(GROUND, sky.all_around(Vec3::NEG_Y));
		Self { sky, each }
	}

	/// What the light is divided by, so that it fits in half floats. It is 1
	/// unless there is next to no light but the sun's, as on a moon.
	fn scale(&self) -> f32 {
		const STEP: f32 = 1024.0;
		let all: f32 = self.each.iter().flatten().sum();
		STEP.powi(all.max(1.0).log(STEP) as i32)
	}

	/// How much of this light comes from elsewhere in `other`.
	fn difference(&self, other: &Self) -> f32 {
		if self.scale() != other.scale() {
			return f32::INFINITY;
		}

		let each = self.each.iter().flatten();
		let moved = each.clone().zip(other.each.iter().flatten());
		let moved: f32 = moved.map(|(one, other)| (one - other).abs()).sum();
		moved / each.sum::<f32>()
	}
}

/// What one step of each part of the bounced light comes to: its colour from all
/// around, and how much brighter it is on the side of +X, +Y, and +Z.
struct Bounce {
	parts: [[f32; 6]; PARTS],
	/// Where nothing stands around: open ground below.
	open: [f32; 6],
}

impl Bounce {
	fn new(basis: &Basis, sources: &Sources) -> Self {
		let scale = sources.scale();
		let each = sources.each.map(|each| each.map(|light| light / scale));
		let modes: Vec<Vec3> = basis
			.modes
			.iter()
			.map(|sent| {
				let colors = sent.as_chunks::<SOURCES>().0.iter().zip(&each);
				let mut sums = colors.map(|(sent, each)| -> f32 {
					sent.iter()
						.zip(each)
						.map(|(sent, light)| sent * light)
						.sum()
				});
				Vec3::from_array(std::array::from_fn(|_| sums.next().unwrap_or(0.0)))
			})
			.collect();
		let part = |part: &[f32; MODES * 4]| {
			let mut ways = part.as_chunks::<MODES>().0.iter().map(|way| -> Vec3 {
				way.iter()
					.zip(&modes)
					.map(|(much, light)| *light * *much)
					.sum()
			});
			let around = ways.next().unwrap_or_default() * PART_STEP;
			let mut side = ways.map(|light| light.dot(LUMINANCE) * PART_STEP);
			let mut side = || side.next().unwrap_or(0.0);
			[around.x, around.y, around.z, side(), side(), side()]
		};
		let ground = each.map(|each| each[GROUND] * 0.5);
		let [red, green, blue] = ground;
		let bright = Vec3::from(ground).dot(LUMINANCE);
		Self {
			parts: std::array::from_fn(|index| part(&basis.parts[index])),
			open: [red, green, blue, 0.0, -bright, 0.0],
		}
	}

	/// The light at a probe with so many `steps` of each part.
	fn of(&self, steps: &[i16; PARTS]) -> [Vec3; 2] {
		let mut sum = self.open;

		for (steps, light) in steps.iter().zip(&self.parts) {
			add(&mut sum, light, f32::from(*steps));
		}

		let [red, green, blue, x, y, z] = sum;
		[Vec3::new(red, green, blue), Vec3::new(x, y, z)]
	}
}

/// The light that each direction of the sky gives, as a share of all the open
/// sky's.
struct Light {
	/// What it adds to a probe's four numbers.
	each: [Vec4; SKY],
	/// How much of all red, green, and blue light comes from there.
	colors: [Vec3A; SKY],
}

impl Light {
	fn new(sky: &SkyUniform) -> Self {
		let mean = |bin, of: &dyn Fn(Vec3) -> Vec4| {
			directions::mean(|u, v| directions::look(bin, u, v), of)
		};
		let each: [Vec4; SKY] = std::array::from_fn(|bin| {
			mean(bin, &|direction| {
				directions::light_from(direction) * sky.all_around(direction).dot(LUMINANCE)
			})
		});
		let colors: [Vec3A; SKY] = std::array::from_fn(|bin| {
			let color = mean(bin, &|direction| sky.all_around(direction).extend(0.0));
			Vec3A::from_vec4(color)
		});
		let all = each.iter().map(|light| light.x).sum::<f32>().max(1.0e-9);
		let all_colors = colors.iter().sum::<Vec3A>().max(Vec3A::splat(1.0e-9));
		Self {
			each: each.map(|light| light / all),
			colors: colors.map(|color| color / all_colors),
		}
	}

	/// What a probe gets of it, and how much more of all the red light that is
	/// than of the green, and of the blue. Under a roof that is open away from the
	/// sunset, the sky is bluer than all of it is.
	fn of(&self, seen: &[u8; SKY]) -> (Vec4, [f32; 2]) {
		/// Where it is dark, there is no colour to tell.
		const DARK: Vec3A = Vec3A::splat(0.02);

		let mut light = Vec4::ZERO;
		let mut color = DARK;

		for (seen, (each, colors)) in seen.iter().zip(self.each.iter().zip(&self.colors)) {
			let seen = Share::unpack(*seen);
			light += *each * seen;
			color += *colors * seen;
		}

		let color = color.max(DARK);
		(light, [color.x / color.y, color.z / color.y])
	}
}

const _: () = assert!(ACROSS as usize * SIDE <= 256 && CELL == SMALLEST * 2);

#[cfg(test)]
mod tests {
	use super::super::grid::halves;
	use super::*;

	/// Follows the shader from the place of each probe to its texel.
	#[test]
	fn a_place_finds_the_probe_that_is_there() {
		let corner = IVec3::new(-19, 3, 6);
		let sizes = [(0, 16), (16, 8), (24, 4), (28, 2)];
		let mut bricks = sizes
			.map(|(x, size)| (corner + IVec3::X * x, size))
			.to_vec();
		bricks.extend(halves(IVec3::ZERO).map(|half| (corner + IVec3::X * 30 + half, 1)));
		let bricks: Vec<Brick> = bricks
			.into_iter()
			.map(|(place, size)| Brick { place, size })
			.collect();
		let index = Index::new(&bricks, corner);
		// In metres, from where bricks are measured.
		let place_of = |brick: &Brick, probe: usize| {
			(brick.place - index.origin).as_vec3()
				+ inside(probe).as_vec3() * brick.size as f32 / 4.0
		};

		for (brick, probe) in bricks
			.iter()
			.flat_map(|brick| (0..PROBES).map(move |probe| (brick, probe)))
		{
			let place = place_of(brick, probe);
			let end = (brick.place - part(brick, corner).as_ivec3() - index.origin).as_vec3()
				+ brick.size.max(CELL) as f32;

			// The far sides belong to the next brick.
			if place.cmpge(end).any() {
				continue;
			}

			let place = place / 16.0;
			let cell = (place * 8.0).as_uvec3() - index.first;
			let [x, y, z, times] = index.texels[texel(cell, index.size)].map(u32::from);
			let steps = (times as f32 * 0.5).max(4.0);
			let within = (place * times.min(8) as f32).fract() * steps;
			assert_eq!(within.fract(), Vec3::ZERO);

			let side = UVec3::splat(SIDE as u32);
			let at = UVec3::new(x, y, z) * side + within.as_uvec3();
			let slot = index.slots.iter().position(|slot| *slot == at / side);
			let found = &bricks[slot.unwrap()];
			let there = place_of(found, probe_at(at % side, part(found, corner)));
			assert_eq!(there, place * 16.0, "{brick:?} has {found:?}");
		}
	}

	#[test]
	fn only_what_shows_is_worked_out_again() {
		let sky = Sky::default();
		let moved = |by: f32| {
			let (sin, cos) = (0.7 + by).sin_cos();
			Sky {
				toward_sun: [cos, sin, 0.0],
				..sky
			}
		};
		assert!(is_close(&moved(0.0), &moved(3.0e-4)));
		assert!(!is_close(&moved(0.0), &moved(1.0e-3)));

		// A camera that gets used to the dark changes no light.
		let darker = Sky {
			ev100: sky.ev100 - 2.0,
			visibility: 100.0,
			..sky
		};
		assert!(is_close(&sky, &darker));
		let redder = Sky {
			ground: [sky.ground[0] * 1.01, sky.ground[1], sky.ground[2]],
			..sky
		};
		assert!(!is_close(&sky, &redder));
	}

	/// At sunset, a yard between high walls is bluer than the open, and the ground
	/// under a wide roof is redder.
	#[test]
	fn shade_has_the_colour_of_the_sky_it_sees() {
		let sky = Sky {
			toward_sun: [1.0, 0.1, 0.0],
			horizon: [1.0, 0.6, 0.25],
			zenith: [0.15, 0.24, 0.42],
			glow: [1.0, 0.5, 0.06],
			..Sky::default()
		};
		let light = Light::new(SkyLight::new(&sky).as_mapped());
		let seen = |sees: &dyn Fn(Vec3) -> bool| {
			let open = |bin| sees(directions::look(bin, 0.5, 0.5));
			std::array::from_fn(|bin| if open(bin) { Share::OPEN } else { 0 })
		};
		let (_, open) = light.of(&seen(&|_| true));
		assert!(open.iter().all(|times| (times - 1.0).abs() < 1.0e-3));

		let (_, [red, blue]) = light.of(&seen(&|toward| toward.y > 0.5));
		assert!(red < 0.97 && blue > 1.03, "{red} and {blue}");
		let (_, [red, blue]) = light.of(&seen(&|toward| toward.y < 0.25));
		assert!(red > 1.03 && blue < 0.97, "{red} and {blue}");
		assert_eq!(light.of(&[0; SKY]).1, [1.0; 2]);
	}

	/// Where nothing was baked, there is the ground of the sky below, and it lights
	/// what faces down.
	#[test]
	fn open_ground_lights_from_below() {
		let sky = Sky {
			ground: [0.4, 0.2, 0.1],
			..Sky::default()
		};
		let sources = Sources::new(&SkyLight::new(&sky), &[]);
		let [red, green, blue] = sources.each.map(|each| each[GROUND]);
		let ground = Vec3::new(red, green, blue);
		assert!(ground.min_element() > 0.0);

		let basis = Basis {
			parts: vec![[0.0; MODES * 4]; PARTS],
			modes: vec![[0.0; SOURCES * 3]; MODES],
			suns: Vec::new(),
		};
		let [around, side] = Bounce::new(&basis, &sources).of(&[0; PARTS]);
		let bright = around.dot(LUMINANCE);
		let toward = |n: Vec3| around * (1.0 + side.dot(n) / bright);
		assert!(toward(Vec3::NEG_Y).abs_diff_eq(ground, 1.0e-5));
		assert!(toward(Vec3::Y).abs_diff_eq(Vec3::ZERO, 1.0e-5));
		assert!(toward(Vec3::X).abs_diff_eq(ground * 0.5, 1.0e-5));
	}
}
